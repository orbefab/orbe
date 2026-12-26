// The build in its hand and the block on the bench, drawn, and the drags that move them.

import { type ThreeEvent, useFrame } from "@react-three/fiber";
import { type RefObject, useEffect, useLayoutEffect, useMemo, useSyncExternalStore } from "react";
import { type Camera, CanvasTexture, Color, Mesh, MeshStandardMaterial, Plane, Raycaster, RepeatWrapping, Shape, SRGBColorSpace, Vector2, Vector3 } from "three";
import { RoundedBoxGeometry } from "three/addons/geometries/RoundedBoxGeometry.js";
import type { Command, FrameMessage, Reply } from "./protocol";
import { BLOCK, caught, type Lean, MOST, type Room, type RoomState } from "./room";

export function useRoom(room: Room): RoomState {
  return useSyncExternalStore(room.subscribe, room.get);
}

/** How the build is held, in words a person on its near side would use. */
export function leanWords({ side, front }: Lean): string {
  const say = (value: number, more: string, less: string) => (Math.abs(value) < 0.5 ? [] : [`${Math.round(Math.abs(value))}° ${value > 0 ? more : less}`]);
  const words = [...say(side, "right", "left"), ...say(front, "front", "back")];
  return words.length === 0 ? "Flat" : words.join(", ");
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
  const near = new Vector3().crossVectors(right, new Vector3(0, 1, 0));
  const perPx = MOST / Math.min(260, Math.max(150, Math.min(view.width, view.height) * 0.42));
  return (clientX, clientY) => {
    const [dx, dy] = [(clientX - x) * perPx, (clientY - y) * perPx];
    return caught(from.side + right.x * dx + near.x * dy, from.front + right.z * dx + near.z * dy, from.turn);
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

/** Fine streaks along the wood. */
function woodGrain(): CanvasTexture {
  const canvas = document.createElement("canvas");
  canvas.width = 128;
  canvas.height = 64;
  const pen = canvas.getContext("2d") as CanvasRenderingContext2D;
  pen.fillStyle = "#e0b67c";
  pen.fillRect(0, 0, 128, 64);
  let seed = 11;
  const next = () => ((seed = (seed * 16807) % 2147483647) / 2147483647);
  for (let k = 0; k < 46; k += 1) {
    pen.strokeStyle = `rgba(${next() > 0.5 ? "120,72,30" : "255,226,176"},${0.06 + next() * 0.16})`;
    pen.lineWidth = 0.4 + next() * 1.6;
    const y = next() * 64;
    pen.beginPath();
    pen.moveTo(0, y);
    pen.bezierCurveTo(40, y + next() * 6 - 3, 84, y + next() * 6 - 3, 128, y);
    pen.stroke();
  }
  const texture = new CanvasTexture(canvas);
  texture.colorSpace = SRGBColorSpace;
  texture.wrapS = RepeatWrapping;
  texture.wrapT = RepeatWrapping;
  return texture;
}

/** The block, as a mesh the scene dresses like its parts. */
export function useOffcut(room: Room): Mesh | null {
  const mesh = useMemo(() => {
    const [x, y, z] = BLOCK;
    const made = new Mesh(new RoundedBoxGeometry(2 * x, 2 * y, 2 * z, 3, 1.4), new MeshStandardMaterial({ map: woodGrain(), roughness: 0.6 }));
    made.castShadow = true;
    made.receiveShadow = true;
    made.userData.lookSmooth = true;
    return made;
  }, []);
  useEffect(
    () => () => {
      mesh.geometry.dispose();
      mesh.material.map?.dispose();
      mesh.material.dispose();
    },
    [mesh]
  );
  useLayoutEffect(() => {
    room.offcut.add(mesh);
    return () => void room.offcut.remove(mesh);
  }, [mesh, room]);
  return mesh;
}

/** Where a pointer lands on the level the block was taken at, so it stays under the hand. */
export function onBench(camera: Camera, canvas: HTMLElement, height: number): (clientX: number, clientY: number) => Vector3 | null {
  const plane = new Plane(new Vector3(0, 1, 0), -height);
  const ray = new Raycaster();
  return (clientX, clientY) => {
    const box = canvas.getBoundingClientRect();
    ray.setFromCamera(new Vector2(((clientX - box.left) / box.width) * 2 - 1, -((clientY - box.top) / box.height) * 2 + 1), camera);
    return ray.ray.intersectPlane(plane, new Vector3());
  };
}

/** What the sensor hears, as a faint fan on the bench, and the line to the block. Both show while a
 * hand moves the block, and the fan stays while the person tries the build. */
function Fan({ room, always, accent }: { room: Room; always: boolean; accent: string }) {
  const { distance, blockHeld } = useRoom(room);
  const { hears } = room;
  const shape = useMemo(() => {
    const made = new Shape();
    const [far, half] = [300, (15 * Math.PI) / 180];
    made.moveTo(0, 0);
    for (let k = -12; k <= 12; k += 1) made.lineTo(Math.sin((k / 12) * half) * far, Math.cos((k / 12) * half) * far);
    return made;
  }, []);
  if (hears === null || !(always || blockHeld)) return null;
  const turn = Math.atan2(-hears.along.x, -hears.along.z);
  const colour = new Color(accent === "" ? "#ff6a13" : accent);
  const pale = new Color("#ffffff");
  return (
    <group position={[hears.from.x, hears.floor + 0.35, hears.from.z]} rotation={[0, turn, 0]}>
      <mesh raycast={() => {}} renderOrder={-10} rotation={[-Math.PI / 2, 0, 0]}>
        <shapeGeometry args={[shape]} />
        <meshBasicMaterial color={pale} depthWrite={false} opacity={blockHeld ? 0.13 : 0.06} toneMapped={false} transparent />
      </mesh>
      {distance === null ? null : (
        <mesh position={[0, 0.1, -distance / 2]} raycast={() => {}} renderOrder={-9} rotation={[-Math.PI / 2, 0, 0]}>
          <planeGeometry args={[1.2, distance]} />
          <meshBasicMaterial color={colour} depthWrite={false} toneMapped={false} transparent />
        </mesh>
      )}
    </group>
  );
}

/** The block a hand slides on the bench in front of the distance sensor. */
export function BlockOnBench({ room, always, accent, grab, hovering }: { room: Room; always: boolean; accent: string; grab: (event: ThreeEvent<PointerEvent>) => void; hovering: (event: ThreeEvent<PointerEvent> | null) => void }) {
  useOffcut(room);
  if (room.hears === null) return null;
  return (
    <>
      <Fan accent={accent} always={always} room={room} />
      <primitive name="stage-block" object={room.offcut} onPointerDown={grab} onPointerMove={(event: ThreeEvent<PointerEvent>) => hovering(event)} onPointerOut={() => hovering(null)} />
    </>
  );
}
