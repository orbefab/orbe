// The page apps/site/scripts/pictures.ts drives in headless Chromium. It draws one part's view.json,
// or one Block's scene as the Block runs, with the part page's look, the viewer's room light, key
// light and materials, on a clear background with no floor, from the part page's camera angle
// framed tight on what it draws, and returns the picture as WebP. `window.drawPart(viewUrl)`
// draws a part. `window.drawBlock(id, atMs, press, limitMs, look)` runs a Block in orbe-wasm's Worker as
// the Block page's player does, holding `press` down from the start when it names a part, pauses
// it on the first frame at or past `atMs` of simulated time, and draws the scene as that frame
// shows it. An `atMs` of 0 draws the Block at rest and never runs it. The look of a `link` is the picture
// a link to the Block shows, a JPEG on the site's own background with the title under the circuit. That of
// a `scene` is the live view's own first picture: its background, floor, light and camera, and more floor
// around the circuit than any box shows.
import { type FrameMessage, loadBlock, type Ref, type Reply, type SceneMessage, type ScreenImage, workerSource } from "@orbe/viewer";
import { type Background, BACKGROUNDS } from "@orbe/viewer/backgrounds";
import { drawnBoxes, type DrawnScene, drawScene, fromGltf, showPrinted } from "@orbe/viewer/draw";
import { type Box, CAMERA_FOV_DEG, cameraPosition, corners, frameView, usable, type Viewport } from "@orbe/viewer/camera-frame";
import { poseFrame } from "@orbe/viewer/pose";
import { Shade } from "@orbe/viewer/shade";
import { dress, StageFloor, StageLights } from "@orbe/viewer/stage";
import { WireMesh } from "@orbe/viewer/wire-mesh";
import { Canvas, useThree } from "@react-three/fiber";
import { useLayoutEffect, useMemo, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { Box3, Color, type Group, Mesh, type Object3D, PerspectiveCamera, Quaternion, type Scene, Vector3, type WebGLRenderer } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { at } from "../src/paths.ts";

/** The size the canvas draws a card's picture for, at twice the pixels. The picture is scaled down from it once. */
const CARD = { width: 480, height: 360 };
const SCALE = 2;
/** The picture a link to a Block shows, and the box of the circuit in it. */
const LINK = { width: 1200, height: 630 };
const LINK_CIRCUIT = { width: 1200, height: 460 };
/** The site's light background, ink and orange, from the brand's styles. */
const GROUND = "#f4f4f1";
const INK = "#17181c";
const ORANGE = "#e85d04";
/** The part fills the frame up to this fraction of its half width and half height. */
const FILL = 0.88;
const QUALITY = 0.86;
/** The background whose light falls on every picture. The background itself is not drawn. */
const LIGHT = BACKGROUNDS.find((each) => each.id === "plain")?.light as Background;

/** The box the live view's camera frames the circuit for. A circuit's near side looks larger the closer
 * the camera is, and this one is in the middle of the boxes the pages have. */
const STAGE: Viewport = { width: 480, height: 480 };
/** Boxes from a small phone's to a wide page's. The floor of a scene's picture covers each. */
const BOXES: readonly Viewport[] = [[288, 360], [360, 640], [430, 720], [760, 620], [1000, 384], [1000, 620]].map(([width = 0, height = 0]) => ({ width, height }));
/** A scene's picture is drawn in this many columns and rows, since without a graphics card the browser
 * gives up on a canvas that takes long. */
const TILES = 3;

/** What a picture shows: a card's circuit alone, `width` pixels wide and three quarters as high, a
 * link's, or the live view's scene on a dark or a light page. */
type Look =
  | { readonly kind: "card"; readonly width: number }
  | { readonly kind: "link"; readonly title: string }
  | { readonly kind: "scene"; readonly theme: "dark" | "light"; readonly maxBytes: number };

interface Drawn {
  readonly built: DrawnScene;
  readonly look: Look;
  /** The whole drawing, in CSS pixels. */
  readonly size: Viewport;
  readonly done: (picture: string) => void;
  readonly failed: (error: unknown) => void;
}

/** What `drawBlock` returns: the picture, and the simulated time of the frame it shows. */
interface BlockPicture {
  readonly picture: string;
  readonly t_ps: number;
  /** How wide and how high the circuit is in a scene's picture, as shares of the picture's width. */
  readonly board: readonly [wide: number, high: number] | null;
}

const loader = new GLTFLoader();
const models = new Map<string, Promise<Group | Error>>();

/** A part's model. A Block's models are object URLs its Worker source frees on close, so they are
 * loaded fresh each time and never kept. */
function model(url: string): Promise<Group | Error> {
  let loaded = models.get(url);
  if (loaded === undefined) {
    loaded = loader.loadAsync(url).then(
      (gltf) => fromGltf(gltf, url),
      (error: unknown) => (error instanceof Error ? error : new Error(String(error))),
    );
    if (!url.startsWith("blob:")) models.set(url, loaded);
  }
  return loaded;
}

/** The scene's parts built from their models, or an Error naming what did not build. */
async function build(scene: SceneMessage) {
  const urls = [...new Set(Object.values(scene.parts).flatMap((part) => (part.model === null ? [] : [part.model])))];
  const loaded = new Map(await Promise.all(urls.map(async (each) => [each, await model(each)] as const)));
  const built = drawScene(scene, loaded);
  if (built.errors.length > 0) throw new Error(built.errors.join("\n"));
  return built;
}

/** Every vertex the part draws, in the viewer's world. */
function points(root: Object3D): Vector3[] {
  const out: Vector3[] = [];
  root.updateMatrixWorld(true);
  root.traverse((object) => {
    if (!(object instanceof Mesh) || !object.visible) return;
    const position = object.geometry.getAttribute("position");
    if (position === undefined) return;
    const step = Math.max(1, Math.floor(position.count / 4000));
    for (let index = 0; index < position.count; index += step) {
      out.push(new Vector3().fromBufferAttribute(position, index).applyMatrix4(object.matrixWorld));
    }
  });
  return out;
}

/** Puts the camera on the part page's tilted direction and moves it until the part's
 * outline sits centred and fills {@link FILL} of the frame. */
function frame(camera: PerspectiveCamera, root: Object3D, size: { width: number; height: number }): void {
  const all = points(root);
  const box = new Box3().setFromPoints(all);
  const target = box.getCenter(new Vector3());
  const back = new Vector3(...cameraPosition({ target: [0, 0, 0], distance: 1 })).normalize();
  const span = box.getSize(new Vector3()).length() || 1;
  let distance = span * 3;
  const tanV = Math.tan((CAMERA_FOV_DEG * Math.PI) / 360);
  const tanH = tanV * (size.width / size.height);
  const ndc = new Vector3();
  for (let pass = 0; pass < 12; pass += 1) {
    camera.position.copy(target).addScaledVector(back, distance);
    camera.lookAt(target);
    camera.near = Math.max(0.1, distance / 200);
    camera.far = distance * 20;
    camera.updateProjectionMatrix();
    camera.updateMatrixWorld(true);
    let [minX, maxX, minY, maxY] = [Infinity, -Infinity, Infinity, -Infinity];
    for (const point of all) {
      ndc.copy(point).project(camera);
      minX = Math.min(minX, ndc.x);
      maxX = Math.max(maxX, ndc.x);
      minY = Math.min(minY, ndc.y);
      maxY = Math.max(maxY, ndc.y);
    }
    // Move the target across the view by the outline's offset, at the target's depth.
    const right = new Vector3().setFromMatrixColumn(camera.matrixWorld, 0);
    const up = new Vector3().setFromMatrixColumn(camera.matrixWorld, 1);
    target.addScaledVector(right, ((minX + maxX) / 2) * distance * tanH);
    target.addScaledVector(up, ((minY + maxY) / 2) * distance * tanV);
    const fill = Math.max((maxX - minX) / 2, (maxY - minY) / 2) / FILL;
    distance *= 0.5 + 0.5 * fill;
  }
  camera.position.copy(target).addScaledVector(back, distance);
  camera.lookAt(target);
  camera.updateMatrixWorld(true);
}

/** Stands the camera where the live view does for a box of {@link STAGE}. It frames `drawnBoxes`, as the viewer does. */
function frameScene(camera: PerspectiveCamera, boxes: readonly Box[]): void {
  const view = frameView(boxes, STAGE);
  camera.position.set(...cameraPosition(view));
  camera.lookAt(...view.target);
  camera.near = Math.max(0.1, camera.position.distanceTo(new Vector3(...view.target)) / 200);
  camera.far = 4000;
  camera.updateProjectionMatrix();
  camera.updateMatrixWorld(true);
}

/** The scene as far around {@link STAGE} as `size` goes, drawn tile by tile. */
function wholeScene(gl: WebGLRenderer, scene: Scene, camera: PerspectiveCamera, size: Viewport): HTMLCanvasElement {
  const tile = gl.domElement;
  const out = document.createElement("canvas");
  Object.assign(out, { width: tile.width * TILES, height: tile.height * TILES });
  const context = out.getContext("2d");
  if (context === null) throw new Error("no 2d canvas");
  const [width, height] = [size.width / TILES, size.height / TILES];
  for (let row = 0; row < TILES; row += 1) {
    for (let column = 0; column < TILES; column += 1) {
      camera.setViewOffset(STAGE.width, STAGE.height, (STAGE.width - size.width) / 2 + column * width, (STAGE.height - size.height) / 2 + row * height, width, height);
      gl.render(scene, camera);
      context.drawImage(tile, column * tile.width, row * tile.height);
    }
  }
  return out;
}

/** How wide and how high the circuit is around the middle of {@link STAGE}, in its pixels. */
function boardOf(boxes: readonly Box[]): Viewport {
  const camera = new PerspectiveCamera(CAMERA_FOV_DEG);
  frameScene(camera, boxes);
  const at = boxes.flatMap(corners).map((corner) => new Vector3(...corner).project(camera));
  return { width: Math.max(...at.map(({ x }) => Math.abs(x))) * STAGE.width, height: Math.max(...at.map(({ y }) => Math.abs(y))) * STAGE.height };
}

/** How much floor covers every one of {@link BOXES} once the circuit has the size it has there. */
function sceneSize(board: Viewport): Viewport {
  const around = BOXES.map((box) => {
    const room = usable(box);
    const scale = Math.min(room.width / board.width, room.height / board.height);
    return { width: box.width / scale, height: box.height / scale };
  });
  const whole = (lengths: readonly number[]) => Math.ceil(Math.max(...lengths) / TILES) * TILES;
  return { width: whole(around.map(({ width }) => width)), height: whole(around.map(({ height }) => height)) };
}

/** The drawing scaled to `width` by `height`, at the best quality `maxBytes` has room for. */
function webp(canvas: HTMLCanvasElement, width: number, height: number, maxBytes = Infinity): string {
  const out = document.createElement("canvas");
  Object.assign(out, { width, height });
  const context = out.getContext("2d");
  if (context === null) throw new Error("no 2d canvas");
  context.imageSmoothingQuality = "high";
  context.drawImage(canvas, 0, 0, out.width, out.height);
  let best = out.toDataURL("image/webp", QUALITY);
  // Base64 takes four characters for three bytes.
  const fits = (picture: string) => (picture.length * 3) / 4 <= maxBytes;
  if (fits(best)) return best;
  let [low, high] = [0.2, QUALITY];
  best = out.toDataURL("image/webp", low);
  while (high - low > 0.02) {
    const quality = (low + high) / 2;
    const picture = out.toDataURL("image/webp", quality);
    if (fits(picture)) [low, best] = [quality, picture];
    else high = quality;
  }
  return best;
}

/** Loads one of the site's own typefaces. */
async function face(family: string, file: string, weight: string): Promise<void> {
  document.fonts.add(await new FontFace(family, `url(${at.asset(`fonts/${file}`)})`, { weight }).load());
}
const text = () => face("Schibsted Grotesk", "SchibstedGrotesk-latin-wght.woff2", "400 900");

/** A link's picture: the drawing over the site's background, its name under it, and Orbefab's wordmark. */
async function linkPicture(canvas: HTMLCanvasElement, title: string): Promise<string> {
  await Promise.all([text(), face("Syne", "Syne-VariableFont_wght.woff2", "400 800")]);
  const out = document.createElement("canvas");
  Object.assign(out, LINK);
  const context = out.getContext("2d");
  if (context === null) throw new Error("no 2d canvas");
  context.fillStyle = GROUND;
  context.fillRect(0, 0, LINK.width, LINK.height);
  context.imageSmoothingQuality = "high";
  context.drawImage(canvas, 0, 24, LINK_CIRCUIT.width, LINK_CIRCUIT.height);

  // The wordmark, whose first letter is the mark, as packages/brand/src/mark.tsx sets it.
  const letters = 30;
  const ring = letters * 1.119;
  context.textBaseline = "alphabetic";
  context.font = `600 ${letters}px Syne`;
  context.letterSpacing = `${-0.03 * letters}px`;
  const left = LINK.width - 56 - context.measureText("RBEFAB").width - ring;
  const base = 580;
  const scale = ring / 320;
  const top = base - letters * 0.35 - ring / 2;
  context.strokeStyle = INK;
  context.lineWidth = 32 * scale;
  context.beginPath();
  context.arc(left + 160 * scale, top + 160 * scale, 100 * scale, 0, 2 * Math.PI);
  context.stroke();
  context.fillStyle = ORANGE;
  context.beginPath();
  context.arc(left + 221.6 * scale, top + 81.2 * scale, 32 * scale, 0, 2 * Math.PI);
  context.fill();
  context.fillStyle = INK;
  context.fillText("RBEFAB", left + ring - 0.034 * letters, base);

  // The name keeps to one line, smaller when it is long.
  const width = left - 56 - 48;
  let size = 60;
  do {
    size -= 2;
    context.font = `650 ${size}px "Schibsted Grotesk"`;
    context.letterSpacing = `${-0.035 * size}px`;
  } while (context.measureText(title).width > width && size > 20);
  context.fillText(title, 56, base);
  return out.toDataURL("image/jpeg", QUALITY);
}

/** Lights the part or the Block as the part page does, frames it, waits for two frames and reads
 * the canvas. */
function Picture({ drawn }: { drawn: Drawn }) {
  const gl = useThree((state) => state.gl);
  const camera = useThree((state) => state.camera) as PerspectiveCamera;
  const invalidate = useThree((state) => state.invalidate);
  const all = useRef<Group>(null);
  const stage = useThree((state) => state.scene);
  const shade = useMemo(() => new Shade(512), []);
  const { built, look, size } = drawn;
  const on = look.kind === "scene" ? ((look.theme === "light" ? BACKGROUNDS[0].light : undefined) ?? BACKGROUNDS[0]) : null;
  useLayoutEffect(() => {
    const content = all.current;
    if (content === null) throw new Error("nothing to draw");
    dress(content, gl, shade);
    if (on === null) frame(camera, content, size);
    else {
      frameScene(camera, drawnBoxes(built));
      // The live view starts with a printed case see-through.
      showPrinted(built.printed, true);
      stage.background = new Color(on.back);
    }
    let frames = 0;
    let handle = 0;
    const wait = () => {
      invalidate();
      frames += 1;
      if (frames < 4) {
        handle = requestAnimationFrame(wait);
        return;
      }
      // The stage's own frame hooks turn off the canvas's drawing, which the live view's effects do instead.
      gl.render(stage, camera);
      if (gl.getContext().isContextLost()) drawn.failed(new Error("the browser lost the canvas"));
      else if (look.kind === "card") drawn.done(webp(gl.domElement, look.width, (look.width * CARD.height) / CARD.width));
      else if (look.kind === "scene") drawn.done(webp(wholeScene(gl, stage, camera, size), size.width * SCALE, size.height * SCALE, look.maxBytes));
      else void linkPicture(gl.domElement, look.title).then(drawn.done, drawn.failed);
    };
    handle = requestAnimationFrame(wait);
    return () => cancelAnimationFrame(handle);
  }, [built, camera, drawn, gl, invalidate, look, on, shade, size, stage]);
  return (
    <>
      <StageLights built={built} on={on ?? LIGHT} shade={shade} />
      {on === null ? null : <StageFloor boxes={built.boxes} on={on} shade={shade} />}
      <group ref={all}>
        <primitive object={built.root} />
        {built.wires.map((wire, index) => (
          <WireMesh key={index} wire={wire} />
        ))}
      </group>
    </>
  );
}

function App() {
  const [drawn, setDrawn] = useState<Drawn | null>(null);
  /** The Block whose scene was drawn last, so its light picture takes no second load after its dark one. */
  const loaded = useRef<{ readonly id: string; readonly of: Pick<Drawn, "built" | "size">; readonly board: BlockPicture["board"]; readonly close: () => void } | null>(null);
  useLayoutEffect(() => {
    const turned = new Quaternion();
    Object.assign(window, {
      async drawPart(url: string): Promise<string> {
        const response = await fetch(url);
        if (!response.ok) throw new Error(`${url}: ${response.status}`);
        const built = await build((await response.json()) as SceneMessage);
        // A knob or a servo horn sits where the part page draws it before any frame.
        for (const { node, rest, delta, min, max, value } of built.sliders) {
          node.position.copy(rest).addScaledVector(delta, (value - min) / (max - min) - 0.5);
        }
        for (const turn of built.turns) {
          turned.setFromAxisAngle(turn.axis, turn.angle(turn.value));
          turn.node.quaternion.copy(turned).multiply(turn.rest);
        }
        return new Promise<string>((resolve, reject) => setDrawn({ built, look: { kind: "card", width: CARD.width }, size: CARD, done: resolve, failed: reject }));
      },

      /** Runs Block `id` until `atMs` of simulated time, or rejects once `limitMs` of wall time
       * passed first, or the Block did not open, or its session faulted or stopped. */
      drawBlock(id: string, atMs: number, press: Ref | null, limitMs: number, look: Look): Promise<BlockPicture> {
        const kept = loaded.current;
        if (look.kind === "scene" && kept?.id === id) {
          return new Promise((resolve, reject) =>
            setDrawn({ ...kept.of, look, failed: reject, done: (picture) => resolve({ picture, t_ps: 0, board: kept.board }) }),
          );
        }
        kept?.close();
        loaded.current = null;
        const source = workerSource(
          () => new Worker(new URL(`${at.wasm}worker.js`, document.baseURI), { type: "module" }),
          () => loadBlock(new URL(at.index, document.baseURI), id),
        );
        const atPs = atMs * 1e9;
        return new Promise<BlockPicture>((resolve, reject) => {
          let scene: SceneMessage | null = null;
          let last: FrameMessage | null = null;
          let done = false;
          // Each screen's last glass, as the viewer keeps it: a frame carries only what changed.
          const screens: (ScreenImage | undefined)[] = [];
          let timer = 0;
          let off = () => {};
          const finish = (outcome: () => void) => {
            if (done) return;
            done = true;
            window.clearTimeout(timer);
            off();
            outcome();
          };
          const fail = (why: string) => finish(() => {
            source.close();
            reject(new Error(why));
          });
          const draw = (shown: SceneMessage, frame: FrameMessage | null) => finish(() => {
            void source.send({ cmd: "pause" }).catch(() => {});
            // The mat's numbers are in the site's own typeface.
            Promise.all([build(shown), look.kind === "scene" ? text() : null]).then(
              ([built]) => {
                // The LEDs glow at the mean current of the frame shown, with no earlier peak.
                poseFrame(built, frame, [], screens);
                const board = look.kind === "scene" ? boardOf(drawnBoxes(built)) : null;
                const size = board === null ? (look.kind === "link" ? LINK_CIRCUIT : CARD) : sceneSize(board);
                const share = board === null ? null : ([board.width / size.width, board.height / size.width] as const);
                if (share !== null) loaded.current = { id, of: { built, size }, board: share, close: () => source.close() };
                setDrawn({
                  built,
                  look,
                  size,
                  failed: reject,
                  done: (picture) => {
                    if (share === null) source.close();
                    resolve({ picture, t_ps: frame?.t_ps ?? 0, board: share });
                  },
                });
              },
              (error: unknown) => {
                source.close();
                reject(error instanceof Error ? error : new Error(String(error)));
              },
            );
          });
          timer = window.setTimeout(() => {
            const reached = last === null ? "no frame" : `t = ${(last.t_ps / 1e12).toFixed(3)} s`;
            fail(`reached ${reached} of the ${atMs} ms the picture shows in ${limitMs / 1000} s of wall time`);
          }, limitMs);
          off = source.subscribe((message) => {
            if (message.type === "closed") return fail(`the session ended: ${message.reason}`);
            if (message.type === "scene") {
              scene = message;
              const refused = (what: string) => (reply: Reply) => {
                if (!reply.ok) fail(`${what}: ${reply.error.message}`);
              };
              const lost = (error: unknown) => fail(String(error));
              if (press !== null) source.send({ cmd: "press", ref: press }).then(refused(`press ${press}`), lost);
              if (atMs === 0) draw(message, null);
              else source.send({ cmd: "play" }).then(refused("play"), lost);
              return;
            }
            if (message.type !== "frame") return;
            last = message;
            for (const [channel, image] of (message.screens ?? []).entries()) if (image !== null) screens[channel] = image;
            if (message.state === "faulted" || message.state === "stopped") return fail(`the session ${message.state}: ${message.fault ?? ""}`);
            if (message.t_ps < atPs || scene === null) return;
            draw(scene, message);
          });
        });
      },
    });
  }, []);
  // A canvas of another size is another canvas, so the camera has its shape from the start.
  const scene = drawn?.look.kind === "scene";
  const { width, height } = drawn?.size ?? CARD;
  const size = scene ? { width: width / TILES, height: height / TILES } : { width, height };
  return (
    <div style={size}>
      <Canvas
        key={`${size.width} ${size.height}`}
        camera={new PerspectiveCamera(CAMERA_FOV_DEG, size.width / size.height, 0.1, 4000)}
        dpr={SCALE}
        flat
        gl={{ alpha: true, antialias: true, preserveDrawingBuffer: true }}
        onCreated={({ gl }) => gl.setClearColor(0x000000, 0)}
      >
        {drawn === null ? null : <Picture drawn={drawn} key={drawn.built.root.uuid} />}
      </Canvas>
    </div>
  );
}

const mount = document.getElementById("root");
if (mount === null) throw new Error("no #root");
createRoot(mount).render(<App />);
