// What a person takes hold of around the build, drawn: the wooden hand, wall and box, and the simple
// shapes a scene's own things are made of. The hand is made around the point a sensor sees: its palm
// lies at the origin, and it stands back along +Y.

import { type BufferGeometry, CanvasTexture, CapsuleGeometry, CylinderGeometry, Group, Mesh, MeshBasicMaterial, MeshStandardMaterial, PlaneGeometry, RepeatWrapping, SphereGeometry, SRGBColorSpace, Vector3 } from "three";
import { RoundedBoxGeometry } from "three/addons/geometries/RoundedBoxGeometry.js";
import type { Shape } from "./things";

/** Half of what the hand takes up across the line and along its fingers, in mm. */
export const SPAN = [19, 36] as const;

/** Fine streaks along the wood. */
function woodGrain(ground: string): CanvasTexture {
  const canvas = document.createElement("canvas");
  canvas.width = 128;
  canvas.height = 64;
  const pen = canvas.getContext("2d") as CanvasRenderingContext2D;
  pen.fillStyle = ground;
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

let made: { readonly pale: MeshStandardMaterial; readonly dark: MeshStandardMaterial } | undefined;
const wood = () => (made ??= { pale: new MeshStandardMaterial({ map: woodGrain("#e0b67c"), roughness: 0.6 }), dark: new MeshStandardMaterial({ map: woodGrain("#b98250"), roughness: 0.6 }) });

/** A capsule from `a` to `b`. */
function bone(a: Vector3, b: Vector3, radius: number): Mesh {
  const mesh = new Mesh(new CapsuleGeometry(radius, a.distanceTo(b), 6, 14), wood().pale);
  mesh.position.lerpVectors(a, b, 0.5);
  mesh.quaternion.setFromUnitVectors(new Vector3(0, 1, 0), b.clone().sub(a).normalize());
  return mesh;
}

/** A hand such as people draw from: pale pieces on darker joints. The palm lies on the origin and
 * faces -Y, and the fingers point to -Z, a little bent. */
function hand(): Group {
  const whole = new Group();
  const joint = (at: Vector3, radius: number) => {
    const ball = new Mesh(new SphereGeometry(radius, 14, 10), wood().dark);
    ball.position.copy(at);
    whole.add(ball);
  };
  const palm = new Mesh(new RoundedBoxGeometry(27, 7.4, 27, 5, 3.4), wood().pale);
  palm.position.set(0, 4.2, 4);
  whole.add(palm);
  const wrist = new Vector3(0, 4.4, 19.5);
  joint(wrist, 5);
  const arm = new Mesh(new RoundedBoxGeometry(17, 9, 15, 5, 4.2), wood().pale);
  arm.position.set(0, 4.6, 28);
  whole.add(arm);
  const finger = (from: Vector3, side: number, down: number, lengths: readonly number[], radius: number) => {
    let at = from.clone();
    let bend = 0.05;
    joint(at, radius * 0.94);
    for (const length of lengths) {
      const way = new Vector3(Math.sin(side) * Math.cos(bend), -Math.sin(bend), -Math.cos(side) * Math.cos(bend));
      whole.add(bone(at.clone().addScaledVector(way, radius * 0.95), at.clone().addScaledVector(way, length - radius * 0.95), radius));
      at = at.clone().addScaledVector(way, length);
      if (length !== lengths.at(-1)) joint(at, radius * 0.94);
      bend += down;
    }
  };
  for (const [x, side, reach] of [
    [-10.2, -0.1, 0.92],
    [-3.5, -0.02, 1.04],
    [3.3, 0.05, 0.98],
    [9.9, 0.15, 0.78],
  ] as const) {
    finger(new Vector3(x, 4.2, -10.5), side, 0.13, [11.5 * reach, 9 * reach, 7.6 * reach], 3);
  }
  finger(new Vector3(-13, 3.8, 8), -0.85, 0.1, [11.5, 9.5], 3.3);
  return whole;
}

function smooth(whole: Group): Group {
  whole.traverse((each) => {
    if (!(each instanceof Mesh)) return;
    each.castShadow = true;
    each.receiveShadow = true;
    each.userData.lookSmooth = true;
  });
  return whole;
}
export const handProp = (): Group => smooth(hand());

/** A plank on two feet, `tall` mm high along z, its face toward -Y. */
export function wallProp(tall: number): Group {
  const whole = new Group();
  const board = new Mesh(new RoundedBoxGeometry(66, 6, tall, 4, 1.6), wood().pale);
  board.position.y = 3;
  whole.add(board);
  for (const x of [-22, 22]) {
    const foot = new Mesh(new RoundedBoxGeometry(7, 13, 5, 3, 1.4), wood().dark);
    foot.position.set(x, 11, 2.5 - tall / 2);
    whole.add(foot);
  }
  return smooth(whole);
}

/** A wooden block with a darker band, `tall` mm high along z, its face toward -Y. */
export function boxProp(tall: number): Group {
  const whole = new Group();
  const block = new Mesh(new RoundedBoxGeometry(34, 34, tall, 4, 2.4), wood().pale);
  const band = new Mesh(new RoundedBoxGeometry(34.6, 34.6, 5, 3, 1.4), wood().dark);
  for (const each of [block, band]) {
    each.position.y = 17;
    whole.add(each);
  }
  return smooth(whole);
}

/** A board with a groove for a slider's knob, `long` mm from end to end, with a name on it. */
export function railProp(long: number, name: string): { readonly body: Group; readonly plain: Group } {
  const [body, plain] = [new Group(), new Group()];
  const board = new Mesh(new RoundedBoxGeometry(long + 14, 17, 4, 4, 1.8), wood().pale);
  board.position.set(long / 2, 0, 2);
  const groove = new Mesh(new RoundedBoxGeometry(long + 3, 2.4, 0.8, 2, 0.4), wood().dark);
  groove.position.set(long / 2, 2.6, 4);
  body.add(board, groove);
  const label = letters(name, 4.2, "#5a3a1c");
  label.position.set(long / 2, -4.6, 4.15);
  plain.add(label);
  return { body: smooth(body), plain };
}

/** Words lying flat, read from -Y, `high` mm tall. */
function letters(text: string, high: number, ink: string): Mesh {
  const canvas = document.createElement("canvas");
  const pen = canvas.getContext("2d") as CanvasRenderingContext2D;
  const font = "600 96px system-ui, sans-serif";
  pen.font = font;
  canvas.width = Math.ceil(pen.measureText(text).width) + 16;
  canvas.height = 128;
  pen.font = font;
  pen.textBaseline = "middle";
  pen.fillStyle = ink;
  pen.fillText(text, 8, 68);
  const map = new CanvasTexture(canvas);
  map.colorSpace = SRGBColorSpace;
  map.anisotropy = 8;
  return new Mesh(new PlaneGeometry((high * canvas.width) / 128, high), new MeshBasicMaterial({ map, transparent: true, depthWrite: false, toneMapped: false }));
}

/** The shapes of a thing. What is `plain` keeps its own look, such as glass and words. */
export function shapesProp(shapes: readonly Shape[]): { readonly body: Group; readonly plain: Group } {
  const [body, plain] = [new Group(), new Group()];
  for (const { kind, size, at, color, round, text, ink } of shapes) {
    const [x, y, z] = size;
    const put = (mesh: Mesh, into: Group, up = 0) => {
      const holder = new Group();
      holder.matrixAutoUpdate = false;
      holder.matrix.copy(at);
      mesh.position.z = up;
      holder.add(mesh);
      into.add(holder);
    };
    if (kind !== "text") {
      let geometry: BufferGeometry;
      if (kind === "ball") geometry = new SphereGeometry(x / 2, 36, 24);
      // Three's cylinder stands along y.
      else if (kind === "cylinder") geometry = new CylinderGeometry(x / 2, x / 2, z, 40).rotateX(Math.PI / 2);
      else geometry = new RoundedBoxGeometry(x, y, z, 3, round);
      const glass = color === "glass";
      const material = glass
        ? new MeshStandardMaterial({ color: "#cfe3ee", transparent: true, opacity: 0.22, roughness: 0.1, depthWrite: false })
        : color === "wood"
          ? wood().pale
          : color === "dark wood"
            ? wood().dark
            : new MeshStandardMaterial({ color, roughness: 0.62 });
      put(new Mesh(geometry, material), glass ? plain : body);
    }
    if (text === undefined) continue;
    const high = kind === "text" ? y : Math.min(y * 0.7, (x * 0.9) / (text.length * 0.62));
    put(letters(text, high, kind === "text" ? color : ink), plain, kind === "text" ? 0.1 : z / 2 + 0.08);
  }
  return { body: smooth(body), plain };
}
