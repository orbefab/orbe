// Adapted from maker-sandbox (MIT, Copyright 2026 Alwurts).
import { type ThreeEvent, useFrame, useLoader, useThree } from "@react-three/fiber";
import { EffectComposer, Outline } from "@react-three/postprocessing";
import { BlendFunction, type OutlineEffect, SelectiveBloomEffect } from "postprocessing";
import { type RefObject, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useSyncExternalStore } from "react";
import {
  BackSide,
  Color,
  type Group,
  type Intersection,
  Matrix4,
  Mesh,
  MeshStandardMaterial,
  type Object3D,
  type PerspectiveCamera,
  Raycaster,
  type TOUCH,
  Vector2,
  Vector3,
  type WebGLRenderer,
  type WebGLRenderTarget,
} from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { type Box, union } from "./camera-frame";
import type { OrbitControlsImpl } from "./camera-rig";
import { type Control, controlAt, controlsOf } from "./controls";
import { DialPacer, knobText, shownParam } from "./dial";
import { CLICK_PX, tiltBy, turnBy } from "./drag";
import { type DrawnScene, disposeDrawn, drawScene, fromGltf, hitOn, showPrinted, type Tag, tagOf } from "./draw";
import { bloomsOf, litOnly } from "./glow";
import { Hand } from "./hand";
import { PixelBloomEffect, type Shining } from "./pixel-bloom";
import type { Hovered, HoverStore } from "./hover";
import { Marks } from "./marks";
import type { Command, FrameMessage, LiveParam, Ref, Reply, SceneMessage, ScreenImage, Vec3 } from "./protocol";
import { poseFrame } from "./pose";
import { holeAt, instanceAt, refOf, stripText } from "./refs";
import { useBackground } from "./backgrounds";
import { useTableWay } from "./below";
import { dress, relight, shared } from "./dress";
import { DRAWN, type Look, useLook } from "./look";
import { Relief } from "./relief";
import { lightScreen, type ScreenBinding } from "./screen";
import { applyRoom, roomTexture, StageFloor, StageLights, StageRoom } from "./stage";
import { Develop, LookFloor, LookLight, lookRoom, setRoom } from "./stage-look";
import type { StageTheme } from "./stage-theme";
import { type Finger, Grace, glassPixel, TouchPacer } from "./touch";
import { seat } from "./joints";
import { type Gauge } from "./station";
import { airRef, LIGHT, objectOf, type Reach, type Room, type Story } from "./room";
import { airText, Daylight, gaugeBy, leanBy, leanWords, luxText, reachBy, Reaches, RoomRunner, seenText, sunBy, Weather } from "./room-view";
import { CutMesh, JointMesh, SolderMesh, WireMesh } from "./wire-mesh";

/** The outline of what the pointer is over, thin and grey so the part's own colours still read. */
const HOVER = "#8d939c";
/** The outline of the part the Part card reads. */
const SELECTED = "#d5d9df";

/** The render layers the two outlines toggle on their meshes. Bloom must not share them. */
const HOVER_LAYER = 10;
const SELECTED_LAYER = 13;

/** The render layer bloom reads for an LED lit by its current. */
const BLOOM_LAYER = 11;

/** The render layer bloom reads for an addressable LED. Its bloom reads each LED's own light,
 * not the frame, so a dim LED blooms in proportion and a highlight never does. */
const PIXEL_BLOOM_LAYER = 12;

/** Each mesh the scene glows, with its glow material and the layer its bloom reads. */
function glowMeshes(built: DrawnScene): { mesh: Mesh; material: MeshStandardMaterial; layer: number }[] {
  const layers = new Map<MeshStandardMaterial, number>(
    built.glows.map((glow) => [glow.material, glow.by.kind === "pixel" ? PIXEL_BLOOM_LAYER : BLOOM_LAYER])
  );
  const meshes: { mesh: Mesh; material: MeshStandardMaterial; layer: number }[] = [];
  built.root.traverse((object) => {
    if (!(object instanceof Mesh)) return;
    const list = Array.isArray(object.material) ? object.material : [object.material];
    const material = list.find((each) => each instanceof MeshStandardMaterial && layers.has(each));
    if (material !== undefined) meshes.push({ mesh: object, material, layer: layers.get(material) as number });
  });
  return meshes;
}

/** How each layer blooms. A lit LED at its full current has luminance 1, and blooms as its
 * current climbs past that. An addressable LED blooms all of its light, whatever its brightness. */
const BLOOMS = {
  [BLOOM_LAYER]: { intensity: 1.2, luminanceSmoothing: 0.2, luminanceThreshold: 1 },
  [PIXEL_BLOOM_LAYER]: { intensity: 1.2 },
} as const;

/** Bloom over the meshes on `layer` only. A depth pass of that layer masks the frame, so a
 * pixel blooms only where the nearest surface is one of those meshes, or a clear lens over one.
 * The background is never such a surface, even where the layer draws nothing. */
function useBloom(layer: keyof typeof BLOOMS, lit: ReadonlySet<number>, shining: readonly Shining[]): SelectiveBloomEffect {
  const scene = useThree((state) => state.scene);
  const camera = useThree((state) => state.camera);
  const bloom = useMemo(() => {
    const options = { blendFunction: BlendFunction.ADD, mipmapBlur: true, ...BLOOMS[layer] };
    const effect =
      layer === PIXEL_BLOOM_LAYER ? new PixelBloomEffect(scene, camera, shining, options) : new SelectiveBloomEffect(scene, camera, options);
    effect.selection.layer = layer;
    effect.ignoreBackground = true;
    // The blurred halo the frame adds. Its type leaves the target out, though every instance has it.
    const halo = (effect.mipmapBlurPass as unknown as { renderTarget: WebGLRenderTarget }).renderTarget;
    litOnly(effect, () => lit.has(layer), (renderer) => blank(renderer, halo));
    return effect;
  }, [scene, camera, layer, lit, shining]);
  useEffect(() => () => bloom.dispose(), [bloom]);
  // The mask turns depth into distance with the camera's near and far planes, and it copies
  // them only when told. The near plane moves with the orbit distance, so copy it each time.
  const copied = useRef({ bloom, near: camera.near, far: camera.far });
  useFrame(() => {
    const last = copied.current;
    if (last.bloom === bloom && last.near === camera.near && last.far === camera.far) return;
    bloom.mainCamera = camera;
    copied.current = { bloom, near: camera.near, far: camera.far };
  });
  return bloom;
}

/** Clears `target` to transparent black and leaves the renderer's clear colour as it was. */
function blank(renderer: WebGLRenderer, target: WebGLRenderTarget): void {
  const colour = renderer.getClearColor(new Color());
  const alpha = renderer.getClearAlpha();
  renderer.setClearColor(0x000000, 0);
  renderer.setRenderTarget(target);
  renderer.clear(true, false, false);
  renderer.setClearColor(colour, alpha);
}

function Bloom({ layer, lit, shining }: { layer: keyof typeof BLOOMS; lit: ReadonlySet<number>; shining: readonly Shining[] }) {
  return <primitive object={useBloom(layer, lit, shining)} />;
}

/** How light the bench is drawn in `lux`: as the page has it from the light of a room on, and never
 * so dark that a person loses a part. */
const dayOf = (lux: number) => Math.min(1.12, 0.34 + 0.66 * (Math.log10(lux + 1) / Math.log10(401)) ** 2);

/** The meshes under `object` that draw. */
function drawn(object: Object3D | null | undefined): Object3D[] {
  const meshes: Object3D[] = [];
  object?.traverse((each) => {
    if (each instanceof Mesh && each.visible) meshes.push(each);
  });
  return meshes;
}

/** The outlines and the blooms. `lit` holds the bloom layers with a mesh on them this frame,
 * and `shining` the addressable LEDs lit. An outline is drawn only where its part shows, never
 * through what stands in front of it. A breadboard hole names itself in the label and outlines
 * nothing, since its board is the whole breadboard. */
function Effects({
  hover,
  selected,
  outlines,
  leds,
  pixels,
  lit,
  shining,
  look,
}: {
  look: Look;
  hover: HoverStore;
  selected: Object3D | null;
  outlines: boolean;
  leds: boolean;
  pixels: boolean;
  lit: ReadonlySet<number>;
  shining: readonly Shining[];
}) {
  const hovered = useSyncExternalStore(hover.subscribe, hover.get);
  const hoverOutline = useRef<OutlineEffect>(null);
  const selectedOutline = useRef<OutlineEffect>(null);
  // An outline tells what shows from what stands in front by the camera's near and far planes,
  // which it copies only when it is given the camera. The rig moves the near plane with the
  // orbit, so give it the camera again whenever they change.
  const planes = useRef<{ near: number; far: number; outlines: (OutlineEffect | null)[] }>({ near: 0, far: 0, outlines: [] });
  useFrame(({ camera }) => {
    const { near, far } = camera as PerspectiveCamera;
    const outlines = [hoverOutline.current, selectedOutline.current];
    const last = planes.current;
    if (last.near === near && last.far === far && outlines.every((outline, k) => outline === last.outlines[k])) return;
    planes.current = { near, far, outlines };
    for (const outline of outlines) if (outline !== null) outline.mainCamera = camera;
  });
  const target = outlines && hovered?.strip === undefined && hovered?.object !== selected ? hovered?.object : undefined;
  const hoverMeshes = useMemo(() => drawn(target), [target]);
  const selectedMeshes = useMemo(() => drawn(outlines ? selected : null), [outlines, selected]);
  // Without a graphics chip, four samples for a pixel cost more than the whole picture.
  const smooth = look.traits.has("aa") && look.tier === "full";
  const develop = useMemo(() => (look.traits.has("tone") ? new Develop() : null), [look]);
  useEffect(() => () => develop?.dispose(), [develop]);
  return (
    <EffectComposer autoClear={false} key={smooth ? "smooth" : "sharp"} multisampling={smooth ? 4 : 0}>
      {leds ? <Bloom layer={BLOOM_LAYER} lit={lit} shining={shining} /> : null}
      {pixels ? <Bloom layer={PIXEL_BLOOM_LAYER} lit={lit} shining={shining} /> : null}
      <Outline
        edgeStrength={2.5}
        ref={hoverOutline}
        hiddenEdgeColor={HOVER}
        pulseSpeed={0}
        selection={hoverMeshes}
        selectionLayer={HOVER_LAYER}
        visibleEdgeColor={HOVER}
        xRay={false}
      />
      <Outline
        edgeStrength={3}
        ref={selectedOutline}
        hiddenEdgeColor={SELECTED}
        pulseSpeed={0}
        selection={selectedMeshes}
        selectionLayer={SELECTED_LAYER}
        visibleEdgeColor={SELECTED}
        xRay={false}
      />
      {develop === null ? <></> : <primitive object={develop} />}
    </EffectComposer>
  );
}

/** Keeps the relief when the page's own lights stay. */
function ReliefOnly({ boxes, built, relief }: { boxes: readonly Box[]; built: DrawnScene; relief: Relief }) {
  const gl = useThree((state) => state.gl);
  const scene = useThree((state) => state.scene);
  useLayoutEffect(() => {
    const box = union(boxes);
    relief.cover(box, box.min[1] - 0.5);
  }, [boxes, relief]);
  useFrame(() => void relief.update(gl, scene, built), 0.5);
  return null;
}

/** Where a pointer that starts a drag is, whether it came down on the bench or on a word over it. */
export interface Landing {
  readonly pointerId: number;
  readonly pointerType: string;
  readonly x: number;
  readonly y: number;
}
/** The drags a word over the bench can start: the build, a sensor's thing, or the sun. */
export type Takes = (what: "lean" | Ref, at: Landing) => void;
const landing = ({ pointerId, pointerType, nativeEvent }: ThreeEvent<PointerEvent>): Landing => ({ pointerId, pointerType, x: nativeEvent.clientX, y: nativeEvent.clientY });

/** A click or a tap on the scene, which selects a part or, with the probe on, pins a probe. */
export interface Pick {
  /** What the pointer was over: a pin, a breadboard hole or a part. */
  readonly ref: Ref;
  /** The part it belongs to. */
  readonly part: Ref;
  readonly x: number;
  readonly y: number;
  /** Where on the board it landed, in world mm. */
  readonly at: Vec3;
  readonly touch: boolean;
}

/** How long a pointer rests on a knob or a stick before it closes the switch under it, in ms. */
const STILL_MS = 400;
/** How long a quick tap holds a switch closed, in ms: long enough for a sketch that reads its
 * button once in a while to see it. */
const TAP_MS = 100;

/** The nearest object at or above `object` whose tag passes `test`. */
function nearest(object: Object3D, test: (tag: Tag) => boolean): { object: Object3D; tag: Tag } | undefined {
  for (let at: Object3D | null = object; at !== null; at = at.parent) {
    const found = tagOf(at);
    if (found !== undefined && test(found)) return { object: at, tag: found };
  }
  return undefined;
}

/** A breadboard's hole under the pointer, as its ref and the strip it sits in. */
function holeUnder(scene: SceneMessage, ref: Ref, group: Object3D, point: Vector3, event: ThreeEvent<PointerEvent>): Hovered | undefined {
  const path = ref.slice(1).split(".");
  const placed = instanceAt(scene, path);
  if (placed?.part.strips === undefined) return undefined;
  const local = group.worldToLocal(point.clone()).toArray() as Vec3;
  const hole = holeAt(placed.part, local);
  if (hole === undefined) return undefined;
  const board = refOf(path).slice(1);
  return {
    ref: refOf([...path, hole.pin]),
    why: undefined,
    error: undefined,
    strip: `strip ${stripText(hole.strip, `${board}.`)}`,
    object: group,
    x: event.nativeEvent.clientX,
    y: event.nativeEvent.clientY,
  };
}

function modelUrls(scene: SceneMessage): string[] {
  const urls = new Set<string>();
  for (const part of Object.values(scene.parts)) if (part.model !== null) urls.add(part.model);
  return [...urls];
}

const PRESS_ENDS = ["pointerup", "pointermove", "pointercancel", "lostpointercapture"] as const;

// A pointer's buttons share it, so a press ends when the primary (a mouse's left button,
// a pen's tip, a finger's contact) is up. In a chord, the primary lifting arrives as a
// pointermove, not a pointerup.
function endsPress(event: PointerEvent): boolean {
  if (event.type !== "pointerup" && event.type !== "pointermove") return true;
  return (event.buttons & 1) === 0;
}

/** Whether a pointer event that ends a press is the pointer lifting, rather than the browser or
 * the page taking it away. A lift ends a finger's grace and acts, so a quick tap goes. */
const lifts = (event: PointerEvent) => event.type === "pointerup" || event.type === "pointermove";

/** A TOUCH value OrbitControls has no case for: the finger stays one it tracks, so a second
 * finger still pinches with it, but alone it moves nothing. */
const STILL_FINGER = -1 as TOUCH;

/** The cursor over a part a hand presses, over one it drags, and while a drag moves it. */
const POINT = "pointer";
const GRAB = "grab";
const GRABBING = "grabbing";

/** The scene with each board's newer model, where the page has one beside it. */
function withBoards(scene: SceneMessage): SceneMessage {
  const parts = Object.fromEntries(
    Object.entries(scene.parts).map(([id, part]) => [id, id.startsWith("look-") ? { ...part, model: new URL(`boards/${id}.glb`, document.baseURI).href } : part])
  );
  return { ...scene, parts };
}

export function SceneView({
  scene: given,
  frame,
  ledPeak,
  screens,
  send,
  hover,
  onBuilt,
  colours,
  selected,
  probing,
  outlines,
  seeThrough,
  onPick,
  claim,
  marked,
  first,
  active,
  chosen,
  used,
  room,
  story,
  takes,
  handle,
  whole,
  trying,
  pageFinger = false,
  resting = false,
}: {
  scene: SceneMessage;
  /** The bench around the build, and the hand that holds it. */
  room: Room;
  /** What the agent says about trying it. */
  story: Story;
  /** Filled with what starts a drag from outside the canvas. */
  takes: { current: Takes | null };
  /** The tilt sensor is what a hand takes the build by. */
  handle: boolean;
  /** A drag anywhere on the build takes it off the bench. */
  whole: boolean;
  /** A person tries the build, so its parts neither say their names nor are picked. */
  trying: boolean;
  /** One finger scrolls the page the view is in, so it does not take the build. */
  pageFinger?: boolean;
  frame: RefObject<FrameMessage | null>;
  /** Brightest LED current since the previous drawn frame, one entry per channel. */
  ledPeak: RefObject<number[]>;
  /** Each screen's last glass, per `channels.screens`. */
  screens: RefObject<(ScreenImage | undefined)[]>;
  send: (command: Command) => Promise<Reply | null>;
  hover: HoverStore;
  onBuilt: (built: DrawnScene) => void;
  /** Background, floor fill and grid line, from the page theme. */
  colours: StageTheme;
  /** The part outlined as selected. */
  selected: Ref | null;
  /** A press picks a probe instead of pressing, dragging or touching. */
  probing: boolean;
  outlines: boolean;
  /** Printed parts, such as a case, draw see-through, else solid. */
  seeThrough: boolean;
  onPick: (pick: Pick) => void;
  /** Set while a finger drags a part, touches a glass or holds a press, so the page does not
   * scroll under it and no gesture hint shows. */
  claim: { current: boolean };
  /** Each part a hand can touch wears its mark. */
  marked: boolean;
  /** The button that asks for a hand until there is one, or null for the first thing to touch. */
  first: Ref | null;
  /** The button the bar holds when it could hold another, whose mark stands out. */
  active: Ref | null;
  /** A person chose that button, by a press or in the bar. */
  chosen: boolean;
  /** A person has touched the board, so the marks step back. */
  used: boolean;
  /** The circuit has no power, as while it is still being built: every lamp and screen is dark, and
   * a press does nothing. */
  resting?: boolean;
}) {
  const look = useLook();
  const made = look.traits.has("boards");
  const scene = useMemo(() => (made ? withBoards(given) : given), [given, made]);
  const urls = useMemo(() => modelUrls(scene), [scene]);
  const gltfs = useLoader(GLTFLoader, urls);
  const built = useMemo(() => {
    const models = new Map<string, Group | Error>(
      urls.map((url, index) => {
        const gltf = gltfs[index];
        if (gltf === undefined) return [url, new Error(`${url}: not loaded`)];
        try {
          return [url, fromGltf(gltf, url)];
        } catch (error) {
          return [url, error instanceof Error ? error : new Error(String(error))];
        }
      })
    );
    const drawn = drawScene(scene, models);
    room.open(scene, drawn);
    return drawn;
  }, [gltfs, room, scene, urls]);
  const joints = useMemo(() => (made ? seat(built) : []), [built, made]);
  useLayoutEffect(() => room.tell(story), [room, story]);
  // Before the frame that first draws it, so the camera frames that frame.
  useLayoutEffect(() => onBuilt(built), [built, onBuilt]);
  useEffect(() => () => disposeDrawn(built), [built]);
  useLayoutEffect(() => showPrinted(built.printed, seeThrough), [built, seeThrough]);

  const gl = useThree((state) => state.gl);
  const stage = useThree((state) => state.scene);
  const relief = useMemo(() => new Relief(look.tier === "full" ? 512 : 256), [look.tier]);
  const picked = useBackground();
  const on = look.id === "drawn" ? DRAWN[look.theme] : picked;
  const plain = look.traits.size === 0;
  const way = useTableWay();
  useLayoutEffect(() => {
    const texture = !look.traits.has("light") ? roomTexture(gl) : look.tier === "full" ? lookRoom(gl, on.room) : null;
    const glows = new Set(built.glows.map((glow) => glow.material));
    dress(built.root, look, texture, relief, glows, 1000);
    const wires = stage.getObjectByName("stage-wires");
    if (wires !== undefined) dress(wires, look, texture, relief, glows, 1);
    for (const prop of room.things()) dress(prop, look, texture, relief, glows, 1);
    relief.also = [room.build];
    if (!plain) return;
    const visit = (object: Object3D) => {
      if (!(object instanceof Mesh)) return;
      object.castShadow = true;
      object.receiveShadow = true;
      const materials = Array.isArray(object.material) ? object.material : [object.material];
      for (const material of materials) {
        if (!(material instanceof MeshStandardMaterial)) continue;
        // A pin or a shell is open. The back faces cast, so the shadow keeps the part's shape.
        material.shadowSide = BackSide;
        if (texture !== null) applyRoom(material, texture);
      }
    };
    built.root.traverse(visit);
    stage.getObjectByName("stage-wires")?.traverse(visit);
  }, [built, gl, look, plain, relief, stage, story]);

  // After the parts are dressed, and alone when only the background changes.
  useLayoutEffect(() => {
    if (!look.traits.has("light")) return;
    setRoom(on.room);
    const light = look.tier === "full" ? lookRoom(gl, on.room) : null;
    relight(built.root, light, on.roomLight * shared.uDay.value);
    const wires = stage.getObjectByName("stage-wires");
    if (wires !== undefined) relight(wires, light, on.roomLight * shared.uDay.value);
    for (const prop of room.things()) relight(prop, light, on.roomLight * shared.uDay.value);
  }, [built, gl, look, on, stage, story]);

  // The light on the bench is the light the sensor sees, so a lamp shows more in the dark.
  const day = useRef<{ now: number; back: Color | null; shown: Color | null }>({ now: 1, back: null, shown: null });
  useFrame((_, delta) => {
    const { light } = room.get();
    const last = day.current;
    const want = light === null || room.away || !look.traits.has("light") ? 1 : dayOf(light);
    const now = Math.abs(want - last.now) < 0.004 ? want : last.now + (want - last.now) * (1 - Math.exp(-delta / 0.09));
    const back = stage.background instanceof Color && stage.background !== last.shown ? stage.background : last.back;
    if (now === last.now && back === last.back && shared.uDay.value === now) return;
    shared.uDay.value = now;
    const shown = back === null ? null : back.clone().multiplyScalar(now);
    day.current = { now, back, shown };
    stage.background = shown ?? stage.background;
    const texture = look.tier === "full" ? lookRoom(gl, on.room) : null;
    const wires = stage.getObjectByName("stage-wires");
    for (const each of [built.root, wires, ...room.things()]) if (each !== undefined) relight(each, texture, on.roomLight * now);
  }, -1);
  useEffect(() => () => void (shared.uDay.value = 1), []);

  const glowing = useMemo(() => glowMeshes(built), [built]);
  const lit = useMemo(() => new Set<number>(), []);
  const shining = useMemo<Shining[]>(() => [], []);
  useFrame(() => {
    poseFrame(built, resting ? null : frame.current, ledPeak.current, screens.current);
    if (resting) for (const screen of built.screens) lightScreen(screen, 0);
    // An LED lit by its current is on its bloom layer only from intensity 1 up, its full
    // current. Below that, a highlight on it or on the lens over it would bloom from some
    // angles, and the LED would read as lit. An addressable LED's bloom reads only its own
    // light, so it is on its layer whenever it is lit at all.
    lit.clear();
    shining.length = 0;
    for (const { mesh, material, layer } of glowing) {
      const on = layer === PIXEL_BLOOM_LAYER ? material.emissiveIntensity > 0 : material.emissiveIntensity >= 1;
      if (on) {
        mesh.layers.enable(layer);
        lit.add(layer);
        if (layer === PIXEL_BLOOM_LAYER) shining.push({ mesh, material });
      } else mesh.layers.disable(layer);
    }
  });

  const canvas = useThree((state) => state.gl.domElement);
  const hand = useMemo(() => new Hand(), []);
  /** The switch a quick tap closed, and when it opens again. */
  const tapped = useRef<{ readonly ref: Ref; readonly timer: ReturnType<typeof setTimeout> } | null>(null);
  const endTap = useCallback(() => {
    const tap = tapped.current;
    if (tap === null) return;
    tapped.current = null;
    clearTimeout(tap.timer);
    void send({ cmd: "release", ref: tap.ref });
  }, [send]);
  /** Opens `ref`, which a quick tap closed, once it was closed for {@link TAP_MS}. */
  const openSoon = useCallback(
    (ref: Ref) => {
      tapped.current = { ref, timer: setTimeout(endTap, TAP_MS) };
    },
    [endTap]
  );
  // Whatever takes the hand away lets go of what it held: the window or the page losing the person,
  // a new scene, whose `send` is another, and the viewer going.
  useEffect(() => {
    const drop = () => {
      hand.end(false);
      endTap();
    };
    const hidden = () => {
      if (document.visibilityState === "hidden") drop();
    };
    window.addEventListener("blur", drop);
    document.addEventListener("visibilitychange", hidden);
    return () => {
      window.removeEventListener("blur", drop);
      document.removeEventListener("visibilitychange", hidden);
      drop();
    };
  }, [endTap, hand]);

  // A finger on a screen's glass that a touch controller covers. The pointer's place on the
  // glass is a pixel of the panel. Each touch controller's commands go through its own pacer,
  // which a tick also pumps, so a move held back for the report period goes once time runs.
  const camera = useThree((state) => state.camera);
  const orbit = useThree((state) => state.controls) as OrbitControlsImpl | null;
  /** Keeps the camera still while a pointer acts on a part, and returns how to give it back. A
   * mouse turns the controls off. A finger stays one the controls track but moves nothing alone,
   * so a second finger that lands still pinches and orbits with it. */
  const stillCamera = (finger: boolean): (() => void) => {
    if (orbit === null) return () => {};
    if (!finger) {
      const enabled = orbit.enabled;
      orbit.enabled = false;
      return () => {
        orbit.enabled = enabled;
      };
    }
    const touches = orbit.touches;
    const still = { ...touches, ONE: STILL_FINGER };
    orbit.touches = still;
    return () => {
      if (orbit.touches === still) orbit.touches = touches;
    };
  };
  const touchable = useMemo(() => built.screens.filter((screen) => screen.touch !== undefined && screen.glass !== undefined), [built]);
  const pacers = useMemo(() => new Map(touchable.map((screen) => [screen.touch as Ref, new TouchPacer(screen.touch as Ref)])), [touchable]);
  const pump = useCallback(
    (pacer: TouchPacer) => {
      const command = pacer.next(frame.current?.t_ps ?? 0);
      if (command === null) return;
      void send(command).then((reply) => {
        pacer.replied(reply);
        pump(pacer);
      });
    },
    [frame, send]
  );
  useFrame(() => {
    for (const pacer of pacers.values()) pump(pacer);
  });
  const glassAt = useCallback(
    (screen: ScreenBinding, clientX: number, clientY: number): Finger => {
      const rgba = screen.texture?.image.data as Uint8Array | undefined;
      const image = screen.shown;
      if (screen.glass === undefined || rgba === undefined || image === undefined) return null;
      const box = canvas.getBoundingClientRect();
      const ndc = new Vector2(((clientX - box.left) / box.width) * 2 - 1, -((clientY - box.top) / box.height) * 2 + 1);
      const ray = new Raycaster();
      ray.setFromCamera(ndc, camera);
      const uv = ray.intersectObject(screen.glass, true)[0]?.uv;
      return uv === undefined ? null : glassPixel(uv.x, uv.y, image.width, image.height, rgba);
    },
    [camera, canvas]
  );
  const touch = (event: ThreeEvent<PointerEvent>, screen: ScreenBinding) => {
    const pacer = pacers.get(screen.touch as Ref);
    const at = glassAt(screen, event.nativeEvent.clientX, event.nativeEvent.clientY);
    if (pacer === undefined || at === null || hand.gesture !== null) return;
    const { pointerId } = event;
    const finger = event.pointerType === "touch";
    const grace = new Grace(finger);
    const put = (place: Finger) =>
      grace.run(() => {
        pacer.want(place);
        pump(pacer);
      });
    const follow = (native: PointerEvent) => {
      if (native.pointerId !== pointerId) return;
      if (endsPress(native)) {
        hand.end(lifts(native));
        return;
      }
      // A finger dragged off the glass leaves the panel, and the controller reports it lifted.
      put(glassAt(screen, native.clientX, native.clientY));
    };
    for (const kind of PRESS_ENDS) canvas.addEventListener(kind, follow);
    // The camera stays still while a finger is on the glass, so a drag is a drag on the panel.
    const giveBack = stillCamera(finger);
    hand.take({
      kind: "glass",
      grace,
      stop: () => {
        for (const kind of PRESS_ENDS) canvas.removeEventListener(kind, follow);
        giveBack();
      },
      letGo: () => {
        pacer.want(null);
        pump(pacer);
      },
    });
    (event.target as Element).setPointerCapture(pointerId);
    put(at);
  };

  // A drag on a knob turns it, and one on a stick tilts it. What it reaches goes to the session as
  // the param's `set`, as Inputs sends it, one in flight at a time for each param.
  const controls = useMemo(() => controlsOf(scene, built, handle && room.tilts !== null ? objectOf(built, room.tilts) : null), [built, handle, room, scene]);
  const movers = useMemo(() => {
    const dials = built.dials.map(({ channel, param }) => [channel, new DialPacer(param)] as const);
    const tilts = built.sticks.flatMap(({ spring, tilts }) => tilts.map(({ channel, param, middle }) => [channel, new DialPacer(param, spring ? middle : undefined)] as const));
    return new Map([...dials, ...tilts]);
  }, [built]);
  const clocks = useRef(new Map<DialPacer, ReturnType<typeof setTimeout>>());
  const pumpParam = useCallback(
    (pacer: DialPacer) => {
      const wait = pacer.waits(performance.now());
      if (wait === null || clocks.current.has(pacer)) return;
      if (wait > 0) {
        const later = () => {
          clocks.current.delete(pacer);
          pumpParam(pacer);
        };
        clocks.current.set(pacer, setTimeout(later, wait));
        return;
      }
      const command = pacer.next(performance.now());
      if (command === null) return;
      void send({ ...command, drag: pacer.from }).then((reply) => {
        pacer.replied(reply, frame.current);
        pumpParam(pacer);
      });
    },
    [frame, send]
  );
  /** Says again what a drag has reached, once something else, such as `orbe set`, moved its param. */
  const sayAgain = useRef<(() => void) | null>(null);
  useFrame(() => {
    const now = frame.current;
    if (now === null) return;
    let moved = false;
    for (const [channel, pacer] of movers) {
      const value = now.params?.[channel];
      if (value !== undefined && pacer.shows(value, now)) moved = true;
    }
    if (moved) sayAgain.current?.();
  });
  /** A pointer lands on a knob or a stick. A drag moves it. A pointer that rests on it holds the
   * switch under it, and a tap presses that switch or, where there is none, selects the part. */
  const grab = (event: ThreeEvent<PointerEvent>, control: Control & { kind: "dial" | "stick" }, point: Vector3, picked: Pick | undefined) => {
    if (hand.gesture !== null) return;
    const { pointerId } = event;
    const { clientX: x, clientY: y } = event.nativeEvent;
    const finger = event.pointerType === "touch";
    const grace = new Grace(finger);
    const moves: readonly { readonly param: LiveParam; readonly channel: number; readonly middle?: number }[] =
      control.kind === "dial" ? [control.dial] : control.stick.tilts;
    const pacers = moves.map(({ channel }) => movers.get(channel) as DialPacer);
    const from = moves.map(({ param, channel }, k) => (pacers[k] as DialPacer).start(frame.current?.params?.[channel] ?? param.start));
    const eye = { canvas, camera };
    const motion = control.kind === "dial" ? turnBy(eye, control.dial, from[0] as number, point, x, y) : tiltBy(eye, control.stick, from, x, y);
    const want = (values: readonly (number | undefined)[]) => {
      for (const [k, pacer] of pacers.entries()) {
        const value = values[k];
        if (value === undefined) continue;
        pacer.want(value);
        pumpParam(pacer);
      }
    };
    const say = (values: readonly number[], at: PointerEvent) => {
      const each = moves.map(({ param }, k) => {
        const value = control.kind === "dial" ? knobText(param, values[k] as number) : shownParam(param, values[k] as number);
        const axis = param.ref.slice(control.ref.length + 1).split(".");
        return control.kind === "stick" && axis.length > 1 ? `${axis[0]} ${value}` : value;
      });
      hover.set({ ref: control.ref, why: undefined, error: undefined, control: control.ref, value: each.join("  "), finger, x: at.clientX, y: at.clientY });
    };
    /** The drag went past a click. */
    let dragging = false;
    /** A value has gone, so a stick has somewhere to spring back from. */
    let moved = false;
    /** The switch under it is closed. */
    let pushed = false;
    const { press: under } = control;
    const lift = () => {
      if (pushed && under !== undefined) void send({ cmd: "release", ref: under });
      pushed = false;
    };
    const still = setTimeout(() => {
      if (under === undefined) return;
      grace.run(() => {
        endTap();
        pushed = true;
        void send({ cmd: "press", ref: under });
      });
    }, STILL_MS);
    const follow = (native: PointerEvent) => {
      if (native.pointerId !== pointerId) return;
      if (endsPress(native)) {
        const lifted = lifts(native);
        const tapping = lifted && !dragging && !pushed;
        hand.end(lifted);
        if (!tapping) return;
        if (under !== undefined) {
          endTap();
          void send({ cmd: "press", ref: under });
          openSoon(under);
        }
        else if (picked !== undefined) pick.current(picked);
        return;
      }
      if (!dragging && Math.hypot(native.clientX - x, native.clientY - y) <= CLICK_PX) return;
      if (!dragging) {
        dragging = true;
        clearTimeout(still);
        lift();
      }
      const values = motion(native.clientX, native.clientY);
      grace.run(() => {
        moved = true;
        want(values);
      });
      say(values, native);
      sayAgain.current = () => say(pacers.map((pacer, k) => pacer.value ?? (values[k] as number)), native);
    };
    for (const kind of PRESS_ENDS) canvas.addEventListener(kind, follow);
    // The camera stays still while a hand is on the part.
    const giveBack = stillCamera(finger);
    canvas.style.cursor = GRABBING;
    hand.take({
      kind: "drag",
      grace,
      stop: () => {
        clearTimeout(still);
        for (const kind of PRESS_ENDS) canvas.removeEventListener(kind, follow);
        giveBack();
        canvas.style.cursor = "";
        hover.set(null);
        sayAgain.current = null;
      },
      letGo: () => {
        lift();
        if (moved && control.kind === "stick" && control.stick.spring) want(control.stick.tilts.map(({ middle }) => middle));
        if (moved) void Promise.all(pacers.map((pacer) => pacer.settled())).then(() => send({ cmd: "let_go" }));
      },
    });
    (event.target as Element).setPointerCapture(pointerId);
  };

  /** A pointer takes the build off the bench. A drag leans it, and it lands when the hand lets go. */
  const takeBuild = ({ pointerId, pointerType, x, y }: Landing, picked: Pick | undefined) => {
    const ref = room.tilts;
    if (hand.gesture !== null || ref === null) return;
    const finger = pointerType === "touch";
    const grace = new Grace(finger);
    let lean = leanBy(camera, room.get().lean, x, y, canvas.getBoundingClientRect());
    let dragging = false;
    const follow = (native: PointerEvent) => {
      if (native.pointerId !== pointerId) return;
      if (endsPress(native)) {
        const lifted = lifts(native);
        hand.end(lifted);
        if (lifted && !dragging && picked !== undefined) pick.current(picked);
        return;
      }
      if (!dragging && Math.hypot(native.clientX - x, native.clientY - y) <= CLICK_PX) return;
      if (!dragging) {
        dragging = true;
        lean = leanBy(camera, room.get().lean, native.clientX, native.clientY, canvas.getBoundingClientRect());
      }
      const to = lean(native.clientX, native.clientY);
      grace.run(() => {
        room.take();
        room.lean(to);
      });
      hover.set({ ref, why: undefined, error: undefined, control: ref, name: room.story.things?.[ref]?.name ?? "tilt", value: leanWords(to), finger, x: native.clientX, y: native.clientY });
    };
    for (const kind of PRESS_ENDS) canvas.addEventListener(kind, follow);
    const giveBack = stillCamera(finger);
    canvas.style.cursor = GRABBING;
    if (trying) grace.run(() => room.take());
    hand.take({
      kind: "drag",
      grace,
      stop: () => {
        for (const kind of PRESS_ENDS) canvas.removeEventListener(kind, follow);
        giveBack();
        canvas.style.cursor = "";
        hover.set(null);
      },
      letGo: () => room.drop(),
    });
    canvas.setPointerCapture(pointerId);
  };

  /** A pointer moves something that is not a part: the thing on a sensor's line, or the sun. `to` puts
   * it where the pointer is, and says what that is. */
  const takeThing = ({ pointerId, pointerType, x, y }: Landing, ref: Ref, name: string, to: (x: number, y: number) => string) => {
    if (hand.gesture !== null) return;
    const finger = pointerType === "touch";
    const grace = new Grace(finger);
    let dragging = false;
    const follow = (native: PointerEvent) => {
      if (native.pointerId !== pointerId) return;
      if (endsPress(native)) {
        hand.end(lifts(native));
        return;
      }
      if (!dragging && Math.hypot(native.clientX - x, native.clientY - y) <= CLICK_PX) return;
      dragging = true;
      grace.run(() => {
        const value = to(native.clientX, native.clientY);
        hover.set({ ref, why: undefined, error: undefined, control: ref, name, value, finger, x: native.clientX, y: native.clientY });
      });
    };
    for (const kind of PRESS_ENDS) canvas.addEventListener(kind, follow);
    const giveBack = stillCamera(finger);
    canvas.style.cursor = GRABBING;
    grace.run(() => room.carry(ref));
    hand.take({
      kind: "drag",
      grace,
      stop: () => {
        for (const kind of PRESS_ENDS) canvas.removeEventListener(kind, follow);
        giveBack();
        canvas.style.cursor = "";
        hover.set(null);
      },
      letGo: () => room.carry(null),
    });
    canvas.setPointerCapture(pointerId);
  };
  const takeReach = (at: Landing, reach: Reach) => {
    const { ref } = reach;
    const put = reachBy(camera, canvas, reach.apart ? new Matrix4() : room.build.matrixWorld, reach, (room.get().far[ref] ?? null) !== null, at.x, at.y);
    takeThing(at, ref, room.story.things?.[ref]?.name ?? ref.slice(1), (x, y) => {
      const { along, loose } = put(x, y);
      room.moveReach(reach, along, loose);
      return seenText(reach, room.get().far[ref] ?? null);
    });
  };
  const takeGauge = (at: Landing, gauge: Gauge) => {
    const { station } = room;
    if (station === null) return;
    const { name } = gauge;
    const put = gaugeBy(camera, canvas, station.object.matrixWorld, gauge, room.get().weather[name] ?? 0, at.x, at.y);
    takeThing(at, airRef(name), room.story.things?.[name]?.name ?? name, (x, y) => {
      const value = put(x, y);
      room.setWeather(gauge, value);
      return airText(name, value);
    });
  };
  const takeSun = (at: Landing) => {
    const { arc } = room;
    if (arc === null) return;
    const put = sunBy(camera, canvas, arc, room.get().light ?? 0, at.x, at.y);
    takeThing(at, LIGHT, room.story.things?.light?.name ?? "light", (x, y) => {
      const lux = put(x, y);
      room.setLight(lux);
      return luxText(lux);
    });
  };
  takes.current = (what, at) => {
    if (probing || resting) return;
    if (at.pointerType === "touch") claim.current = true;
    if (what === "lean") takeBuild(at, undefined);
    else if (what === LIGHT) takeSun(at);
    else {
      const reach = room.reach(what);
      const gauge = room.station?.gauges.find(({ name }) => airRef(name) === what);
      if (reach !== undefined) takeReach(at, reach);
      else if (gauge !== undefined) takeGauge(at, gauge);
    }
  };
  useEffect(() => () => void (takes.current = null), [takes]);
  const grabThing = (event: ThreeEvent<PointerEvent>, take: (at: Landing) => void) => {
    // A part in front of it has the pointer.
    if (event.button !== 0 || probing || resting || (event.pointerType === "touch" && fingers.current.size > 1)) return;
    event.stopPropagation();
    if (event.pointerType === "touch") claim.current = true;
    hover.set(null);
    take(landing(event));
  };
  const overThing = (event: ThreeEvent<PointerEvent> | null, ref: Ref, does: string, object?: Object3D) => {
    if (hand.gesture !== null) return;
    if (event === null || event.nativeEvent.buttons !== 0 || probing) {
      hover.set(null);
      canvas.style.cursor = "";
      return;
    }
    event.stopPropagation();
    canvas.style.cursor = GRAB;
    hover.set({ ref, does, why: undefined, error: undefined, ...(object === undefined ? {} : { object }), x: event.nativeEvent.clientX, y: event.nativeEvent.clientY });
  };

  // A click is a press and a lift of one pointer that barely moved between. A press on a
  // button or a glass acts on it instead, and never picks. The click listens on the
  // canvas only until its pointer lifts or moves away.
  const clicking = useRef<(() => void) | null>(null);
  const pick = useRef(onPick);
  pick.current = onPick;
  useEffect(() => () => clicking.current?.(), []);
  const startClick = (down: Pick & { pointerId: number }) => {
    clicking.current?.();
    const stop = () => {
      canvas.removeEventListener("pointermove", moved);
      canvas.removeEventListener("pointerup", up);
      canvas.removeEventListener("pointercancel", stop);
      if (clicking.current === stop) clicking.current = null;
    };
    const moved = (native: PointerEvent) => {
      if (native.pointerId !== down.pointerId) return;
      if ((native.clientX - down.x) ** 2 + (native.clientY - down.y) ** 2 > CLICK_PX * CLICK_PX) stop();
    };
    const up = (native: PointerEvent) => {
      if (native.pointerId !== down.pointerId) return;
      stop();
      const { pointerId: _, ...picked } = down;
      pick.current(picked);
    };
    canvas.addEventListener("pointermove", moved);
    canvas.addEventListener("pointerup", up);
    canvas.addEventListener("pointercancel", stop);
    clicking.current = stop;
  };

  /** A drag on the part `ref` leans the build. A wire goes with the board. */
  const leansOn = (ref: Ref | undefined) => room.tilts !== null && (ref === undefined || room.moves(ref));
  // A press or a hover is on the mesh `hitOn` picks of all those under the pointer.
  const hitOf = (event: ThreeEvent<PointerEvent>): Intersection => hitOn(event.intersections) ?? event;
  // React Three Fiber never calls an object's onPointerCancel or onLostPointerCapture, so
  // the press listens for its own pointer's end on the canvas.
  const press = (event: ThreeEvent<PointerEvent>) => {
    event.stopPropagation();
    if (event.button !== 0 || resting) return;
    // A second finger moves the camera with the first, and acts on no part.
    if (event.pointerType === "touch" && fingers.current.size > 1) return;
    const hit = hitOf(event);
    const instance = nearest(hit.object, (tag) => tag.instance !== undefined);
    const found = nearest(hit.object, () => true);
    const finger = event.pointerType === "touch";
    const picked = (): Pick | undefined => {
      if (instance === undefined || found === undefined) return undefined;
      const hole = found.tag.instance === undefined ? undefined : holeUnder(scene, found.tag.ref, found.object, hit.point, event);
      return {
        x: event.nativeEvent.clientX,
        y: event.nativeEvent.clientY,
        ref: hole?.ref ?? found.tag.ref,
        part: instance.tag.ref,
        // Where it is on the build as it lies flat, so a probe stays on its pin as the build leans.
        at: room.build.worldToLocal(hit.point.clone()).toArray() as Vec3,
        touch: finger,
      };
    };
    const pickable = () => {
      const down = picked();
      if (down !== undefined) startClick({ ...down, pointerId: event.pointerId });
    };
    if (probing) {
      pickable();
      return;
    }
    hover.set(null);
    const control = controlAt(controls, hit.object);
    if (control?.kind === "glass") {
      touch(event, control.screen);
      if (finger && hand.gesture !== null) claim.current = true;
      return;
    }
    if (control?.kind === "dial" || control?.kind === "stick") {
      grab(event, control, hit.point, picked());
      if (finger && hand.gesture !== null) claim.current = true;
      return;
    }
    if (control?.kind === "lean" || (whole && !(finger && pageFinger) && leansOn(instance?.tag.ref) && instance?.tag.instance?.pressable !== true)) {
      takeBuild(landing(event), trying ? undefined : picked());
      if (finger && hand.gesture !== null) claim.current = true;
      return;
    }
    if (instance?.tag.instance?.pressable !== true) {
      if (!trying) pickable();
      return;
    }
    if (hand.gesture !== null) return;
    if (finger) claim.current = true;
    const { ref } = instance.tag;
    const { pointerId } = event;
    const end = (native: PointerEvent) => {
      if (native.pointerId === pointerId && endsPress(native)) hand.end(lifts(native));
    };
    for (const kind of PRESS_ENDS) canvas.addEventListener(kind, end);
    const grace = new Grace(finger);
    let pressed = false;
    hand.take({
      kind: "press",
      grace,
      stop: () => {
        for (const kind of PRESS_ENDS) canvas.removeEventListener(kind, end);
      },
      letGo: (tapped) => {
        if (!pressed) return;
        // A sketch that reads its button once in a while still sees a quick tap.
        if (tapped) openSoon(ref);
        else void send({ cmd: "release", ref });
      },
    });
    (event.target as Element).setPointerCapture(pointerId);
    grace.run(() => {
      endTap();
      pressed = true;
      void send({ cmd: "press", ref });
    });
  };
  const move = (event: ThreeEvent<PointerEvent>) => {
    event.stopPropagation();
    // A drag on a part says what it sets, and nothing else lights up under a pointer that is down.
    if (hand.gesture?.kind === "drag") return;
    if (event.nativeEvent.buttons !== 0 || hand.gesture !== null || resting) {
      hover.set(null);
      return;
    }
    const hit = hitOf(event);
    const found = nearest(hit.object, () => true);
    const control = probing ? undefined : controlAt(controls, hit.object);
    const presses = !probing && nearest(hit.object, (tag) => tag.instance !== undefined)?.tag.instance?.pressable === true;
    const leans = !probing && !presses && (control?.kind === "lean" || (control === undefined && whole && leansOn(nearest(hit.object, (tag) => tag.instance !== undefined)?.tag.ref)));
    canvas.style.cursor = probing ? "crosshair" : leans || control?.kind === "dial" || control?.kind === "stick" ? GRAB : control !== undefined || presses ? POINT : "";
    if (found === undefined) {
      hover.set(null);
      return;
    }
    const at = { object: found.object, x: event.nativeEvent.clientX, y: event.nativeEvent.clientY };
    // While a person tries the build, its parts say what a hand can do and not their names.
    if (trying && control === undefined && !presses) {
      hover.set(null);
      return;
    }
    const hole = found.tag.instance === undefined ? undefined : holeUnder(scene, found.tag.ref, found.object, hit.point, event);
    if (hole !== undefined) hover.set(hole);
    else if (control !== undefined) hover.set({ ref: control.ref, does: control.does, control: control.ref, why: found.tag.why, error: found.tag.error, ...at });
    else hover.set({ ref: found.tag.ref, ...(presses && found.tag.instance !== undefined ? { does: `Press ${found.tag.ref.slice(1)}` } : {}), why: found.tag.why, error: found.tag.error, ...at });
  };

  // The fingers down on the canvas. A second one makes the pair a camera move: whatever the first
  // was about to do to a part within its grace never goes, and a pending tap never picks. A glass
  // touch or a drag already under way ends, and a button already pressed stays held. This
  // runs in the capture phase, before the controls see the new finger, so they take both.
  const fingers = useRef(new Set<number>());
  const handOver = useRef(() => {});
  handOver.current = () => {
    clicking.current?.();
    if (hand.gesture?.kind !== "press" || hand.gesture.grace.waiting) hand.end(false);
  };
  useEffect(() => {
    const down = (event: PointerEvent) => {
      if (event.pointerType !== "touch") return;
      fingers.current.add(event.pointerId);
      if (fingers.current.size > 1) handOver.current();
    };
    const up = (event: PointerEvent) => {
      fingers.current.delete(event.pointerId);
    };
    canvas.addEventListener("pointerdown", down, { capture: true });
    window.addEventListener("pointerup", up, { capture: true });
    window.addEventListener("pointercancel", up, { capture: true });
    return () => {
      canvas.removeEventListener("pointerdown", down, { capture: true });
      window.removeEventListener("pointerup", up, { capture: true });
      window.removeEventListener("pointercancel", up, { capture: true });
    };
  }, [canvas]);

  // A finger the viewer claimed keeps the page still: a touch's default is to scroll, and only
  // a touchstart, which follows the pointerdown, can cancel that.
  useEffect(() => {
    const touchStart = (event: TouchEvent) => {
      if (claim.current && event.cancelable) event.preventDefault();
    };
    const touchEnd = (event: TouchEvent) => {
      if (event.touches.length === 0) claim.current = false;
    };
    canvas.addEventListener("touchstart", touchStart, { passive: false });
    canvas.addEventListener("touchend", touchEnd);
    canvas.addEventListener("touchcancel", touchEnd);
    return () => {
      canvas.removeEventListener("touchstart", touchStart);
      canvas.removeEventListener("touchend", touchEnd);
      canvas.removeEventListener("touchcancel", touchEnd);
    };
  }, [canvas, claim]);

  const selectedObject = useMemo(() => {
    if (selected === null) return null;
    let found: Object3D | null = null;
    built.root.traverse((object) => {
      const tag = tagOf(object);
      if (found === null && tag?.instance !== undefined && tag.ref === selected) found = object;
    });
    return found;
  }, [built, selected]);

  const blooms = useMemo(() => bloomsOf(built.glows), [built]);
  /** What the lamp and the shade cover: the build, and where a hand can take it and the block. */
  const covered = useMemo(() => {
    const all = union(built.boxes);
    if (room.tilts !== null) {
      // Held up, the build throws its shadow farther.
      return [...built.boxes, { min: [all.min[0] - 20, all.min[1], all.min[2] - 45], max: [all.max[0] + 95, all.max[1] + 90, all.max[2] + 45] } as Box];
    }
    if (room.station !== null) {
      const { object: { position: at }, size: [wide, tall, deep] } = room.station;
      return [...built.boxes, { min: [at.x - wide, at.y, at.z - deep], max: [at.x + wide, at.y + tall, at.z + deep] } as Box, ...room.reaches.map(({ rest: { x, y, z } }): Box => ({ min: [x - 24, y, z - 24], max: [x + 24, y + 90, z + 24] }))];
    }
    if (room.reaches.length === 0) return built.boxes;
    // The things on the lines throw their shadow too, as far as a hand mostly takes them.
    return [...built.boxes, ...room.reaches.flatMap(({ from, along, rest, end }) => [from.clone().addScaledVector(along, Math.min(end, 120)), rest].map(({ x, y, z }): Box => ({ min: [x - 24, Math.max(all.min[1], y - 20), z - 24], max: [x + 24, y + 24, z + 24] })))];
  }, [built, room]);
  const reaches = (apart: boolean) => (
    <Reaches accent={colours.accent} apart={apart} grab={(event, reach) => grabThing(event, (at) => takeReach(at, reach))} hovering={(event, reach) => overThing(event, reach.ref, `Move the ${reach.hold}`, reach.prop)} room={room} />
  );
  return (
    <>
      {look.tier === "full" || !look.traits.has("light") ? <StageRoom /> : null}
      {look.traits.has("light") ? <LookLight boxes={covered} built={built} look={look} on={on} relief={relief} /> : <StageLights background={colours.background} boxes={covered} />}
      {!look.traits.has("light") && look.traits.has("contact") ? <ReliefOnly boxes={covered} built={built} relief={relief} /> : null}
      <RoomRunner frame={frame} room={room} send={send} />
      <Daylight accent={colours.accent} grab={(event) => grabThing(event, takeSun)} hovering={(event) => overThing(event, LIGHT, "Move the sun")} room={room} />
      <Weather grab={(event, gauge) => grabThing(event, (at) => takeGauge(at, gauge))} hovering={(event, gauge) => overThing(event, airRef(gauge.name), `Drag to change the ${gauge.name}`)} room={room} />
      {reaches(true)}
      <primitive object={room.build}>
      {reaches(false)}
      <primitive
        object={built.root}
        onPointerDown={press}
        onPointerMove={move}
        onPointerOut={() => {
          if (hand.gesture?.kind === "drag") return;
          hover.set(null);
          canvas.style.cursor = probing ? "crosshair" : "";
        }}
      />
      <group name="stage-wires">
        {built.wires.map((wire, index) => (
          <WireMesh key={index} wire={wire} />
        ))}
        {built.solder.map((mark, index) => {
          if (!made || mark.points.length > 1) return <SolderMesh key={index} mark={mark} />;
          return mark.metal ? null : <CutMesh key={index} mark={mark} />;
        })}
        {joints.length > 0 ? <JointMesh joints={joints} /> : null}
      </group>
      {marked && !probing ? <Marks accent={colours.accent} active={active} channels={scene.channels.switches} chosen={chosen} controls={controls} first={first} frame={frame} hover={hover} used={used} /> : null}
      </primitive>
      {look.traits.has("floor") ? <LookFloor boxes={room.tilts === null ? covered : built.boxes} look={look} on={on} relief={relief} way={way} /> : <StageFloor boxes={built.boxes} colours={colours} />}
      <Effects
        hover={hover}
        leds={blooms.leds}
        lit={lit}
        look={look}
        outlines={outlines}
        pixels={blooms.pixels}
        selected={selectedObject}
        shining={shining}
      />
    </>
  );
}
