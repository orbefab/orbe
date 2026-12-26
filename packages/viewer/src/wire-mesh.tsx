// Adapted from maker-sandbox (MIT, Copyright 2026 Alwurts).
import { useEffect, useLayoutEffect, useMemo, useRef } from "react";
import { BackSide, BoxGeometry, CatmullRomCurve3, CircleGeometry, type InstancedMesh, MeshStandardMaterial, Quaternion, SphereGeometry, TubeGeometry, Vector3 } from "three";
import type { DrawnSolder, DrawnWire } from "./draw";
import { filletGeometry, type Joint, placeJoints } from "./joints";
import type { Vec3, WireEnd } from "./protocol";

export const WIRE_RADIUS_MM = 0.5;
/** A female housing's length. The session routes each wire out of its housings, with the same
 * length and `INSERT_MM` in `packages/session/src/built/wire.rs`. */
const HOUSING_MM = 14;
/** How far a female housing slides over the lead's tip. */
const INSERT_MM = 2.5;
const HOUSING_WIDTH_MM = 2.5;
const housingGeometry = new BoxGeometry(HOUSING_WIDTH_MM, HOUSING_MM, HOUSING_WIDTH_MM);
const housingMaterial = new MeshStandardMaterial({ color: "#161616", roughness: 0.55, metalness: 0 });
housingMaterial.shadowSide = BackSide;
const Y = new Vector3(0, 1, 0);

function along(point: Vec3, axis: Vec3, distance: number): Vec3 {
  return [point[0] + axis[0] * distance, point[1] + axis[1] * distance, point[2] + axis[2] * distance];
}

/** A female housing over the lead's tip. */
function Housing({ end }: { end: WireEnd }) {
  const turn = useMemo(() => new Quaternion().setFromUnitVectors(Y, new Vector3(...end.axis)), [end]);
  return (
    <mesh
      castShadow
      geometry={housingGeometry}
      material={housingMaterial}
      position={along(end.at, end.axis, HOUSING_MM / 2 - INSERT_MM)}
      quaternion={turn}
      receiveShadow
    />
  );
}

/** The line a wire through `points` bends along. */
export function wireCurve(points: readonly Vec3[]): CatmullRomCurve3 {
  const curve = new CatmullRomCurve3(points.map((point) => new Vector3(...point)));
  curve.curveType = "centripetal";
  return curve;
}

export function WireMesh({ wire }: { wire: DrawnWire }) {
  const geometry = useMemo(
    () => new TubeGeometry(wireCurve(wire.points), Math.max(wire.points.length * 2, 8), WIRE_RADIUS_MM, 8, false),
    [wire],
  );
  useEffect(() => () => geometry.dispose(), [geometry]);
  return (
    <group>
      <mesh castShadow geometry={geometry} receiveShadow>
        {/* Insulation. A wire is plastic, and its colour is the insulation's. */}
        <meshStandardMaterial color={wire.colour} metalness={0} roughness={0.38} shadowSide={BackSide} />
      </mesh>
      <Housing end={wire.ends[0]} />
      <Housing end={wire.ends[1]} />
    </group>
  );
}

/** A wire, a bridge, a joint or a cut on a hole board's copper side. */
export function SolderMesh({ mark }: { mark: DrawnSolder }) {
  const [first] = mark.points;
  const dome = mark.points.length === 1;
  const geometry = useMemo(() => {
    if (dome) return new SphereGeometry(1, 14, 8);
    const curve = new CatmullRomCurve3(mark.points.map((point) => new Vector3(...point)), false, "catmullrom", 0);
    return new TubeGeometry(curve, Math.max(mark.points.length * 6, 8), mark.radius, 8, false);
  }, [mark, dome]);
  useEffect(() => () => geometry.dispose(), [geometry]);
  return (
    <mesh castShadow geometry={geometry} position={dome ? first : [0, 0, 0]} receiveShadow scale={dome ? [mark.radius, mark.height, mark.radius] : 1}>
      <meshStandardMaterial color={mark.colour} metalness={mark.metal ? 0.7 : 0} roughness={mark.metal ? 0.3 : 0.5} shadowSide={BackSide} />
    </mesh>
  );
}

/** Every joint of a scene, in one draw. */
export function JointMesh({ joints }: { joints: readonly Joint[] }) {
  const mesh = useRef<InstancedMesh>(null);
  const geometry = useMemo(() => filletGeometry(), []);
  useEffect(() => () => geometry.dispose(), [geometry]);
  useLayoutEffect(() => {
    if (mesh.current !== null) placeJoints(mesh.current, joints);
  }, [joints]);
  return (
    <instancedMesh args={[geometry, undefined, joints.length]} castShadow key={joints.length} receiveShadow ref={mesh}>
      <meshStandardMaterial color="#dcdad4" metalness={1} name="solder" roughness={0.18} shadowSide={BackSide} />
    </instancedMesh>
  );
}

/** Where a strip is cut: the copper is drilled away down to the board, around the hole. */
export function CutMesh({ mark, up }: { mark: DrawnSolder; up: number }) {
  const [at] = mark.points as readonly [Vec3];
  const ring = useMemo(() => new CircleGeometry(1.32, 20), []);
  const hole = useMemo(() => new CircleGeometry(0.5, 12), []);
  useEffect(() => () => {
    ring.dispose();
    hole.dispose();
  }, [ring, hole]);
  const turn: Vec3 = [(-up * Math.PI) / 2, 0, 0];
  return (
    <group position={[at[0], at[1] + up * 0.17, at[2]]} rotation={[...turn]}>
      <mesh geometry={ring} receiveShadow>
        <meshStandardMaterial color="#8f6a35" metalness={0} name="cut" roughness={0.8} />
      </mesh>
      <mesh geometry={hole} position={[0, 0, 0.03]}>
        <meshStandardMaterial color="#120d08" metalness={0} name="cut" roughness={0.9} />
      </mesh>
    </group>
  );
}
