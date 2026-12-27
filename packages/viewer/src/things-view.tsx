// The things of a project's things.jsonc on the bench: their ways, their handles, and the drags that
// move them. A thing goes along its way to where the pointer comes nearest to it, so the speed and the
// way there do not matter.

import { type ThreeEvent, useFrame, useThree } from "@react-three/fiber";
import { useEffect, useMemo, useRef } from "react";
import { type Camera, CatmullRomCurve3, Group, type Intersection, Matrix4, type Mesh, type Raycaster, SphereGeometry, TubeGeometry, Vector3 } from "three";
import type { Room } from "./room";
import { INK, nearestOn, NO_HIT, pageAt, SunBall, useRoom, Word } from "./room-view";
import type { Placed, ThingSet } from "./thing-set";
import { inputText, RAIL_MM, type Thing } from "./things";

/** What a pointer has of a thing: itself, or the knob of its slider. */
export type Grip = "thing" | "slider";

/** Where the grip is, a share of the way along, in the things' frame. */
function gripAt({ thing, middle, ball }: Placed, by: Grip, share: number, into = new Vector3()): Vector3 {
  if (by === "slider") return into.copy(thing.rail as Vector3).add(new Vector3(share * RAIL_MM, 2.6, 7));
  return into.copy(ball ?? middle).applyMatrix4(thing.pose(share));
}

/** The way of a grip on the page, in CSS px. */
export function pathOn(camera: Camera, canvas: HTMLElement, build: Matrix4, things: ThingSet, placed: Placed, by: Grip) {
  const box = canvas.getBoundingClientRect();
  const world = build.clone().multiply(new Matrix4().compose(things.root.position, things.root.quaternion, things.root.scale));
  return Array.from({ length: 41 }, (_, k) => pageAt(camera, box, gripAt(placed, by, k / 40).applyMatrix4(world)));
}

const SHORT_PX = 36;
/** A straight drag this long takes a thing from end to end when its way has no length on the page, such
 * as a knob's. */
const STRAIGHT_PX = 170;
/** How far round a drag may jump at once. More is the other end of a way that closes. */
const ROUND = 0.3;

export function wayBy(camera: Camera, canvas: HTMLElement, build: Matrix4, things: ThingSet, placed: Placed, by: Grip, x: number, y: number): (clientX: number, clientY: number) => number {
  const path = pathOn(camera, canvas, build, things, placed, by);
  const from = things.want(placed.ref);
  const long = path.reduce((sum, at, k) => sum + (k === 0 ? 0 : at.distanceTo(path[k - 1] as typeof at)), 0);
  if (long < SHORT_PX) return (clientX, clientY) => from + (clientX - x - (clientY - y)) / STRAIGHT_PX;
  const spot = pageAt(camera, canvas.getBoundingClientRect(), gripAt(placed, by, from).applyMatrix4(build.clone().multiply(new Matrix4().compose(things.root.position, things.root.quaternion, things.root.scale))));
  const slip = spot.sub({ x, y } as typeof spot);
  const closes = (path[0] as typeof slip).distanceTo(path[40] as typeof slip) < 0.4 * long;
  let last = from;
  return (clientX, clientY) => {
    const tip = slip.clone();
    tip.x += clientX;
    tip.y += clientY;
    if (!closes) return nearestOn(path, tip).share;
    const [low, high] = [Math.max(0, Math.floor((last - ROUND) * 40)), Math.min(40, Math.ceil((last + ROUND) * 40))];
    last = (low + nearestOn(path.slice(low, high + 1), tip).share * (high - low)) / 40;
    return last;
  };
}

/** Round values to mark along a thing's way. */
function marksOf({ input, from, to, ready, whileMoving }: Thing): readonly number[] {
  if (ready === null || whileMoving || input.yes) return [];
  const [low, high] = [Math.min(from, to), Math.max(from, to)];
  const all = input.unit === "m" ? [0.02, 0.05, 0.1, 0.2, 0.5, 1, 2, 4] : input.log ? [1, 10, 100, 1000, 10000, 100000] : Array.from({ length: 21 }, (_, k) => (Math.ceil(low / 5) + k) * 5);
  return all.filter((value) => value >= low && value <= high);
}

/** A thing's way, faint until a hand is on it. */
function Way({ placed, held }: { placed: Placed; held: boolean }) {
  const { thing } = placed;
  const line = useMemo(() => {
    const points = Array.from({ length: 33 }, (_, k) => gripAt(placed, "thing", k / 32));
    return new TubeGeometry(new CatmullRomCurve3(points), 48, 0.3, 6);
  }, [placed]);
  const tick = useMemo(() => new SphereGeometry(1, 10, 8), []);
  useEffect(() => () => line.dispose(), [line]);
  useEffect(() => () => tick.dispose(), [tick]);
  const marks = useMemo(() => marksOf(thing).map((value) => ({ value, at: gripAt(placed, "thing", thing.share(value)) })), [placed, thing]);
  if (thing.ready === null && !held) return null;
  return (
    <>
      <mesh geometry={line} raycast={NO_HIT} renderOrder={5}>
        <meshBasicMaterial color={INK} depthWrite={false} opacity={held ? 0.6 : 0.25} toneMapped={false} transparent />
      </mesh>
      {marks.map(({ value, at }) => (
        <mesh geometry={tick} key={value} position={at} raycast={NO_HIT} renderOrder={6}>
          <meshBasicMaterial color={INK} depthWrite={false} opacity={held ? 0.9 : 0.4} toneMapped={false} transparent />
        </mesh>
      ))}
      {held ? marks.map(({ value, at }) => <Word at={at.clone().add(new Vector3(3, 0, 3))} key={value} strong text={inputText(thing.input, value)} />) : null}
    </>
  );
}

/** A finger finds a thing this far around its middle, in CSS px. */
const FINGER_PX = 23;
type Handlers = { readonly down: (event: ThreeEvent<PointerEvent>) => void; readonly over: (event: ThreeEvent<PointerEvent> | null) => void };

/** Room for a finger around a grip that is small on the page. What stands in front of its middle comes
 * first. */
function Finger({ placed, by, things, down, over }: Handlers & { placed: Placed; by: Grip; things: ThingSet }) {
  const node = useRef<Mesh>(null);
  const wide = useRef(1);
  const world = useMemo(() => new Vector3(), []);
  useFrame(({ camera, size }) => {
    if (node.current === null) return;
    gripAt(placed, by, things.shown(placed.ref), node.current.position);
    node.current.getWorldPosition(world);
    const tall = "fov" in camera ? 2 * camera.position.distanceTo(world) * Math.tan(((camera.fov as number) * Math.PI) / 360) : (camera.top - camera.bottom) / camera.zoom;
    wide.current = Math.max((FINGER_PX / size.height) * tall, by === "slider" || placed.ball !== null ? 5 : Math.min(placed.radius, 12));
  });
  const raycast = (ray: Raycaster, hits: Intersection[]) => {
    const object = node.current;
    if (object === null) return;
    const middle = object.getWorldPosition(new Vector3());
    const distance = middle.clone().sub(ray.ray.origin).dot(ray.ray.direction);
    const point = ray.ray.at(distance, new Vector3());
    if (distance > ray.near && distance < ray.far && point.distanceTo(middle) <= wide.current) hits.push({ distance, point, object });
  };
  return <mesh onPointerDown={down} onPointerMove={over} onPointerOut={() => over(null)} raycast={raycast} ref={node} />;
}

const KNOB = { roughness: 0.4 };
function OwnThing({ placed, things, held, accent, grab, hovering }: { placed: Placed; things: ThingSet; held: boolean; accent: string; grab: (event: ThreeEvent<PointerEvent>, by: Grip) => void; hovering: (event: ThreeEvent<PointerEvent> | null) => void }) {
  const { thing, moving, still, ball } = placed;
  const knob = useRef<Group>(null);
  const sun = useRef<Group>(null);
  useFrame(() => {
    const share = things.shown(placed.ref);
    if (knob.current !== null) gripAt(placed, "slider", share, knob.current.position);
    if (sun.current !== null) gripAt(placed, "thing", share, sun.current.position);
  });
  const on = (by: Grip): Handlers => ({ down: (event) => grab(event, by), over: hovering });
  const whole = on("thing");
  return (
    <>
      <Way held={held} placed={placed} />
      {/* What stands in front of a thing keeps the pointer off it. */}
      <primitive object={still} onPointerDown={(event: ThreeEvent<PointerEvent>) => event.stopPropagation()} />
      <primitive object={moving} onPointerDown={whole.down} onPointerMove={whole.over} onPointerOut={() => whole.over(null)}>
        {ball === null ? null : (
          <group position={ball}>
            <mesh>
              <sphereGeometry args={[5, 28, 20]} />
              <meshStandardMaterial color={accent} {...KNOB} />
            </mesh>
            <mesh position={[0, 0, -6]} raycast={NO_HIT} rotation={[Math.PI / 2, 0, 0]}>
              <cylinderGeometry args={[1.1, 1.1, 8, 12]} />
              <meshStandardMaterial color={INK} {...KNOB} />
            </mesh>
          </group>
        )}
      </primitive>
      {thing.ready !== "sun" ? null : (
        <group onPointerDown={whole.down} onPointerMove={whole.over} onPointerOut={() => whole.over(null)} ref={sun}>
          <SunBall lux={() => thing.value(things.shown(placed.ref))} />
        </group>
      )}
      <Finger by="thing" placed={placed} things={things} {...whole} />
      {thing.rail === null ? null : (
        <>
          <group ref={knob}>
            <mesh castShadow raycast={NO_HIT}>
              <sphereGeometry args={[5, 28, 20]} />
              <meshStandardMaterial color={accent} {...KNOB} />
            </mesh>
          </group>
          <Finger by="slider" placed={placed} things={things} {...on("slider")} />
        </>
      )}
    </>
  );
}

export function OwnThings({ room, things, accent, grab, hovering }: { room: Room; things: ThingSet; accent: string; grab: (event: ThreeEvent<PointerEvent>, placed: Placed, by: Grip) => void; hovering: (event: ThreeEvent<PointerEvent> | null, placed: Placed) => void }) {
  const { held } = useRoom(room);
  const { camera, gl } = useThree();
  // Where each thing and its way are on the page, for a script that tries them.
  useEffect(() => {
    const path = (placed: Placed, by: Grip) => pathOn(camera, gl.domElement, room.build.matrixWorld, things, placed, by).map(({ x, y }) => [x, y]);
    things.root.userData.probe = () => ({
      problems: things.problems,
      things: things.placed.map((placed) => {
        const { name, input, from, to, whileMoving, snaps, rail } = placed.thing;
        return { name, input: input.name, in: input.from, channel: input.channel, from, to, whileMoving, snaps, share: things.want(placed.ref), way: path(placed, "thing"), slider: rail === null ? null : path(placed, "slider") };
      }),
    });
  }, [camera, gl, room, things]);
  const colour = accent === "" ? "#ff6a13" : accent;
  return (
    <primitive name="stage-things" object={things.root} visible={!room.away}>
      {things.placed.map((placed) => (
        <OwnThing accent={colour} grab={(event, by) => grab(event, placed, by)} held={held === placed.ref} hovering={(event) => hovering(event, placed)} key={placed.ref} placed={placed} things={things} />
      ))}
    </primitive>
  );
}
