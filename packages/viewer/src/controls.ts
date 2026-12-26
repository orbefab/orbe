// What a hand can touch in a drawn scene, and where each one's mark stands: a button's cap, a
// keypad's key, a knob, a slider, a stick's cap, or the glass of a touch panel.

import { type Mesh, type Object3D, Vector3 } from "three";
import { type DialBinding, type DrawnScene, drawnBox, isPickTarget, type SliderBinding, type StickBinding, tagOf, within } from "./draw";
import type { LiveParam, Ref, SceneMessage } from "./protocol";
import type { ScreenBinding } from "./screen";

/** Where a mark lies, in the viewer's world: a flat outline square to `axis`, which points out of
 * the part, just above what a hand touches. */
export interface Place {
  readonly middle: Vector3;
  readonly axis: Vector3;
  /** The part's own +X across the mark. */
  readonly across: Vector3;
  /** Half the width and height of what it goes around, in mm. */
  readonly half: readonly [number, number];
  /** Half the width of a round one, or undefined for one with corners. */
  readonly radius: number | undefined;
}

interface Common {
  /** The ref hover shows. */
  readonly ref: Ref;
  /** What a hand does to it, such as `Press btn1`. */
  readonly does: string;
  /** The switch a push on it closes. */
  readonly press: Ref | undefined;
  readonly place: Place;
  /** The part whose keys are too many to mark one by one, such as `keypad`. */
  readonly group: string | undefined;
}

export type Control =
  | (Common & { readonly kind: "button"; readonly press: Ref })
  | (Common & { readonly kind: "dial"; readonly dial: DialBinding })
  | (Common & { readonly kind: "slider"; readonly slider: SliderBinding; readonly param: LiveParam })
  | (Common & { readonly kind: "stick"; readonly stick: StickBinding })
  | (Common & { readonly kind: "glass"; readonly screen: ScreenBinding });

/** From this many buttons in one part, one outline goes around them all. */
const KEYS = 4;

/** Whether `ref` is a button a board carries to run it, its reset or its boot button, rather than
 * one the circuit is used with. */
export const isBoardButton = (ref: Ref) => ref.includes(".") && /(reset|boot)$/i.test(ref);

/** Every point of the meshes that draw under `node`, in the world. */
function points(node: Object3D): Vector3[] {
  const all: Vector3[] = [];
  node.updateMatrixWorld(true);
  node.traverse((object) => {
    const mesh = object as Mesh;
    if (!mesh.isMesh || !mesh.visible || isPickTarget(mesh)) return;
    const position = mesh.geometry.getAttribute("position");
    for (let index = 0; index < (position?.count ?? 0); index += 1) all.push(new Vector3().fromBufferAttribute(position as never, index).applyMatrix4(mesh.matrixWorld));
  });
  return all;
}

/** The place around `all`, seen along `axis`, about `centre` when the part turns about it. */
function placeOf(all: readonly Vector3[], axis: Vector3, frame: Object3D, centre?: Vector3): Place | undefined {
  if (all.length === 0) return undefined;
  const across = new Vector3().setFromMatrixColumn(frame.matrixWorld, 0);
  if (across.addScaledVector(axis, -across.dot(axis)).lengthSq() < 1e-6) across.setFromMatrixColumn(frame.matrixWorld, 1).addScaledVector(axis, -across.dot(axis));
  across.normalize();
  const up = new Vector3().crossVectors(axis, across);
  const span = (along: Vector3) => {
    const at = all.map((point) => point.dot(along));
    return [at.reduce((a, b) => Math.min(a, b)), at.reduce((a, b) => Math.max(a, b))] as const;
  };
  const [[left, right], [low, high], [, top]] = [span(across), span(up), span(axis)];
  const x = centre?.dot(across) ?? (left + right) / 2;
  const y = centre?.dot(up) ?? (low + high) / 2;
  const middle = new Vector3().addScaledVector(across, x).addScaledVector(up, y).addScaledVector(axis, top);
  const half = [Math.max(right - x, x - left), Math.max(high - y, y - low)] as const;
  const reach = all.reduce((far, point) => Math.max(far, Math.hypot(point.dot(across) - x, point.dot(up) - y)), 0);
  const round = centre !== undefined || reach < 1.2 * Math.max(...half);
  return { middle, axis, across, half, radius: round ? reach : undefined };
}

/** Which way along `axis` `node` lies from `from`: the side a hand comes from. */
const outward = (axis: Vector3, node: Object3D, from: Vector3): Vector3 =>
  drawnBox(node).getCenter(new Vector3()).sub(from).dot(axis) >= 0 ? axis : axis.clone().negate();

/** Everything a hand can touch in `built`, the scene's own order first. A board's reset and
 * boot buttons have no mark, though a press on them still works. */
export function controlsOf(scene: SceneMessage, built: DrawnScene): readonly Control[] {
  built.root.updateMatrixWorld(true);
  const controls: Control[] = [];
  const add = (control: Control & { place: Place | undefined }) => {
    if (control.place !== undefined) controls.push(control);
  };
  /** The switches a push on a knob or a stick closes, which need no mark of their own. */
  const pushed = new Set<Ref>();
  const verb = (does: string, press: Ref | undefined, name: string) => `${press === undefined ? does : `${does} or press`} ${name}`;
  for (const stick of built.sticks) {
    const { node, body, name, press, tilts } = stick;
    if (press !== undefined) pushed.add(press);
    const frame = node.parent ?? body;
    const [a, b] = tilts.map(({ axis }) => axis.clone().transformDirection(frame.matrixWorld)) as [Vector3, Vector3];
    const across = new Vector3().crossVectors(a, b).normalize();
    const foot = node.getWorldPosition(new Vector3());
    const axis = outward(across, node, foot);
    add({ kind: "stick", stick, ref: `@${name}`, does: verb("Tilt", press, name), press, group: undefined, place: placeOf(points(node), axis, frame, foot) as Place });
  }
  for (const dial of built.dials) {
    const { node, body, name, press } = dial;
    if (press !== undefined) pushed.add(press);
    const frame = node.parent ?? body;
    const axis = outward(dial.axis.clone().transformDirection(frame.matrixWorld), node, drawnBox(body).getCenter(new Vector3()));
    // A dial that is tagged by itself, such as a knob display's ring, keeps the ref it shows.
    const own = tagOf(node)?.ref;
    add({ kind: "dial", dial, ref: own ?? `@${name}`, does: verb("Turn", press, name), press, group: undefined, place: placeOf(points(node), axis, frame, node.getWorldPosition(new Vector3())) as Place });
  }
  for (const slider of built.sliders) {
    const { node, body, param, rest, delta } = slider;
    if (param === undefined) continue;
    const frame = node.parent ?? body;
    const name = param.ref.slice(1, param.ref.lastIndexOf("."));
    const into = (at: Vector3) => at.applyMatrix4(frame.matrixWorld);
    const now = into(node.position.clone());
    // The mark goes around all the knob's way, so it stays while the knob moves.
    const ends = [-0.5, 0.5].map((share) => into(rest.clone().addScaledVector(delta, share)).sub(now));
    const way = points(node).flatMap((point) => ends.map((end) => point.clone().add(end)));
    const axis = new Vector3().setFromMatrixColumn(body.matrixWorld, 2).normalize();
    add({ kind: "slider", slider, param, ref: `@${name}`, does: `Slide ${name}`, press: undefined, group: undefined, place: placeOf(way, axis, frame) as Place });
  }
  for (const screen of built.screens) {
    const { glass, touch } = screen;
    if (glass === undefined || touch === undefined) continue;
    const frame = glass.parent ?? glass;
    const ref = nearestRef(glass) ?? touch;
    const axis = new Vector3().setFromMatrixColumn(frame.matrixWorld, 2).normalize();
    add({ kind: "glass", screen, ref, does: `Touch ${ref.slice(1)}`, press: undefined, group: undefined, place: placeOf(points(glass), axis, frame) as Place });
  }
  const slides = new Map(built.slides.map((slide) => [scene.channels.switches[slide.channel], slide]));
  const buttons: Object3D[] = [];
  const count = new Map<string, number>();
  built.root.traverse((object) => {
    const tag = tagOf(object);
    if (tag?.instance?.pressable !== true || pushed.has(tag.ref) || isBoardButton(tag.ref)) return;
    buttons.push(object);
    const owner = ownerOf(tag.ref);
    if (owner !== undefined) count.set(owner, (count.get(owner) ?? 0) + 1);
  });
  for (const object of buttons) {
    const { ref } = tagOf(object) as { ref: Ref };
    const slide = slides.get(ref);
    const node = slide?.node ?? object;
    const frame = slide?.node.parent ?? object;
    const axis = slide === undefined ? new Vector3().setFromMatrixColumn(object.matrixWorld, 2).normalize() : slide.delta.clone().transformDirection(frame.matrixWorld).negate();
    const owner = ownerOf(ref);
    const group = owner !== undefined && (count.get(owner) ?? 0) >= KEYS ? owner : undefined;
    add({ kind: "button", ref, press: ref, does: `Press ${ref.slice(1)}`, group, place: placeOf(points(node), axis, frame) as Place });
  }
  return controls;
}

/** The part that holds `ref`'s, such as `keypad` for `@keypad.k5`. */
function ownerOf(ref: Ref): string | undefined {
  const at = ref.lastIndexOf(".");
  return at < 0 ? undefined : ref.slice(1, at);
}

function nearestRef(object: Object3D): Ref | undefined {
  for (let at: Object3D | null = object; at !== null; at = at.parent) {
    const found = tagOf(at);
    if (found !== undefined) return found.ref;
  }
  return undefined;
}

/** One place around those of `keys`, which lie side by side. */
export function placeAround(keys: readonly Place[]): Place | undefined {
  const [first] = keys;
  if (first === undefined) return undefined;
  const up = new Vector3().crossVectors(first.axis, first.across);
  const corners = keys.flatMap(({ middle, half: [x, y] }) =>
    [-1, 1].map((sign) => middle.clone().addScaledVector(first.across, sign * x).addScaledVector(up, sign * y)),
  );
  const span = (along: Vector3) => {
    const at = corners.map((corner) => corner.dot(along));
    return [Math.min(...at), Math.max(...at)] as const;
  };
  const [[left, right], [low, high], [, top]] = [span(first.across), span(up), span(first.axis)];
  const middle = new Vector3().addScaledVector(first.across, (left + right) / 2).addScaledVector(up, (low + high) / 2).addScaledVector(first.axis, top);
  return { middle, axis: first.axis, across: first.across, half: [(right - left) / 2, (high - low) / 2], radius: undefined };
}

/** The corner radius of a mark `half` wide and tall around a part `inside` wide and tall, half each:
 * round, and no closer to the part's own corner than half the room at its sides. */
export function cornerOf(half: readonly [number, number], inside: readonly [number, number]): number {
  const room = Math.min(half[0] - inside[0], half[1] - inside[1]);
  return Math.min(Math.min(...half) * 0.28, (room * (Math.SQRT2 - 0.5)) / (Math.SQRT2 - 1));
}

/** The control a pointer on `object` touches: the glass, a knob or a stick before the button they
 * stand on. All of a part that is nothing but a knob or a slider moves it, so a trimmer seen from its
 * side turns too. */
export function controlAt(controls: readonly Control[], object: Object3D): Control | undefined {
  const on = (kind: Control["kind"]) =>
    controls.find((each) => {
      if (each.kind !== kind) return false;
      if (each.kind === "glass") return within(object, each.screen.glass as Object3D);
      if (each.kind === "dial") return within(object, each.dial.node);
      if (each.kind === "slider") return within(object, each.slider.node);
      return each.kind === "stick" && within(object, each.stick.node);
    });
  const found = on("glass") ?? on("dial") ?? on("slider") ?? on("stick");
  if (found !== undefined) return found;
  let part: Object3D | null = object;
  while (part !== null && tagOf(part) === undefined) part = part.parent;
  const tag = part === null ? undefined : tagOf(part);
  if (part === null || tag?.instance === undefined) return undefined;
  if (tag.instance.pressable) return controls.find((each) => each.press === tag.ref);
  const own = controls.filter((each) => (each.kind === "dial" && each.dial.body === part) || (each.kind === "slider" && each.slider.body === part));
  return own.length === 1 && !holdsParts(part) ? own[0] : undefined;
}

function holdsParts(part: Object3D): boolean {
  let holds = false;
  part.traverse((object) => {
    if (object !== part && tagOf(object)?.instance !== undefined) holds = true;
  });
  return holds;
}
