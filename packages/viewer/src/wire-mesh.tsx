// Adapted from maker-sandbox (MIT, Copyright 2026 Alwurts).
import { useEffect, useMemo } from "react";
import { BackSide, BoxGeometry, CatmullRomCurve3, MeshStandardMaterial, Quaternion, SphereGeometry, TubeGeometry, Vector3 } from "three";
import type { DrawnSolder, DrawnWire } from "./draw";
import type { Vec3, WireEnd } from "./protocol";

const WIRE_RADIUS_MM = 0.5;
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

export function WireMesh({ wire }: { wire: DrawnWire }) {
  const geometry = useMemo(() => {
    const curve = new CatmullRomCurve3(wire.points.map((point) => new Vector3(...point)));
    curve.curveType = "centripetal";
    return new TubeGeometry(curve, Math.max(wire.points.length * 2, 8), WIRE_RADIUS_MM, 8, false);
  }, [wire]);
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
