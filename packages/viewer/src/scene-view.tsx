// Adapted from maker-sandbox (MIT, Copyright 2026 Alwurts).
import { type ThreeEvent, useFrame, useLoader, useThree } from "@react-three/fiber";
import { EffectComposer, Outline } from "@react-three/postprocessing";
import { BlendFunction, SelectiveBloomEffect } from "postprocessing";
import { type RefObject, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useSyncExternalStore } from "react";
import { BackSide, type Camera, Color, type Group, type Intersection, Mesh, MeshStandardMaterial, type Object3D, Plane, Raycaster, type Scene, Uniform, Vector2, Vector3, type WebGLRenderer, type WebGLRenderTarget } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { type BuiltScene, buildScene, type DialBinding, disposeBuilt, fromGltf, hitOn, type Tag, tagOf } from "./build";
import { DialPacer, DragAngle, stepsOf } from "./dial";
import { bloomsOf, litOnly } from "./glow";
import type { Hovered, HoverStore } from "./hover";
import type { Command, FrameMessage, Ref, Reply, SceneMessage, ScreenImage, Vec3 } from "./protocol";
import { poseFrame } from "./pose";
import { holeAt, instanceAt, refOf, stripText } from "./refs";
import type { ScreenBinding } from "./screen";
import { applyRoom, roomTexture, StageFloor, StageLights, StageRoom } from "./stage";
import type { StageTheme } from "./stage-theme";
import { type Finger, glassPixel, TouchPacer } from "./touch";
import { WireMesh } from "./wire-mesh";

/** orbefab.com's brand orange. */
const HOVER = "#e85d04";

/** The render layer bloom reads for an LED lit by its current. The hover outline toggles its own
 * layer, 10, on the hovered meshes, so bloom must not share it. */
const BLOOM_LAYER = 11;

/** The render layer bloom reads for an addressable LED. Its glow shows the colour it latched as
 * written, so its brightest channel is at most 1 and a mixed colour's luminance is under
 * BLOOM_LAYER's threshold. */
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
 * current climbs past that. A lit addressable LED's colour can have a luminance as low as pure
 * blue's 0.07, so its bloom passes anything lit. */
const BLOOMS = {
  [BLOOM_LAYER]: { intensity: 1.2, luminanceSmoothing: 0.2, luminanceThreshold: 1 },
  [PIXEL_BLOOM_LAYER]: { intensity: 1.2, luminanceSmoothing: 0.02, luminanceThreshold: 0.02 },
} as const;

/** The frame plus the bloom, except on the lit faces the bloom reads. `faces` holds the frame
 * where the nearest surface is on the layer and black elsewhere. A face keeps the colour it was
 * drawn in, which an added halo would push toward white. */
const FACE_KEEPING_BLOOM = `
#ifdef FRAMEBUFFER_PRECISION_HIGH
uniform mediump sampler2D map;
#else
uniform lowp sampler2D map;
#endif
uniform sampler2D faces;
uniform float intensity;
void mainImage(const in vec4 inputColor, const in vec2 uv, out vec4 outputColor) {
  vec3 face = texture2D(faces, uv).rgb;
  float halo = 1.0 - step(1e-4, max(face.r, max(face.g, face.b)));
  outputColor = vec4(inputColor.rgb + texture2D(map, uv).rgb * intensity * halo, inputColor.a);
}
`;

/** An addressable LED's bloom, which adds its halo around the LED and leaves the LED itself in
 * the colour it latched. */
class PixelBloomEffect extends SelectiveBloomEffect {
  constructor(scene: Scene, camera: Camera, options: ConstructorParameters<typeof SelectiveBloomEffect>[2]) {
    super(scene, camera, { ...options, blendFunction: BlendFunction.SET });
    this.setFragmentShader(FACE_KEEPING_BLOOM);
    // The masked frame the bloom reads. Its type leaves it out, though every instance has it.
    const masked = (this as unknown as { renderTargetMasked: WebGLRenderTarget }).renderTargetMasked;
    this.uniforms.set("faces", new Uniform(masked.texture));
  }
}

/** Bloom over the meshes on `layer` only. A depth pass of that layer masks the frame, so a
 * pixel blooms only where the nearest surface is one of those meshes, or a clear lens over one.
 * The background is never such a surface, even where the layer draws nothing. */
function useBloom(layer: keyof typeof BLOOMS, lit: ReadonlySet<number>): SelectiveBloomEffect {
  const scene = useThree((state) => state.scene);
  const camera = useThree((state) => state.camera);
  const bloom = useMemo(() => {
    const options = { blendFunction: BlendFunction.ADD, mipmapBlur: true, ...BLOOMS[layer] };
    const effect = layer === PIXEL_BLOOM_LAYER ? new PixelBloomEffect(scene, camera, options) : new SelectiveBloomEffect(scene, camera, options);
    effect.selection.layer = layer;
    effect.ignoreBackground = true;
    // The blurred halo the frame adds. Its type leaves the target out, though every instance has it.
    const halo = (effect.mipmapBlurPass as unknown as { renderTarget: WebGLRenderTarget }).renderTarget;
    litOnly(effect, () => lit.has(layer), (renderer) => blank(renderer, halo));
    return effect;
  }, [scene, camera, layer, lit]);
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

function Bloom({ layer, lit }: { layer: keyof typeof BLOOMS; lit: ReadonlySet<number> }) {
  return <primitive object={useBloom(layer, lit)} />;
}

/** The hover outline and the blooms. `lit` holds the bloom layers with a mesh on them this frame. */
function Effects({ hover, leds, pixels, lit }: { hover: HoverStore; leds: boolean; pixels: boolean; lit: ReadonlySet<number> }) {
  const hovered = useSyncExternalStore(hover.subscribe, hover.get);
  const target = hovered?.object;
  const selection = useMemo(() => {
    const meshes: Object3D[] = [];
    target?.traverse((object) => {
      if (object instanceof Mesh && object.visible) meshes.push(object);
    });
    return meshes;
  }, [target]);
  return (
    <EffectComposer autoClear={false} multisampling={0}>
      {leds ? <Bloom layer={BLOOM_LAYER} lit={lit} /> : null}
      {pixels ? <Bloom layer={PIXEL_BLOOM_LAYER} lit={lit} /> : null}
      <Outline
        blur
        edgeStrength={6}
        hiddenEdgeColor={HOVER}
        pulseSpeed={0}
        selection={selection}
        visibleEdgeColor={HOVER}
        xRay
      />
    </EffectComposer>
  );
}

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

/** The press a pointer holds, and how to stop listening for its end. */
interface Held {
  readonly ref: Ref;
  readonly pointerId: number;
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

/** A finger a pointer holds on a screen's glass, and how to stop listening to the pointer. */
interface Touching {
  readonly pointerId: number;
  readonly screen: ScreenBinding;
  readonly pacer: TouchPacer;
  readonly stop: () => void;
}

/** A drag a pointer holds on a dial, and how to stop listening to the pointer. */
interface Turning {
  readonly pointerId: number;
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
  useFrame(() => {
    poseFrame(built, frame.current, ledPeak.current, screens.current);
    // A glow mesh is on its bloom layer only from intensity 1 up, its full current or a
    // channel at 255. Below that, a highlight on it or on the lens over it would bloom from
    // some angles, and the LED would read as lit.
    lit.clear();
    for (const { mesh, material, layer } of glowing) {
      if (material.emissiveIntensity >= 1) {
        mesh.layers.enable(layer);
        lit.add(layer);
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
  const controls = useThree((state) => state.controls) as { enabled: boolean } | null;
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
    const follow = (native: PointerEvent) => {
      if (native.pointerId !== pointerId) return;
      if (endsPress(native)) {
        lift();
        return;
      }
      // A finger dragged off the glass leaves the panel, and the controller reports it lifted.
      pacer.want(glassAt(screen, native.clientX, native.clientY));
      pump(pacer);
    };
    for (const kind of PRESS_ENDS) canvas.addEventListener(kind, follow);
    // The camera stays still while a finger is on the glass, so a drag is a drag on the panel.
    const orbit = controls?.enabled ?? false;
    if (controls !== null) controls.enabled = false;
    touching.current = {
      pointerId,
      screen,
      pacer,
      stop: () => {
        for (const kind of PRESS_ENDS) canvas.removeEventListener(kind, follow);
        if (controls !== null) controls.enabled = orbit;
      },
    };
    (event.target as Element).setPointerCapture(pointerId);
    pacer.want(at);
    pump(pacer);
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
    const follow = (native: PointerEvent) => {
      if (native.pointerId !== pointerId) return;
      if (endsPress(native)) {
        letGo();
        return;
      }
      const angle = angleAt(native.clientX, native.clientY);
      if (angle === null) return;
      pacer.want(start + stepsOf(travelled.to(angle), dial.perStep) * (dial.param.step ?? 1));
      pumpDial(pacer);
    };
    for (const kind of PRESS_ENDS) canvas.addEventListener(kind, follow);
    // The camera stays still while a drag turns the dial.
    const orbit = controls?.enabled ?? false;
    if (controls !== null) controls.enabled = false;
    canvas.style.cursor = GRABBING;
    turning.current = {
      pointerId,
      stop: () => {
        for (const kind of PRESS_ENDS) canvas.removeEventListener(kind, follow);
        if (controls !== null) controls.enabled = orbit;
        canvas.style.cursor = "";
      },
    };
    (event.target as Element).setPointerCapture(pointerId);
  };
  const dialUnder = (object: Object3D) => built.dials.find((dial) => within(object, dial.node));

  // A press or a hover is on the mesh `hitOn` picks of all those under the pointer.
  const hitOf = (event: ThreeEvent<PointerEvent>): Intersection => hitOn(event.intersections) ?? event;
  // React Three Fiber never calls an object's onPointerCancel or onLostPointerCapture, so
  // the press listens for its own pointer's end on the canvas.
  const press = (event: ThreeEvent<PointerEvent>) => {
    event.stopPropagation();
    if (event.button !== 0) return;
    const hit = hitOf(event);
    const glass = touchable.find((screen) => screen.glass !== undefined && within(hit.object, screen.glass));
    if (glass !== undefined) {
      touch(event, glass);
      return;
    }
    const dial = dialUnder(hit.object);
    if (dial !== undefined) {
      turn(event, dial, hit.point);
      return;
    }
    const instance = nearest(hit.object, (tag) => tag.instance !== undefined);
    if (instance?.tag.instance?.pressable !== true || held.current !== null || turning.current !== null) return;
    const { ref } = instance.tag;
    const { pointerId } = event;
    const end = (native: PointerEvent) => {
      if (native.pointerId === held.current?.pointerId && endsPress(native)) release();
    };
    for (const kind of PRESS_ENDS) canvas.addEventListener(kind, end);
    held.current = {
      ref,
      pointerId,
      stop: () => {
        for (const kind of PRESS_ENDS) canvas.removeEventListener(kind, end);
      },
    };
    (event.target as Element).setPointerCapture(pointerId);
    send({ cmd: "press", ref });
  };
  const move = (event: ThreeEvent<PointerEvent>) => {
    event.stopPropagation();
    const hit = hitOf(event);
    if (turning.current === null) canvas.style.cursor = dialUnder(hit.object) === undefined ? "" : GRAB;
    const found = nearest(hit.object, () => true);
    if (found === undefined) {
      hover.set(null);
      return;
    }
    const at = { object: found.object, x: event.nativeEvent.clientX, y: event.nativeEvent.clientY };
    const hole = found.tag.instance === undefined ? undefined : holeUnder(scene, found.tag.ref, found.object, hit.point, event);
    hover.set(hole ?? { ref: found.tag.ref, why: found.tag.why, error: found.tag.error, ...at });
  };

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
          if (turning.current === null) canvas.style.cursor = "";
        }}
      />
      <group name="stage-wires">
        {built.wires.map((wire, index) => (
          <WireMesh key={index} wire={wire} />
        ))}
      </group>
      <StageFloor boxes={built.boxes} colours={colours} />
      <Effects hover={hover} leds={blooms.leds} lit={lit} pixels={blooms.pixels} />
    </>
  );
}
