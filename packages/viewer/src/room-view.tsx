// The build in its hand, the hands that go along a sensor's line and the light over the bench, drawn,
// and the drags that move them.

import { type ThreeEvent, useFrame } from "@react-three/fiber";
import { type RefObject, useEffect, useMemo, useRef, useSyncExternalStore } from "react";
import { type Camera, CanvasTexture, Color, Group, type Matrix4, type Mesh, type MeshBasicMaterial, Plane, Quaternion, Raycaster, SphereGeometry, type Sprite, SRGBColorSpace, TubeGeometry, CatmullRomCurve3, Vector2, Vector3 } from "three";
import type { Command, FrameMessage, Reply } from "./protocol";
import { type Arc, caught, drawnAt, LIGHT, type Lean, luxAt, MARKS_CM, MOST, type Reach, type Room, type RoomState, shareOf, sunAt } from "./room";

export function useRoom(room: Room): RoomState {
  return useSyncExternalStore(room.subscribe, room.get);
}

/** How the build is held, in words a person on its near side would use. */
export function leanWords({ side, front }: Lean): string {
  const say = (value: number, more: string, less: string) => (Math.abs(value) < 0.5 ? [] : [`${Math.round(Math.abs(value))}° ${value > 0 ? more : less}`]);
  const words = [...say(side, "right", "left"), ...say(front, "front", "back")];
  return words.length === 0 ? "0°" : words.join(", ");
}

/** A drag that leans the build: the side it goes toward on the page goes down, so a marble rolls
 * the way the hand moves. */
export function leanBy(camera: Camera, from: Lean, x: number, y: number, view: { width: number; height: number }): (clientX: number, clientY: number) => Lean {
  const flat = (column: number, back: number) => {
    const along = new Vector3().setFromMatrixColumn(camera.matrixWorld, column).setY(0);
    if (along.lengthSq() < 1e-4) along.setFromMatrixColumn(camera.matrixWorld, back).setY(0);
    return along.normalize();
  };
  const right = flat(0, 0);
  // What lies toward the lower edge of the picture, from over the table and from below it.
  const near = flat(1, 2).negate();
  if (Math.abs(new Vector3().setFromMatrixColumn(camera.matrixWorld, 1).y) > 0.9999) near.negate();
  const perPx = MOST / Math.min(260, Math.max(150, Math.min(view.width, view.height) * 0.42));
  return (clientX, clientY) => {
    const [dx, dy] = [(clientX - x) * perPx, (clientY - y) * perPx];
    return caught(from.side + right.x * dx + near.x * dy, from.front + right.z * dx + near.z * dy);
  };
}

/** Poses the build and tells the session what its sensors feel, each frame. */
export function RoomRunner({ room, frame, send }: { room: Room; frame: RefObject<FrameMessage | null>; send: (command: Command) => Promise<Reply | null> }) {
  useFrame((_, delta) => {
    if (room.step(Math.min(delta * 1000, 100))) room.layCable();
    room.feel(frame.current, performance.now(), send);
  }, -1);
  return null;
}

export const INK = "#f3f2ee";
export const NO_HIT = () => {};

const words = new Map<string, CanvasTexture>();
/** A short word as a picture, light on a dark edge so it reads on any desk. */
function wordOf(text: string): CanvasTexture {
  const ready = words.get(text);
  if (ready !== undefined) return ready;
  const canvas = document.createElement("canvas");
  canvas.width = 192;
  canvas.height = 64;
  const pen = canvas.getContext("2d") as CanvasRenderingContext2D;
  pen.font = "600 40px system-ui, sans-serif";
  pen.textBaseline = "middle";
  pen.lineJoin = "round";
  pen.lineWidth = 9;
  pen.strokeStyle = "rgba(20,21,25,0.8)";
  pen.strokeText(text, 8, 34);
  pen.fillStyle = INK;
  pen.fillText(text, 8, 34);
  const texture = new CanvasTexture(canvas);
  texture.colorSpace = SRGBColorSpace;
  words.set(text, texture);
  return texture;
}

/** A word that keeps its size on the screen. */
export function Word({ text, at, strong }: { text: string; at: Vector3; strong: boolean }) {
  const sprite = useRef<Sprite>(null);
  const world = useMemo(() => new Vector3(), []);
  useFrame(({ camera, size }) => {
    const each = sprite.current;
    if (each === null) return;
    const far = "fov" in camera ? 2 * camera.position.distanceTo(each.getWorldPosition(world)) * Math.tan(((camera.fov as number) * Math.PI) / 360) : (camera.top - camera.bottom) / camera.zoom;
    const high = (20 / size.height) * far;
    each.scale.set(high * 3, high, 1);
  });
  return (
    <sprite center={[0, 0.5]} position={at} raycast={NO_HIT} ref={sprite} renderOrder={30}>
      <spriteMaterial depthTest={false} depthWrite={false} map={wordOf(text)} opacity={strong ? 1 : 0.55} toneMapped={false} transparent />
    </sprite>
  );
}

const say = (mark: number) => (mark >= 100 ? `${mark / 100} m` : `${mark} cm`);

/** The line straight out of a sensor's face, with a mark at each distance. It is faint until a hand
 * is on it. */
function Line({ reach, mm, held, accent }: { reach: Reach; mm: number | null; held: boolean; accent: string }) {
  const { from, along, end } = reach;
  const turn = useMemo(() => new Quaternion().setFromUnitVectors(new Vector3(0, 1, 0), along), [along]);
  const across = useMemo(() => (Math.abs(along.y) > 0.5 ? new Vector3(1, 0, 0) : new Vector3().crossVectors(along, new Vector3(0, 1, 0)).normalize()), [along]);
  const marks = MARKS_CM.filter((cm) => 10 * cm >= reach.near && 10 * cm <= reach.far && drawnAt(10 * cm) <= end + 0.5);
  const at = mm === null ? 0 : Math.min(end, drawnAt(mm));
  const rod = (length: number, radius: number, colour: string, opacity: number, order: number) => (
    <mesh position={from.clone().addScaledVector(along, length / 2)} quaternion={turn} raycast={NO_HIT} renderOrder={order}>
      <cylinderGeometry args={[radius, radius, length, 8]} />
      <meshBasicMaterial color={colour} depthWrite={false} opacity={opacity} toneMapped={false} transparent />
    </mesh>
  );
  return (
    <>
      {rod(end, held ? 0.35 : 0.25, INK, held ? 0.6 : 0.28, 5)}
      {mm === null ? null : rod(Math.max(at, 1), 0.6, accent, held ? 1 : 0.7, 6)}
      {marks.map((cm) => (
        <mesh key={cm} position={from.clone().addScaledVector(along, drawnAt(10 * cm))} quaternion={turn} raycast={NO_HIT} renderOrder={6}>
          <torusGeometry args={[held ? 2.6 : 1.7, 0.3, 6, 24]} />
          <meshBasicMaterial color={INK} depthWrite={false} opacity={held ? 0.9 : 0.4} toneMapped={false} transparent />
        </mesh>
      ))}
      {held ? marks.map((cm) => <Word at={from.clone().addScaledVector(along, drawnAt(10 * cm)).addScaledVector(across, 5)} key={cm} strong={mm !== null} text={say(cm)} />) : null}
    </>
  );
}

let glow: CanvasTexture | undefined;
/** Light that fades to nothing around its middle. */
function glowOf(): CanvasTexture {
  if (glow !== undefined) return glow;
  const canvas = document.createElement("canvas");
  canvas.width = 128;
  canvas.height = 128;
  const pen = canvas.getContext("2d") as CanvasRenderingContext2D;
  const fade = pen.createRadialGradient(64, 64, 0, 64, 64, 64);
  for (const [at, share] of [[0, 1], [0.25, 0.62], [0.5, 0.24], [0.75, 0.06], [1, 0]] as const) fade.addColorStop(at, `rgba(255,255,255,${share})`);
  pen.fillStyle = fade;
  pen.fillRect(0, 0, 128, 128);
  glow = new CanvasTexture(canvas);
  glow.colorSpace = SRGBColorSpace;
  return glow;
}

const SUN = { night: new Color("#8fa3c8"), low: new Color("#ff9a4a"), high: new Color("#fff2c4") };

/** A small sun, as warm and as large as its light. `lux` is read each frame. */
export function SunBall({ lux }: { lux: () => number }) {
  const face = useRef<MeshBasicMaterial>(null);
  const halo = useRef<Sprite>(null);
  const shown = useRef(-1);
  useFrame(() => {
    const now = lux();
    if (now === shown.current) return;
    shown.current = now;
    const share = Math.log10(Math.max(1, now)) / 5;
    const colour = share < 0.3 ? SUN.night.clone().lerp(SUN.low, share / 0.3) : SUN.low.clone().lerp(SUN.high, (share - 0.3) / 0.7);
    face.current?.color.copy(colour);
    if (halo.current === null) return;
    halo.current.scale.setScalar(30 + 46 * share);
    const { material } = halo.current;
    material.color.copy(colour);
    material.opacity = 0.35 + 0.5 * share;
  });
  return (
    <>
      <mesh>
        <sphereGeometry args={[6.5, 28, 20]} />
        <meshBasicMaterial ref={face} toneMapped={false} />
      </mesh>
      <sprite raycast={NO_HIT} ref={halo} renderOrder={4}>
        <spriteMaterial depthWrite={false} map={glowOf()} toneMapped={false} transparent />
      </sprite>
    </>
  );
}

/** The light over the bench: a small sun on its arc. */
function Sun({ arc, room, held, grab, hovering }: { arc: Arc; room: Room; held: boolean; grab: (event: ThreeEvent<PointerEvent>) => void; hovering: (event: ThreeEvent<PointerEvent> | null) => void }) {
  const ball = useRef<Group>(null);
  const bow = useMemo(() => new TubeGeometry(new CatmullRomCurve3(Array.from({ length: 33 }, (_, k) => sunAt(arc, k / 32))), 64, 0.35, 6), [arc]);
  useEffect(() => () => bow.dispose(), [bow]);
  const shown = useRef(-1);
  useFrame((_, delta) => {
    const want = shareOf(arc, room.get().light ?? 0);
    const now = shown.current < 0 ? want : shown.current + (want - shown.current) * (1 - Math.exp(-delta / (held ? 0.03 : 0.12)));
    if (Math.abs(now - shown.current) < 1e-5) return;
    shown.current = now;
    if (ball.current !== null) sunAt(arc, now, ball.current.position);
  });
  const decades = [1, 10, 100, 1000, 10000, 100000].filter((lux) => lux >= Math.max(1, arc.from) && lux <= arc.to);
  const tick = useMemo(() => new SphereGeometry(1, 10, 8), []);
  return (
    <>
      <mesh geometry={bow} raycast={NO_HIT} renderOrder={5}>
        <meshBasicMaterial color={INK} depthWrite={false} opacity={held ? 0.6 : 0.25} toneMapped={false} transparent />
      </mesh>
      {decades.map((lux) => (
        <mesh geometry={tick} key={lux} position={sunAt(arc, shareOf(arc, lux))} raycast={NO_HIT} renderOrder={6}>
          <meshBasicMaterial color={INK} depthWrite={false} opacity={held ? 0.9 : 0.4} toneMapped={false} transparent />
        </mesh>
      ))}
      {held ? decades.map((lux) => <Word at={sunAt(arc, shareOf(arc, lux)).add(new Vector3(3, 3, 0))} key={lux} strong text={`${lux >= 1000 ? `${lux / 1000} k` : `${lux} `}lx`} />) : null}
      <group name="stage-sun" onPointerDown={grab} onPointerMove={(event) => hovering(event)} onPointerOut={() => hovering(null)} ref={ball}>
        <SunBall lux={() => luxAt(arc, Math.max(0, shown.current))} />
      </group>
    </>
  );
}

/** What goes with the build: each distance sensor's line and the hand on it. */
export function Reaches({ room, accent, grab, hovering }: { room: Room; accent: string; grab: (event: ThreeEvent<PointerEvent>, reach: Reach) => void; hovering: (event: ThreeEvent<PointerEvent> | null, reach: Reach) => void }) {
  const { far, held } = useRoom(room);
  return room.reaches.map((reach) => (
    <group key={reach.ref} visible={!room.away}>
      <Line accent={accent === "" ? "#ff6a13" : accent} held={held === reach.ref} mm={far[reach.ref] ?? null} reach={reach} />
      <primitive name="stage-prop" object={reach.prop} onPointerDown={(event: ThreeEvent<PointerEvent>) => grab(event, reach)} onPointerMove={(event: ThreeEvent<PointerEvent>) => hovering(event, reach)} onPointerOut={() => hovering(null, reach)} />
    </group>
  ));
}

export function Daylight({ room, grab, hovering }: { room: Room; grab: (event: ThreeEvent<PointerEvent>) => void; hovering: (event: ThreeEvent<PointerEvent> | null) => void }) {
  const { held } = useRoom(room);
  return room.arc === null || room.away ? null : <Sun arc={room.arc} grab={grab} held={held === LIGHT} hovering={hovering} room={room} />;
}

/** Where a point of the world falls on the page, in CSS px. */
export function pageAt(camera: Camera, box: DOMRect, at: Vector3): Vector2 {
  const seen = at.clone().project(camera);
  return new Vector2(box.left + ((seen.x + 1) / 2) * box.width, box.top + ((1 - seen.y) / 2) * box.height);
}

/** How far from its line a hand lets go of it, in CSS px, and how near it catches it again. */
const OFF_PX = 84;
const ON_PX = 58;

/** The point nearest to a pointer on a path drawn in the picture, as a share of it, and how far off
 * it the pointer is, in CSS px. */
export function nearestOn(path: readonly Vector2[], tip: Vector2): { share: number; off: number } {
  let best = { share: 0, off: Number.POSITIVE_INFINITY };
  const between = new Vector2();
  for (let k = 0; k + 1 < path.length; k += 1) {
    const [a, b] = [path[k] as Vector2, path[k + 1] as Vector2];
    const long = a.distanceToSquared(b);
    const t = long === 0 ? 0 : Math.max(0, Math.min(1, between.copy(tip).sub(a).dot(b.clone().sub(a)) / long));
    const off = between.lerpVectors(a, b, t).distanceTo(tip);
    if (off < best.off) best = { share: (k + t) / (path.length - 1), off };
  }
  return best;
}

/** A drag of the hand on a sensor's line. Where the pointer comes nearest to the line is where the
 * hand goes, so the way there and the speed do not matter. Pulled off the line it follows the
 * pointer, and nothing is in front of the sensor. */
export function reachBy(camera: Camera, canvas: HTMLElement, build: Matrix4, reach: Reach, onLine: boolean, x: number, y: number): (clientX: number, clientY: number) => { along: number | null; loose: Vector3 | null } {
  const box = canvas.getBoundingClientRect();
  const { from, along, end, prop } = reach;
  const point = (mm: number) => from.clone().addScaledVector(along, mm).applyMatrix4(build);
  const path = Array.from({ length: 41 }, (_, k) => pageAt(camera, box, point((k / 40) * end)));
  const start = prop.getWorldPosition(new Vector3());
  const slip = pageAt(camera, box, start).sub(new Vector2(x, y));
  // A line that points at the eye has no length in the picture, so up is away from the sensor.
  const short = (path[0] as Vector2).distanceTo(path[40] as Vector2) < 50;
  const first = onLine ? start.clone().applyMatrix4(build.clone().invert()).sub(from).dot(along) : 0;
  const plane = new Plane().setFromNormalAndCoplanarPoint(camera.getWorldDirection(new Vector3()), point(Math.min(end, 60)));
  const ray = new Raycaster();
  const back = build.clone().invert();
  let on = onLine;
  return (clientX, clientY) => {
    const tip = new Vector2(clientX, clientY).add(slip);
    const near = nearestOn(path, tip);
    if (near.off > OFF_PX) on = false;
    else if (near.off < ON_PX) on = true;
    if (on) return { along: short ? Math.max(0, Math.min(end, first + (y - clientY) * 0.6)) : near.share * end, loose: null };
    ray.setFromCamera(new Vector2(((tip.x - box.left) / box.width) * 2 - 1, -((tip.y - box.top) / box.height) * 2 + 1), camera);
    const at = ray.ray.intersectPlane(plane, new Vector3());
    at?.applyMatrix4(back);
    if (at != null) at.y = Math.max(at.y, reach.rest.y + 1);
    return { along: null, loose: at };
  };
}

/** A drag of the sun along its arc, as lux. */
export function sunBy(camera: Camera, canvas: HTMLElement, arc: Arc, lux: number, x: number, y: number): (clientX: number, clientY: number) => number {
  const box = canvas.getBoundingClientRect();
  const path = Array.from({ length: 61 }, (_, k) => pageAt(camera, box, sunAt(arc, k / 60)));
  const slip = pageAt(camera, box, sunAt(arc, shareOf(arc, lux))).sub(new Vector2(x, y));
  return (clientX, clientY) => luxAt(arc, nearestOn(path, new Vector2(clientX, clientY).add(slip)).share);
}

/** Centimetres as fine as the sensor's part takes them, which is whole ones for the HC-SR04. */
export const cmText = (mm: number): string => String(Math.round(mm) / 10);
export const reachText = (mm: number | null): string => (mm === null ? "nothing there" : mm >= 1000 ? `${(mm / 1000).toFixed(2)} m` : `${cmText(mm)} cm`);
export const luxText = (lux: number): string => `${lux.toLocaleString("en-US").replaceAll(",", "\u202f")} lx`;
