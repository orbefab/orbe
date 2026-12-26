// The soldering of a board, drawn from where legs go through it: each leg is led into its hole, and
// a fillet of solder climbs it on the copper side.
import { BufferAttribute, type InstancedMesh, LatheGeometry, Matrix4, Mesh, type Object3D, Quaternion, Vector2, Vector3 } from "three";
import type { DrawnScene } from "./draw";

/** A drilled hole of a board, in the viewer's world: its place on the copper side, which way that
 * side faces, and its radius. */
interface Hole {
  readonly at: Vector3;
  readonly out: Vector3;
  readonly radius: number;
}

export interface Joint {
  readonly at: Vector3;
  readonly out: Vector3;
  readonly radius: number;
}

/** The far ends of a scene's legs may stand beside their hole by this much, in mm. */
const LEAD_MM = 6;
/** How far a part may lie from its hole and still pass for centred. */
const CLOSE_MM = 0.12;
const LEG_MM = 0.95;

/** Every hole of the boards in `root`, on the side that faces away from their parts. */
function holesOf(root: Object3D): Hole[] {
  const holes: Hole[] = [];
  root.traverse((object) => {
    if (!(object instanceof Mesh) || object.name !== "holes") return;
    const uv = object.geometry.getAttribute("uv");
    const at = object.geometry.getAttribute("position");
    const normal = object.geometry.getAttribute("normal");
    if (uv === undefined) return;
    const corner = new Vector3();
    for (let first = 0; first + 9 < at.count; first += 10) {
      if (normal.getZ(first) > 0) continue;
      const middle = new Vector3();
      for (let k = 0; k < 10; k += 1) middle.add(corner.fromBufferAttribute(at, first + k));
      middle.multiplyScalar(0.1).applyMatrix4(object.matrixWorld);
      const radius = corner.fromBufferAttribute(at, first).applyMatrix4(object.matrixWorld).distanceTo(middle);
      holes.push({ at: middle, out: new Vector3(0, 0, -1).transformDirection(object.matrixWorld), radius });
    }
  });
  return holes;
}

/** Leads each trimmed leg of `drawn` into the hole it is soldered in, and gives the joints. */
export function seat(drawn: DrawnScene): Joint[] {
  const holes = holesOf(drawn.root);
  const joints: Joint[] = [];
  const add = (hole: Hole) => {
    if (joints.every((joint) => joint.at.distanceTo(hole.at) > 0.6)) joints.push({ at: hole.at, out: hole.out, radius: Math.min(Math.max(hole.radius * 1.75, 0.72), 1.15) });
  };
  const nearest = (point: Vector3, taken: ReadonlySet<Hole>): Hole | undefined => {
    let best: Hole | undefined;
    let reach = LEAD_MM;
    for (const hole of holes) {
      const away = taken.has(hole) ? LEAD_MM : Math.hypot(hole.at.x - point.x, hole.at.z - point.z);
      if (away < reach) [best, reach] = [hole, away];
    }
    return best;
  };
  for (const mark of drawn.solder) {
    if (mark.points.length !== 1 || !mark.metal) continue;
    const [x, y, z] = mark.points[0] as readonly [number, number, number];
    const hole = nearest(new Vector3(x, y, z), new Set());
    if (hole !== undefined) add(hole);
  }
  drawn.root.traverse((group) => {
    const trim = group.userData.orbeTrim as number | undefined;
    if (trim === undefined) return;
    const back = group.matrixWorld.clone().invert();
    const legs: { mesh: Mesh; at: Vector3; count: number }[] = [];
    const point = new Vector3();
    const into = new Matrix4();
    const own = group.children[0];
    own?.traverse((mesh) => {
      if (!(mesh instanceof Mesh)) return;
      into.multiplyMatrices(back, mesh.matrixWorld);
      const at = mesh.geometry.getAttribute("position");
      for (let k = 0; k < at.count; k += 1) {
        point.fromBufferAttribute(at, k).applyMatrix4(into);
        if (Math.abs(point.z - trim) > 0.01) continue;
        const leg = legs.find((each) => each.mesh === mesh && Math.hypot(each.at.x / each.count - point.x, each.at.y / each.count - point.y) < LEG_MM);
        if (leg === undefined) legs.push({ mesh, at: point.clone(), count: 1 });
        else {
          leg.at.add(point);
          leg.count += 1;
        }
      }
    });
    const taken = new Set<Hole>();
    const moves = legs.flatMap(({ mesh, at, count }) => {
      const foot = at.divideScalar(count);
      const hole = nearest(foot.clone().applyMatrix4(group.matrixWorld), taken);
      if (hole === undefined) return [];
      taken.add(hole);
      add(hole);
      const to = hole.at.clone().applyMatrix4(back).sub(foot);
      return [{ mesh, foot, to: new Vector2(to.x, to.y) }];
    });
    const far = Math.max(0, ...moves.map((move) => move.to.length()));
    if (far < CLOSE_MM) return;
    // Legs that spread start under a body that stands a little off the board, as when a person
    // bends them by hand.
    const lift = far > 0.5 ? Math.min(far * 0.8, 3) : 0;
    for (const { mesh, foot, to } of moves) {
      into.multiplyMatrices(back, mesh.matrixWorld);
      const out = into.clone().invert();
      const at = mesh.geometry.getAttribute("position") as BufferAttribute;
      let top = 0;
      for (let k = 0; k < at.count; k += 1) {
        point.fromBufferAttribute(at, k).applyMatrix4(into);
        if (Math.hypot(point.x - foot.x, point.y - foot.y) < LEG_MM && point.z < 8) top = Math.max(top, point.z);
      }
      for (let k = 0; k < at.count; k += 1) {
        point.fromBufferAttribute(at, k).applyMatrix4(into);
        if (Math.hypot(point.x - foot.x, point.y - foot.y) > LEG_MM || point.z > top + 1e-3) continue;
        // A leg that starts at the body's foot has no corner between its two ends, so it runs
        // straight from the body to the mouth of the hole, and the joint below hides its end.
        const straight = top <= 0.01;
        const low = straight ? (point.z > top - 0.01 ? 0 : 1) : point.z <= 0.01 ? 1 : lift > 0 ? 0 : Math.max(0, 1 - point.z / Math.max(top, 0.01));
        point.x += to.x * low;
        point.y += to.y * low;
        if (low === 1) point.z = straight && lift > 0 ? -lift - 0.4 : point.z - lift;
        point.applyMatrix4(out);
        at.setXYZ(k, point.x, point.y, point.z);
      }
      at.needsUpdate = true;
      mesh.geometry.computeVertexNormals();
      mesh.geometry.computeBoundingBox();
      mesh.geometry.computeBoundingSphere();
    }
    if (lift > 0) group.translateZ(lift);
  });
  drawn.root.updateMatrixWorld(true);
  return joints;
}

/** A fillet one wide and one high: solder climbs a leg in a hollow curve and thins as it spreads. */
export function filletGeometry(): LatheGeometry {
  const profile = [0, 0.08, 0.2, 0.36, 0.56, 0.78, 1].map((t) => new Vector2(1 - 0.66 * Math.sqrt(t) * (0.55 + 0.45 * t), t * t * 0.4 + t * 0.6));
  profile.push(new Vector2(0, 1.02));
  return new LatheGeometry(profile, 12);
}

export function placeJoints(mesh: InstancedMesh, joints: readonly Joint[]): void {
  const turn = new Quaternion();
  const size = new Vector3();
  const place = new Matrix4();
  for (const [k, { at, out, radius }] of joints.entries()) {
    turn.setFromUnitVectors(new Vector3(0, 1, 0), out);
    // No two joints a person makes are alike.
    const odd = 1 + 0.14 * Math.sin(k * 12.9898);
    size.set(radius, 1.15 * odd, radius);
    mesh.setMatrixAt(k, place.compose(at, turn, size));
  }
  mesh.instanceMatrix.needsUpdate = true;
  mesh.computeBoundingSphere();
}
