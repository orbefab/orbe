// A robot's hand: machined shells over dark joints, with one orange ring at the wrist.

import { type BufferGeometry, CapsuleGeometry, CylinderGeometry, Group, Matrix4, Mesh, MeshStandardMaterial, Quaternion, Vector3 } from "three";
import { RoundedBoxGeometry } from "three/addons/geometries/RoundedBoxGeometry.js";
import { finished } from "./dress";
import { FINGERS, WRIST } from "./hand-pose";

export function robotHand(): Group {
  const shell = finished(new MeshStandardMaterial({ color: "#c9ced4", metalness: 0.9, roughness: 0.34 }), { rough: 0.34, room: 1.1 });
  const steel = finished(new MeshStandardMaterial({ color: "#565c66", metalness: 0.85, roughness: 0.4 }), { rough: 0.4 });
  const rubber = finished(new MeshStandardMaterial({ color: "#23262b", metalness: 0, roughness: 0.75 }), { rough: 0.75 });
  const orange = finished(new MeshStandardMaterial({ color: "#ff6a13", metalness: 0, roughness: 0.4 }), { rough: 0.4 });

  const whole = new Group();
  const put = (geometry: BufferGeometry, material: MeshStandardMaterial, at: Vector3, turn?: Quaternion) => {
    const mesh = new Mesh(geometry, material);
    mesh.position.copy(at);
    if (turn !== undefined) mesh.quaternion.copy(turn);
    whole.add(mesh);
  };
  const box = (x: number, y: number, z: number, round: number) => new RoundedBoxGeometry(x, y, z, 3, round);
  const pin = (radius: number, long: number) => new CylinderGeometry(radius, radius, long, 20);
  const flat = new Quaternion().setFromUnitVectors(new Vector3(0, 1, 0), new Vector3(0, 0, 1));
  const at = (x: number, y: number, z: number) => new Vector3(x, y, z);

  // The palm: a dark frame, a plate on its back with a channel to each finger, and four screws.
  put(box(25.6, 5.4, 26, 1.6), steel, at(0, 3.4, 4));
  put(box(20, 2.4, 13.5, 1), shell, at(0, 6.6, 8.6));
  for (const x of [-8.2, 8.2]) for (const z of [4, 13.2]) put(pin(0.95, 0.5), steel, at(x, 7.9, z));
  for (const { at: points } of FINGERS.slice(0, 4)) {
    const { x } = points[0] as Vector3;
    put(new CapsuleGeometry(1.05, 9, 4, 10), shell, at(x * 0.98, 6, -3.6), flat);
  }

  for (const { at: points, radius } of FINGERS) {
    for (let k = 0; k + 1 < points.length; k += 1) {
      const [from, to] = [points[k] as Vector3, points[k + 1] as Vector3];
      const way = to.clone().sub(from);
      const long = way.length();
      way.normalize();
      const side = new Vector3(0, 1, 0).cross(way).normalize();
      const turn = new Quaternion().setFromRotationMatrix(new Matrix4().makeBasis(side, way.clone().cross(side), way));
      const across = new Quaternion().setFromUnitVectors(new Vector3(0, 1, 0), side);
      const last = k + 2 === points.length;
      // The hinge, with a cap at each end of its pin.
      put(pin(radius * 0.66, radius * 1.66), steel, from, across);
      put(pin(radius * 0.34, radius * 1.94), shell, from, across);
      // A dark bone from hinge to hinge, and the shell over it.
      put(box(radius * 1.05, radius * 1.05, long, 0.8), steel, from.clone().addScaledVector(way, long / 2), turn);
      const [open, end] = [radius * 0.56, last ? radius * 0.62 : radius * 0.56];
      const cover = long - open - end;
      const slim = 1 - k * 0.07;
      put(box(radius * 1.9 * slim, radius * 1.78 * slim, cover, 1.3), shell, from.clone().addScaledVector(way, open + cover / 2).add(at(0, 0.25, 0)), turn);
      if (last) put(new CapsuleGeometry(radius * 0.8 * slim, radius * 0.7, 6, 16), rubber, to.clone().addScaledVector(way, -radius * 1.02), turn.clone().multiply(flat));
    }
  }

  // The wrist: a stack of rings along the arm, one of them orange, and the flange it bolts to.
  const ring = (radius: number, long: number, z: number, material: MeshStandardMaterial) => put(pin(radius, long), material, at(0, WRIST.y, z), flat);
  ring(4.1, 8, 20, steel);
  ring(6, 2.2, 21.4, orange);
  ring(5, 3, 23.6, steel);
  ring(6.6, 9.6, 29.6, shell);
  ring(5.6, 0.8, 34.7, steel);
  for (let k = 0; k < 6; k += 1) put(pin(0.62, 0.7), shell, at(4.4 * Math.cos((k * Math.PI) / 3), WRIST.y + 4.4 * Math.sin((k * Math.PI) / 3), 35.1), flat);
  return whole;
}
