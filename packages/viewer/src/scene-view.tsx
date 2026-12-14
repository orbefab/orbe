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
  Mesh,
  MeshStandardMaterial,
  type Object3D,
  type PerspectiveCamera,
  Plane,
  Raycaster,
  type TOUCH,
  Vector2,
  Vector3,
  type WebGLRenderer,
  type WebGLRenderTarget,
} from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import type { OrbitControlsImpl } from "./camera-rig";
import { type BuiltScene, buildScene, type DialBinding, disposeBuilt, fromGltf, hitOn, showPrinted, type Tag, tagOf } from "./build";
import { DialPacer, DragAngle, stepsOf } from "./dial";
import { bloomsOf, litOnly } from "./glow";
import { PixelBloomEffect, type Shining } from "./pixel-bloom";
import type { Hovered, HoverStore } from "./hover";
import type { Command, FrameMessage, Ref, Reply, SceneMessage, ScreenImage, Vec3 } from "./protocol";
import { poseFrame } from "./pose";
import { holeAt, instanceAt, refOf, stripText } from "./refs";
import type { ScreenBinding } from "./screen";
import { applyRoom, roomTexture, StageFloor, StageLights, StageRoom } from "./stage";
import type { StageTheme } from "./stage-theme";
import { type Finger, Grace, glassPixel, TouchPacer } from "./touch";
import { WireMesh } from "./wire-mesh";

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
function glowMeshes(built: BuiltScene): { mesh: Mesh; material: MeshStandardMaterial; layer: number }[] {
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
}: {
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
  return (
    <EffectComposer autoClear={false} multisampling={0}>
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
    </EffectComposer>
  );
}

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

/** How far a pointer may move between down and up and still click, in CSS px. */
const CLICK_PX = 6;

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

/** The press a pointer holds, how to stop listening for its end, and its grace: a finger's press
 * goes only once the grace is over. */
interface Held {
  readonly ref: Ref;
  readonly pointerId: number;
  readonly grace: Grace;
  readonly stop: () => void;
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

/** A finger a pointer holds on a screen's glass, its grace, and how to stop listening to the
 * pointer. */
interface Touching {
  readonly pointerId: number;
  readonly screen: ScreenBinding;
  readonly pacer: TouchPacer;
  readonly grace: Grace;
  readonly stop: () => void;
}

/** A drag a pointer holds on a dial, its grace, and how to stop listening to the pointer. */
interface Turning {
  readonly pointerId: number;
  readonly grace: Grace;
  readonly stop: () => void;
}

/** The cursor over a dial, and while a drag turns it. */
const GRAB = "grab";
const GRABBING = "grabbing";

const within = (object: Object3D, node: Object3D) => {
  for (let at: Object3D | null = object; at !== null; at = at.parent) if (at === node) return true;
  return false;
};

export function SceneView({
  scene,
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
}: {
  scene: SceneMessage;
  frame: RefObject<FrameMessage | null>;
  /** Brightest LED current since the previous drawn frame, one entry per channel. */
  ledPeak: RefObject<number[]>;
  /** Each screen's last glass, per `channels.screens`. */
  screens: RefObject<(ScreenImage | undefined)[]>;
  send: (command: Command) => Promise<Reply | null>;
  hover: HoverStore;
  onBuilt: (built: BuiltScene) => void;
  /** Background, floor fill and grid line, from the page theme. */
  colours: StageTheme;
  /** The part outlined as selected. */
  selected: Ref | null;
  /** A press picks a probe instead of pressing, turning or touching. */
  probing: boolean;
  outlines: boolean;
  /** Printed parts, such as a case, draw see-through, else solid. */
  seeThrough: boolean;
  onPick: (pick: Pick) => void;
  /** Set while a finger turns a dial, touches a glass or holds a press, so the page does not
   * scroll under it and no gesture hint shows. */
  claim: { current: boolean };
}) {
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
    return buildScene(scene, models);
  }, [gltfs, scene, urls]);
  // Before the frame that first draws it, so the camera frames that frame.
  useLayoutEffect(() => onBuilt(built), [built, onBuilt]);
  useEffect(() => () => disposeBuilt(built), [built]);
  useLayoutEffect(() => showPrinted(built.printed, seeThrough), [built, seeThrough]);

  const gl = useThree((state) => state.gl);
  const stage = useThree((state) => state.scene);
  useLayoutEffect(() => {
    const texture = roomTexture(gl);
    const visit = (object: Object3D) => {
      if (!(object instanceof Mesh)) return;
      object.castShadow = true;
      object.receiveShadow = true;
      const materials = Array.isArray(object.material) ? object.material : [object.material];
      for (const material of materials) {
        if (!(material instanceof MeshStandardMaterial)) continue;
        // A pin or a shell is open. The back faces cast, so the shadow keeps the part's shape.
        material.shadowSide = BackSide;
        applyRoom(material, texture);
      }
    };
    built.root.traverse(visit);
    stage.getObjectByName("stage-wires")?.traverse(visit);
  }, [built, gl, stage]);

  const glowing = useMemo(() => glowMeshes(built), [built]);
  const lit = useMemo(() => new Set<number>(), []);
  const shining = useMemo<Shining[]>(() => [], []);
  useFrame(() => {
    poseFrame(built, frame.current, ledPeak.current, screens.current);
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
  const held = useRef<Held | null>(null);
  const release = useCallback(() => {
    const pressed = held.current;
    if (pressed === null) return;
    held.current = null;
    pressed.stop();
    // A finger taken away before its press went leaves nothing to release.
    if (pressed.grace.waiting) {
      pressed.grace.drop();
      return;
    }
    send({ cmd: "release", ref: pressed.ref });
  }, [send]);
  useEffect(() => {
    window.addEventListener("blur", release);
    return () => {
      window.removeEventListener("blur", release);
      release();
    };
  }, [release]);
  // A new scene follows an `open`, which restarts the session, so a press held across it
  // is dropped without a release.
  useEffect(
    () => () => {
      held.current?.stop();
      held.current = null;
      touching.current?.stop();
      touching.current = null;
      turning.current?.stop();
      turning.current = null;
    },
    [scene]
  );

  // A finger on a screen's glass that a touch controller covers. The pointer's place on the
  // glass is a pixel of the panel. Each touch controller's commands go through its own pacer,
  // which a tick also pumps, so a move held back for the report period goes once time runs.
  const camera = useThree((state) => state.camera);
  const controls = useThree((state) => state.controls) as OrbitControlsImpl | null;
  /** Keeps the camera still while a pointer acts on a part, and returns how to give it back. A
   * mouse turns the controls off. A finger stays one the controls track but moves nothing alone,
   * so a second finger that lands still pinches and orbits with it. */
  const stillCamera = (finger: boolean): (() => void) => {
    if (controls === null) return () => {};
    if (!finger) {
      const orbit = controls.enabled;
      controls.enabled = false;
      return () => {
        controls.enabled = orbit;
      };
    }
    const touches = controls.touches;
    const still = { ...touches, ONE: STILL_FINGER };
    controls.touches = still;
    return () => {
      if (controls.touches === still) controls.touches = touches;
    };
  };
  const touchable = useMemo(() => built.screens.filter((screen) => screen.touch !== undefined && screen.glass !== undefined), [built]);
  const pacers = useMemo(() => new Map(touchable.map((screen) => [screen.touch as Ref, new TouchPacer(screen.touch as Ref)])), [touchable]);
  const touching = useRef<Touching | null>(null);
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
  const lift = useCallback(() => {
    const held = touching.current;
    if (held === null) return;
    touching.current = null;
    held.stop();
    held.pacer.want(null);
    pump(held.pacer);
  }, [pump]);
  useEffect(() => {
    window.addEventListener("blur", lift);
    return () => {
      window.removeEventListener("blur", lift);
      lift();
    };
  }, [lift]);
  const touch = (event: ThreeEvent<PointerEvent>, screen: ScreenBinding) => {
    const pacer = pacers.get(screen.touch as Ref);
    const at = glassAt(screen, event.nativeEvent.clientX, event.nativeEvent.clientY);
    if (pacer === undefined || at === null || touching.current !== null || turning.current !== null || held.current !== null) return;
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
        if (lifts(native)) grace.open();
        else grace.drop();
        lift();
        return;
      }
      // A finger dragged off the glass leaves the panel, and the controller reports it lifted.
      put(glassAt(screen, native.clientX, native.clientY));
    };
    for (const kind of PRESS_ENDS) canvas.addEventListener(kind, follow);
    // The camera stays still while a finger is on the glass, so a drag is a drag on the panel.
    const giveBack = stillCamera(finger);
    touching.current = {
      pointerId,
      screen,
      pacer,
      grace,
      stop: () => {
        for (const kind of PRESS_ENDS) canvas.removeEventListener(kind, follow);
        giveBack();
      },
    };
    (event.target as Element).setPointerCapture(pointerId);
    put(at);
  };

  // A drag around a dial, such as a knob display's ring, turns it. The angle the pointer travels
  // about the ring's axis, on the plane square to that axis through the point the press landed
  // on, is a count of steps from where the drag began, and goes to the session as the param's
  // `set`, one in flight at a time. The session turns the part toward that count at its own pace.
  const dials = useMemo(() => new Map(built.dials.map((dial) => [dial, new DialPacer(dial.param)])), [built]);
  const turning = useRef<Turning | null>(null);
  const pumpDial = useCallback(
    (pacer: DialPacer) => {
      const command = pacer.next();
      if (command === null) return;
      void send(command).then((reply) => {
        pacer.replied(reply);
        pumpDial(pacer);
      });
    },
    [send]
  );
  /** How to read the pointer's angle about `dial`'s axis, right-handed, on the plane square to
   * the axis through `at`, a world point the press landed on. The angle is null when the
   * pointer's ray misses that plane. */
  const dialAngle = useCallback(
    (dial: DialBinding, at: Vector3): ((clientX: number, clientY: number) => number | null) | null => {
      const parent = dial.node.parent;
      if (parent === null) return null;
      const axis = dial.axis.clone().transformDirection(parent.matrixWorld);
      const plane = new Plane().setFromNormalAndCoplanarPoint(axis, at);
      const centre = plane.projectPoint(dial.node.getWorldPosition(new Vector3()), new Vector3());
      // Two directions square to the axis, with v a quarter turn from u about it.
      const u = new Vector3(1, 0, 0).cross(axis);
      if (u.lengthSq() < 1e-6) u.set(0, 1, 0).cross(axis);
      u.normalize();
      const v = new Vector3().crossVectors(axis, u);
      const ray = new Raycaster();
      const hit = new Vector3();
      return (clientX, clientY) => {
        const box = canvas.getBoundingClientRect();
        ray.setFromCamera(new Vector2(((clientX - box.left) / box.width) * 2 - 1, -((clientY - box.top) / box.height) * 2 + 1), camera);
        if (ray.ray.intersectPlane(plane, hit) === null) return null;
        hit.sub(centre);
        return Math.atan2(hit.dot(v), hit.dot(u));
      };
    },
    [camera, canvas]
  );
  const letGo = useCallback(() => {
    const held = turning.current;
    if (held === null) return;
    turning.current = null;
    held.stop();
  }, []);
  useEffect(() => {
    window.addEventListener("blur", letGo);
    return () => {
      window.removeEventListener("blur", letGo);
      letGo();
    };
  }, [letGo]);
  const turn = (event: ThreeEvent<PointerEvent>, dial: DialBinding, point: Vector3) => {
    const pacer = dials.get(dial);
    const angleAt = dialAngle(dial, point);
    const from = angleAt?.(event.nativeEvent.clientX, event.nativeEvent.clientY) ?? null;
    if (pacer === undefined || angleAt === null || from === null || turning.current !== null || touching.current !== null || held.current !== null) return;
    const shown = frame.current?.params?.[dial.channel] ?? dial.param.start;
    const start = pacer.pending ?? shown;
    pacer.start(start);
    const travelled = new DragAngle(from);
    const { pointerId } = event;
    const finger = event.pointerType === "touch";
    const grace = new Grace(finger);
    const follow = (native: PointerEvent) => {
      if (native.pointerId !== pointerId) return;
      if (endsPress(native)) {
        if (lifts(native)) grace.open();
        else grace.drop();
        letGo();
        return;
      }
      const angle = angleAt(native.clientX, native.clientY);
      if (angle === null) return;
      const count = start + stepsOf(travelled.to(angle), dial.perStep) * (dial.param.step ?? 1);
      grace.run(() => {
        pacer.want(count);
        pumpDial(pacer);
      });
    };
    for (const kind of PRESS_ENDS) canvas.addEventListener(kind, follow);
    // The camera stays still while a drag turns the dial.
    const giveBack = stillCamera(finger);
    canvas.style.cursor = GRABBING;
    turning.current = {
      pointerId,
      grace,
      stop: () => {
        for (const kind of PRESS_ENDS) canvas.removeEventListener(kind, follow);
        giveBack();
        canvas.style.cursor = "";
      },
    };
    (event.target as Element).setPointerCapture(pointerId);
  };
  const dialUnder = (object: Object3D) => built.dials.find((dial) => within(object, dial.node));

  // A click is a press and a lift of one pointer that barely moved between. A press on a
  // button, a dial or a glass acts on it instead, and never picks. The click listens on the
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

  // A press or a hover is on the mesh `hitOn` picks of all those under the pointer.
  const hitOf = (event: ThreeEvent<PointerEvent>): Intersection => hitOn(event.intersections) ?? event;
  // React Three Fiber never calls an object's onPointerCancel or onLostPointerCapture, so
  // the press listens for its own pointer's end on the canvas.
  const press = (event: ThreeEvent<PointerEvent>) => {
    event.stopPropagation();
    if (event.button !== 0) return;
    // A second finger moves the camera with the first, and acts on no part.
    if (event.pointerType === "touch" && fingers.current.size > 1) return;
    const hit = hitOf(event);
    const instance = nearest(hit.object, (tag) => tag.instance !== undefined);
    const found = nearest(hit.object, () => true);
    const finger = event.pointerType === "touch";
    const pickable = () => {
      if (instance === undefined || found === undefined) return;
      const hole = found.tag.instance === undefined ? undefined : holeUnder(scene, found.tag.ref, found.object, hit.point, event);
      startClick({
        pointerId: event.pointerId,
        x: event.nativeEvent.clientX,
        y: event.nativeEvent.clientY,
        ref: hole?.ref ?? found.tag.ref,
        part: instance.tag.ref,
        at: hit.point.toArray() as Vec3,
        touch: finger,
      });
    };
    if (probing) {
      pickable();
      return;
    }
    hover.set(null);
    const glass = touchable.find((screen) => screen.glass !== undefined && within(hit.object, screen.glass));
    if (glass !== undefined) {
      touch(event, glass);
      if (finger && touching.current !== null) claim.current = true;
      return;
    }
    const dial = dialUnder(hit.object);
    if (dial !== undefined) {
      turn(event, dial, hit.point);
      if (finger && turning.current !== null) claim.current = true;
      return;
    }
    if (instance?.tag.instance?.pressable !== true) {
      pickable();
      return;
    }
    if (held.current !== null || turning.current !== null) return;
    if (finger) claim.current = true;
    const { ref } = instance.tag;
    const { pointerId } = event;
    const end = (native: PointerEvent) => {
      const pressed = held.current;
      if (native.pointerId !== pressed?.pointerId || !endsPress(native)) return;
      if (lifts(native)) pressed.grace.open();
      release();
    };
    for (const kind of PRESS_ENDS) canvas.addEventListener(kind, end);
    const grace = new Grace(finger);
    held.current = {
      ref,
      pointerId,
      grace,
      stop: () => {
        for (const kind of PRESS_ENDS) canvas.removeEventListener(kind, end);
      },
    };
    (event.target as Element).setPointerCapture(pointerId);
    grace.run(() => void send({ cmd: "press", ref }));
  };
  const move = (event: ThreeEvent<PointerEvent>) => {
    event.stopPropagation();
    // Nothing lights up under a drag: an orbit, a turn, a press held or a finger on the glass.
    if (event.nativeEvent.buttons !== 0 || turning.current !== null || held.current !== null || touching.current !== null) {
      hover.set(null);
      return;
    }
    const hit = hitOf(event);
    canvas.style.cursor = probing ? "crosshair" : dialUnder(hit.object) === undefined ? "" : GRAB;
    const found = nearest(hit.object, () => true);
    if (found === undefined) {
      hover.set(null);
      return;
    }
    const at = { object: found.object, x: event.nativeEvent.clientX, y: event.nativeEvent.clientY };
    const hole = found.tag.instance === undefined ? undefined : holeUnder(scene, found.tag.ref, found.object, hit.point, event);
    hover.set(hole ?? { ref: found.tag.ref, why: found.tag.why, note: found.tag.note, error: found.tag.error, ...at });
  };

  // The fingers down on the canvas. A second one makes the pair a camera move: whatever the first
  // was about to do to a part within its grace never goes, and a pending tap never picks. A glass
  // touch or a dial turn already under way ends, and a button already pressed stays held. This
  // runs in the capture phase, before the controls see the new finger, so they take both.
  const fingers = useRef(new Set<number>());
  const handOver = useRef(() => {});
  handOver.current = () => {
    clicking.current?.();
    const glass = touching.current;
    if (glass !== null) {
      if (glass.grace.waiting) glass.grace.drop();
      lift();
    }
    const dial = turning.current;
    if (dial !== null) {
      dial.grace.drop();
      letGo();
    }
    if (held.current?.grace.waiting === true) release();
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
  return (
    <>
      <StageRoom />
      <StageLights background={colours.background} boxes={built.boxes} />
      <primitive
        object={built.root}
        onPointerDown={press}
        onPointerMove={move}
        onPointerOut={() => {
          hover.set(null);
          if (turning.current === null) canvas.style.cursor = probing ? "crosshair" : "";
        }}
      />
      <group name="stage-wires">
        {built.wires.map((wire, index) => (
          <WireMesh key={index} wire={wire} />
        ))}
      </group>
      <StageFloor boxes={built.boxes} colours={colours} />
      <Effects
        hover={hover}
        leds={blooms.leds}
        lit={lit}
        outlines={outlines}
        pixels={blooms.pixels}
        selected={selectedObject}
        shining={shining}
      />
    </>
  );
}
