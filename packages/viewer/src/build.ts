// Builds the three.js scene from a scene message and the parts' loaded GLBs. Every instance
// is a group in its parent's part frame, and one turn at the root maps the part frame into
// the viewer's world.

import {
  Box3,
  type Color,
  CylinderGeometry,
  DoubleSide,
  Euler,
  Group,
  Matrix4,
  Mesh,
  MeshBasicMaterial,
  MeshStandardMaterial,
  type Object3D,
  Quaternion,
  Vector3,
} from "three";
import type { GLTF } from "three/addons/loaders/GLTFLoader.js";
import { fourBands } from "./bands";
import { glowColour } from "./glow";
import { type Footprint, layOut } from "./layout";
import { darkGlass, planarUv, type ScreenBinding } from "./screen";
import type { Anchor, Instance, InstanceBase, LiveParam, PartData, Placement, Ref, SceneMessage, Vec3, Wire } from "./protocol";
import { instanceAt, type LeadAt, leadRef, leadsOf, partOf, refOf } from "./refs";
import { type Box, routeWire, type WireEnd, type WirePath } from "./wire-geometry";

/** The one mapping from the part frame (mm, +Z up) into the viewer's world (mm, +Y up):
 * part (x, y, z) lands at world (x, z, -y). It is the same turn glTF puts on a GLB's root. */
export const TO_THREE = new Euler(-Math.PI / 2, 0, 0);

/** The `what` of the `not_simulated` entry each transistor card writes for the switch shortcut,
 * which hover shows with the part's ref, since the shortcut changes what a run of that part
 * leaves out. */
export const SHORTCUT_NOTE = "edges driven hard from a pin";

const GLTF_TURN = new Quaternion(-Math.SQRT1_2, 0, 0, Math.SQRT1_2);
const TURN_TOLERANCE = 1e-6;

/** How opaque a printed part checked by its mesh, such as a case, draws, so the parts inside it
 * show through. */
export const SEE_THROUGH_OPACITY = 0.3;

/** A GLB's nodes in the part frame, in mm. Refuses a GLB whose one root carries anything
 * other than glTF's -90 degree turn about X, a mesh included. */
export function fromGltf(gltf: GLTF, url: string): Group {
  const roots = gltf.scene.children;
  const root = roots[0];
  if (roots.length !== 1 || root === undefined) {
    throw new Error(`${url}: the GLB has ${roots.length} root nodes, and the viewer takes one`);
  }
  const q = root.quaternion;
  const turn = [q.x - GLTF_TURN.x, q.y - GLTF_TURN.y, q.z - GLTF_TURN.z, q.w - GLTF_TURN.w];
  const onlyTurn =
    turn.every((d) => Math.abs(d) < TURN_TOLERANCE) &&
    root.position.lengthSq() === 0 &&
    root.scale.equals(new Vector3(1, 1, 1));
  if (!onlyTurn) {
    throw new Error(`${url}: the GLB's root must carry exactly glTF's -90 degree turn about X`);
  }
  if (gltf.parser.associations.get(root)?.meshes !== undefined) {
    throw new Error(`${url}: the GLB's root node has a mesh, and the viewer draws only the root's children`);
  }
  const body = new Group();
  body.scale.setScalar(1000);
  for (const child of root.children) body.add(child.clone());
  return body;
}

/** What the viewer marks on an object, for hover and clicks. */
export interface Tag {
  /** The ref hover shows. */
  readonly ref: Ref;
  /** Set on an instance's group. */
  readonly instance?: { readonly pressable: boolean };
  /** Why the ref is not simulated, for hover. */
  readonly why?: string;
  /** The card's switch shortcut note, as `orbe part` prints it, for hover. */
  readonly note?: string;
  /** Why the instance could not be drawn as its part data says, so it shows its GLB as
   * loaded. */
  readonly error?: string;
}

export function tagOf(object: Object3D): Tag | undefined {
  return object.userData.orbe as Tag | undefined;
}

function tag(object: Object3D, value: Tag): void {
  object.userData.orbe = value;
}

export interface GlowBinding {
  readonly material: MeshStandardMaterial;
  /** The material's colour while the LED is dark. */
  readonly base: Color;
  readonly by: GlowDrive;
}

/** What lights a glow: an LED's current on its `channels.leds` channel, with `full` the
 * current that is intensity 1, or an addressable LED's colour on its `channels.pixels`
 * channel. */
export type GlowDrive =
  | { readonly kind: "current"; readonly full: number; readonly channel: number }
  | { readonly kind: "pixel"; readonly channel: number };

export interface SlideBinding {
  readonly node: Object3D;
  readonly rest: Vector3;
  readonly delta: Vector3;
  readonly channel: number;
}

/** A node that turns with a param, such as a potentiometer's shaft with its `position`. */
export interface TurnBinding {
  readonly node: Object3D;
  readonly rest: Quaternion;
  /** The turn axis in the node's parent frame, a unit vector. */
  readonly axis: Vector3;
  /** The turn in radians from where the model draws the node, at a value of the param. */
  readonly angle: (value: number) => number;
  /** The param's index in a frame's `params`, or the servo's index in `horn_deg`. -1 when neither runs it. */
  readonly channel: number;
  /** The angle comes from a frame's `horn_deg` rather than `params`. */
  readonly horn: boolean;
  /** The instance's own value of the param, or 90° for a horn, which poses the node when no frame says more. */
  readonly value: number;
}

/** A node a person turns by dragging around it, such as a knob display's ring: a continuous turn
 * joint that follows a live param counted in whole steps, such as `@knob.detents`. A drag sends
 * that param's `set`, as its `-` and `+` controls do. */
export interface DialBinding {
  /** The node a press must start on. The joint turns it about `axis` through its origin. */
  readonly node: Object3D;
  /** The turn axis in the node's parent frame, a unit vector. A turn right-handed about it is
   * toward the param's larger values. */
  readonly axis: Vector3;
  /** Radians the joint turns for one step of the param. */
  readonly perStep: number;
  readonly param: LiveParam;
  /** The param's index in a frame's `params`. */
  readonly channel: number;
  /** An unseen mesh under `node` that a press can land on, a band around the dial a little wider
   * than it and reaching a little down the part it turns on, so a press that a person aims at the
   * dial and lands just off its own mesh still turns it. Undefined when the node draws nothing. */
  readonly pick: Mesh | undefined;
}

/** How far a dial's pick target reaches out past the dial's widest point, in mm. */
const PICK_OUT_MM = 2;
/** How far a dial's pick target reaches along its axis past its end on the part's side, in mm. */
const PICK_DOWN_MM = 6;

/** Whether `object` is a dial's pick target, which nothing draws. */
export function isPickTarget(object: Object3D): boolean {
  return object.userData.orbePick === true;
}

/** The box around every mesh under `object` that draws. A dial's pick target does not draw:
 * it is not `visible`, so the renderer, its shadows and every walk that skips what is not
 * visible leave it out. */
function drawnBox(object: Object3D): Box3 {
  const box = new Box3();
  const own = new Box3();
  object.updateMatrixWorld(true);
  object.traverse((mesh) => {
    if (!(mesh instanceof Mesh) || !mesh.visible) return;
    mesh.geometry.boundingBox ?? mesh.geometry.computeBoundingBox();
    if (mesh.geometry.boundingBox !== null) box.union(own.copy(mesh.geometry.boundingBox).applyMatrix4(mesh.matrixWorld));
  });
  return box;
}

/** One box per drawn mesh, plus one per wire, in the viewer's world. A part's own box has empty
 * corners, and those would push a camera framed on it back. */
export function drawnBoxes(built: BuiltScene): readonly Box[] {
  const boxes: Box[] = [];
  const box = new Box3();
  built.root.updateMatrixWorld(true);
  built.root.traverse((object) => {
    if (!(object instanceof Mesh) || !object.visible) return;
    object.geometry.boundingBox ?? object.geometry.computeBoundingBox();
    if (object.geometry.boundingBox === null) return;
    box.copy(object.geometry.boundingBox).applyMatrix4(object.matrixWorld);
    boxes.push({ min: [box.min.x, box.min.y, box.min.z], max: [box.max.x, box.max.y, box.max.z] });
  });
  if (boxes.length === 0) return built.boxes;
  return [...boxes, ...built.boxes.slice(built.boxes.length - built.wires.length)];
}

/** What a ray meets, nearest first: an object and the world point it meets it at. */
interface Hit {
  readonly object: Object3D;
  readonly point: Vector3;
}

/** Of `hits`, a ray's meshes nearest first, the one a press or a hover is on. A dial's pick target
 * gives way to the next mesh the ray meets when that mesh draws, belongs to another part and
 * sits inside the target, so a button or a board within `PICK_OUT_MM` of a dial keeps its own
 * press. Behind the target, the dial's own part, or nothing, the target keeps it. */
export function hitOn<T extends Hit>(hits: readonly T[]): T | undefined {
  const [first] = hits;
  if (first === undefined || !isPickTarget(first.object) || !(first.object instanceof Mesh)) return first;
  const pick = first.object;
  let part: Object3D | null = pick.parent;
  while (part !== null && tagOf(part)?.instance === undefined) part = part.parent;
  const next = hits.find((hit) => hit.object.visible);
  if (next === undefined || part === null || within(next.object, part)) return first;
  const { radiusTop, height } = (pick.geometry as CylinderGeometry).parameters;
  const at = pick.worldToLocal(next.point.clone());
  return Math.hypot(at.x, at.z) <= radiusTop && Math.abs(at.y) <= height / 2 ? next : first;
}

function within(object: Object3D, node: Object3D): boolean {
  for (let at: Object3D | null = object; at !== null; at = at.parent) if (at === node) return true;
  return false;
}

/** A dial's pick target: an open tube about `axis`, a unit vector in the world through `node`'s
 * origin, around every mesh under `node`, `PICK_OUT_MM` wider than them, and reaching
 * `PICK_DOWN_MM` past their end nearer the middle of `owner`. Its free end, where a screen or a
 * cap may sit, is not covered. Added under `node`, so it turns with it. */
function pickTarget(node: Object3D, axis: Vector3, owner: Object3D): Mesh | undefined {
  const origin = node.getWorldPosition(new Vector3());
  const point = new Vector3();
  let low = Number.POSITIVE_INFINITY;
  let high = Number.NEGATIVE_INFINITY;
  let reach = 0;
  node.traverse((object) => {
    if (!(object instanceof Mesh)) return;
    const position = object.geometry.getAttribute("position");
    if (position === undefined) return;
    for (let index = 0; index < position.count; index += 1) {
      point.fromBufferAttribute(position, index).applyMatrix4(object.matrixWorld).sub(origin);
      const along = point.dot(axis);
      low = Math.min(low, along);
      high = Math.max(high, along);
      reach = Math.max(reach, point.addScaledVector(axis, -along).length());
    }
  });
  if (!(high > low)) return undefined;
  const middle = drawnBox(owner).getCenter(new Vector3()).sub(origin).dot(axis);
  if (middle < (low + high) / 2) low -= PICK_DOWN_MM;
  else high += PICK_DOWN_MM;
  const radius = reach + PICK_OUT_MM;
  const mesh = new Mesh(new CylinderGeometry(radius, radius, high - low, 64, 1, true), new MeshBasicMaterial({ side: DoubleSide }));
  mesh.name = "pick";
  mesh.visible = false;
  mesh.userData.orbePick = true;
  mesh.position.copy(origin).addScaledVector(axis, (low + high) / 2);
  mesh.quaternion.setFromUnitVectors(new Vector3(0, 1, 0), axis);
  node.attach(mesh);
  return mesh;
}

export interface DrawnWire {
  readonly path: WirePath;
  readonly colour: string;
}

export interface BuiltScene {
  /** In the viewer's world. */
  readonly root: Group;
  readonly glows: readonly GlowBinding[];
  /** Each screen node the session sends a glass for. */
  readonly screens: readonly ScreenBinding[];
  readonly slides: readonly SlideBinding[];
  readonly turns: readonly TurnBinding[];
  /** Each turn joint a drag turns, a subset of `turns`. */
  readonly dials: readonly DialBinding[];
  readonly wires: readonly DrawnWire[];
  /** One box per top-level instance and per wire, in the viewer's world. */
  readonly boxes: readonly Box[];
  /** One line per instance or wire the viewer could not draw as the scene says, each
   * starting with its ref. The rest of the scene still draws. */
  readonly errors: readonly string[];
  /** The materials the build cloned for its instances. No model shares them. */
  readonly materials: readonly MeshStandardMaterial[];
  /** The materials of every printed part, checked by its mesh, such as a case. They draw
   * see-through until {@link showPrinted} draws them solid. */
  readonly printed: readonly MeshStandardMaterial[];
}

function place(object: Object3D, placement: Placement): void {
  const [x, y, z] = placement.at;
  const [rx = 0, ry = 0, rz = 0] = placement.rotate.map((deg) => (deg * Math.PI) / 180);
  object.position.set(x, y, z);
  // Three's ZYX order is R = Rz·Ry·Rx, the turn about fixed X, then Y, then Z.
  object.rotation.set(rx, ry, rz, "ZYX");
}

/** `placement` as a matrix, as `place` sets it. */
function placed(placement: Placement): Matrix4 {
  const object = new Group();
  place(object, placement);
  object.updateMatrix();
  return object.matrix;
}

/** Draws the printed parts' `materials` see-through, so the parts inside them show, or
 * solid. */
export function showPrinted(materials: readonly MeshStandardMaterial[], seeThrough: boolean): void {
  for (const material of materials) {
    material.transparent = seeThrough;
    material.opacity = seeThrough ? SEE_THROUGH_OPACITY : 1;
    material.depthWrite = !seeThrough;
    // Three builds an opaque material's shader to drop alpha, so a change of `transparent`
    // needs a new one.
    material.needsUpdate = true;
  }
}

/** Gives every mesh under `node` a material of its own, so one instance's colour or glow
 * leaves the others alone. Each clone it makes goes on `cloned`. */
function ownMaterials(node: Object3D, cloned: MeshStandardMaterial[]): MeshStandardMaterial[] {
  const materials: MeshStandardMaterial[] = [];
  node.traverse((object) => {
    if (!(object instanceof Mesh) || !(object.material instanceof MeshStandardMaterial)) return;
    if (object.userData.ownMaterial !== true) {
      object.material = object.material.clone();
      object.userData.ownMaterial = true;
      cloned.push(object.material);
    }
    materials.push(object.material);
  });
  return materials;
}

function namedNode(body: Object3D, name: string, part: string): Object3D {
  const node = body.getObjectByName(name);
  if (node === undefined) {
    throw new Error(`${part}: the GLB has no node "${name}"`);
  }
  return node;
}

/** What drives a glow `by` names. `"brightness"` is the part's one LED. A segment name is
 * that body's current, on `channels.leds` as `@disp.seg_a`, using the same `full`. Any other
 * name is the part's colour reading, and the session sends its colour when the part is on
 * `channels.pixels`. Undefined when the scene sends nothing to draw it by. */
function glowDrive(scene: SceneMessage, ref: Ref, part: PartData, by: string): GlowDrive | undefined {
  const full = part.readings.brightness?.full;
  if (by === "brightness") {
    const channel = scene.channels.leds.indexOf(ref);
    return channel >= 0 && full !== undefined ? { kind: "current", full, channel } : undefined;
  }
  const segment = scene.channels.leds.indexOf(`${ref}.${by}`);
  if (segment >= 0 && full !== undefined) return { kind: "current", full, channel: segment };
  const channel = scene.channels.pixels.indexOf(ref);
  return channel >= 0 ? { kind: "pixel", channel } : undefined;
}

interface Press {
  readonly node: Object3D;
  readonly owner: Group;
  readonly slide: Vec3;
  readonly channel: number;
}

interface Turn {
  readonly node: Object3D;
  readonly owner: Group;
  readonly axis: Vec3;
  readonly angle: (value: number) => number;
  readonly channel: number;
  /** The angle comes from a frame's `horn_deg` rather than `params`. */
  readonly horn: boolean;
  readonly value: number;
  /** The live param a drag around the node sets, with radians a step, when the joint is a dial. */
  readonly dial?: { readonly param: LiveParam; readonly perStep: number };
}

/** A turn on a child's node, as `"sw/plunger"`, found once the child has drawn its body. */
interface ChildTurn {
  /** The child's path, joined by dots. */
  readonly at: string;
  readonly name: string;
  /** The composite part's ref, for an error. */
  readonly ref: string;
  readonly turn: Omit<Turn, "node">;
}

interface Builder {
  readonly scene: SceneMessage;
  /** Each model URL's body, or why it could not be read. */
  readonly models: ReadonlyMap<string, Group | Error>;
  readonly pinReasons: ReadonlyMap<Ref, string>;
  readonly groups: Map<string, Group>;
  readonly glows: GlowBinding[];
  readonly screens: ScreenBinding[];
  readonly presses: Press[];
  readonly turns: Turn[];
  readonly childTurns: ChildTurn[];
  /** Each drawn body, by its instance's path joined by dots. */
  readonly bodies: Map<string, Object3D>;
  /** The group of each instance whose part draws see-through. */
  readonly seeThrough: Set<Group>;
  readonly errors: string[];
  readonly materials: MeshStandardMaterial[];
  readonly printed: MeshStandardMaterial[];
}

/** The instance's value of `name`, its own param or a child's as `"x.position"`. */
function paramValue(instance: InstanceBase, name: string): unknown {
  const dot = name.indexOf(".");
  if (dot < 0) return instance.params[name];
  const child = instance.children.find((c) => c.name === name.slice(0, dot));
  return child === undefined ? undefined : paramValue(child, name.slice(dot + 1));
}

/** Draws the part's own body into `group`. Throws on part data the viewer cannot draw, and
 * then leaves `builder` as it was. */
function drawBody(builder: Builder, group: Group, instance: InstanceBase, path: readonly string[]): void {
  const { scene } = builder;
  const part = partOf(scene, instance);
  const ref = refOf(path);
  if (part.model === null) return;
  const template = builder.models.get(part.model);
  if (template === undefined) throw new Error(`model ${part.model} is not loaded`);
  if (template instanceof Error) throw template;
  const body = template.clone(true);
  const glows: GlowBinding[] = [];
  const presses: Press[] = [];
  const cloned: MeshStandardMaterial[] = [];

  for (const anchor of part.anchors) {
    const hover = leadRef(scene, { path, lead: anchor.lead });
    if (hover === undefined) continue;
    const why = builder.pinReasons.get(hover);
    for (const name of anchor.node === null ? anchor.also : [anchor.node, ...anchor.also]) {
      const node = body.getObjectByName(name);
      if (node !== undefined) tag(node, why === undefined ? { ref: hover } : { ref: hover, why });
    }
  }
  for (const { node, by } of part.view.tint ?? []) {
    const tint = part.tints[by]?.[String(instance.params[by])];
    if (tint === undefined) continue;
    for (const material of ownMaterials(namedNode(body, node, instance.part), cloned)) material.color.set(tint);
  }
  for (const { nodes, by } of part.view.recolour ?? []) {
    const ohms = instance.params[by];
    if (typeof ohms !== "number") throw new Error(`param "${by}" is not a number`);
    const bands = fourBands(ohms);
    if (bands === undefined) {
      console.warn(`${ref}: no 4-band code for ${ohms} ohm, so its bands keep the model's colours`);
      continue;
    }
    nodes.forEach((node, index) => {
      for (const material of ownMaterials(namedNode(body, node, instance.part), cloned)) {
        material.color.set(bands[index] ?? "#000000");
      }
    });
  }
  for (const { node, by } of part.view.glow ?? []) {
    const drive = glowDrive(scene, ref, part, by);
    if (drive === undefined) continue;
    for (const material of ownMaterials(namedNode(body, node, instance.part), cloned)) {
      material.emissive.copy(glowColour(material.color));
      material.emissiveIntensity = 0;
      material.toneMapped = false;
      glows.push({ material, base: material.color.clone(), by: drive });
    }
  }
  const screens: ScreenBinding[] = [];
  for (const { node } of part.view.screen ?? []) {
    const channel = scene.channels.screens?.indexOf(ref) ?? -1;
    if (channel < 0) continue;
    const glass = namedNode(body, node, instance.part);
    planarUv(glass);
    const materials = ownMaterials(glass, cloned);
    darkGlass(materials);
    const touch = scene.channels.touch?.[channel] ?? undefined;
    screens.push({ materials, channel, glass, ...(touch === undefined || touch === null ? {} : { touch }), shown: undefined, texture: undefined });
  }
  const press = part.controls.press;
  const switchChannel = scene.channels.switches.indexOf(ref);
  if (press !== undefined && switchChannel >= 0) {
    const joint = part.joints[press.joint];
    if (joint === undefined) throw new Error(`controls.press names no joint "${press.joint}"`);
    const { slide } = joint;
    if (slide === undefined) throw new Error(`controls.press names joint "${press.joint}", which does not slide`);
    presses.push({
      node: namedNode(body, joint.node, instance.part),
      owner: group,
      slide: [slide[0] * joint.range, slide[1] * joint.range, slide[2] * joint.range],
      channel: switchChannel,
    });
  }
  const turns: Turn[] = [];
  const childTurns: ChildTurn[] = [];
  for (const joint of Object.values(part.joints)) {
    const { turn, by } = joint;
    if (turn === undefined || by === undefined) continue;
    const own = paramValue(instance, by.param);
    const radians = (joint.range * Math.PI) / 180;
    const paramChannel = (scene.params ?? []).findIndex((param) => param.ref === `${ref}.${by.param}`);
    const hornChannel = scene.channels.horns.indexOf(ref);
    const horn = paramChannel < 0 && hornChannel >= 0;
    const live = paramChannel >= 0 ? scene.params?.[paramChannel] : undefined;
    // A continuous joint on a param counted in whole steps turns with a drag, one step at a time.
    const counted = live !== undefined && live.bool !== true && Number.isInteger(live.step ?? 1) && (live.step ?? 1) >= 1;
    const dial = joint.continuous === true && counted ? { param: live, perStep: radians * (live.step ?? 1) } : undefined;
    const posed: Omit<Turn, "node"> = {
      owner: group,
      axis: turn,
      angle: joint.continuous
        ? (value) => value * radians
        : (value) => ((value - by.min) / (by.max - by.min) - 0.5) * radians,
      channel: horn ? hornChannel : paramChannel,
      horn,
      value: joint.continuous ? (horn || typeof own !== "number" ? 0 : own) : horn ? 90 : typeof own === "number" ? own : (by.min + by.max) / 2,
      ...(dial === undefined ? {} : { dial }),
    };
    // A composite part may turn a child's node, which the child draws after this body.
    const slash = joint.node.indexOf("/");
    if (slash >= 0) {
      const at = [...path, joint.node.slice(0, slash)].join(".");
      childTurns.push({ at, name: joint.node.slice(slash + 1), ref, turn: posed });
    } else {
      turns.push({ node: namedNode(body, joint.node, instance.part), ...posed });
    }
  }
  if (part.fit === "mesh") {
    const materials = ownMaterials(body, cloned);
    // A GLB written with no finish loads as bare metal, which draws dark.
    for (const material of materials) material.metalness = 0;
    showPrinted(materials, true);
    builder.printed.push(...materials);
    builder.seeThrough.add(group);
  }
  group.add(body);
  builder.bodies.set(path.join("."), body);
  builder.glows.push(...glows);
  builder.screens.push(...screens);
  builder.presses.push(...presses);
  builder.turns.push(...turns);
  builder.childTurns.push(...childTurns);
  builder.materials.push(...cloned);
}

function build(builder: Builder, instance: InstanceBase, path: readonly string[]): Group {
  const ref = refOf(path);
  const group = new Group();
  group.name = ref;
  builder.groups.set(path.join("."), group);
  const pressable = builder.scene.parts[instance.part]?.controls.press !== undefined;
  const why = instance.not_simulated;
  const shortcut = builder.scene.parts[instance.part]?.not_simulated?.find((entry) => entry.what === SHORTCUT_NOTE);
  const note = shortcut === undefined ? undefined : `${shortcut.what}: ${shortcut.why}`;
  try {
    drawBody(builder, group, instance, path);
    tag(group, { ref, instance: { pressable }, ...(why === undefined ? {} : { why }), ...(note === undefined ? {} : { note }) });
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    builder.errors.push(`${ref}: ${message}`);
    tag(group, { ref, instance: { pressable: false }, error: message });
    const model = builder.scene.parts[instance.part]?.model;
    const plain = model == null ? undefined : builder.models.get(model);
    if (plain instanceof Group) group.add(plain.clone(true));
  }

  for (const child of instance.children) {
    const childPath = [...path, child.name];
    // The type says a child always has one, but the message is read from a session.
    const placement = child.placement as Placement | null | undefined;
    if (placement == null) {
      builder.errors.push(`${refOf(childPath)}: the scene message gives this child no placement`);
      continue;
    }
    const childGroup = build(builder, child, childPath);
    place(childGroup, placement);
    group.add(childGroup);
  }
  return group;
}

function footprint(object: Object3D): Footprint {
  const box = new Box3().setFromObject(object);
  return { minX: box.min.x, minY: box.min.y, maxX: box.max.x, maxY: box.max.y };
}

/** The box around every mesh under `object`, leaving out what is under each object of `skip`
 * but `object` itself. */
function boxOf(object: Object3D, skip: ReadonlySet<Object3D>): Box {
  const box = new Box3();
  const holdsSkipped = (node: Object3D): boolean => {
    let found = false;
    node.traverse((inner) => {
      if (inner !== object && skip.has(inner)) found = true;
    });
    return found;
  };
  const own = new Box3();
  const add = (node: Object3D): void => {
    if (node !== object && skip.has(node)) return;
    if (!holdsSkipped(node)) {
      box.expandByObject(node);
      return;
    }
    if (node instanceof Mesh) {
      node.updateWorldMatrix(false, false);
      node.geometry.boundingBox ?? node.geometry.computeBoundingBox();
      if (node.geometry.boundingBox !== null) box.union(own.copy(node.geometry.boundingBox).applyMatrix4(node.matrixWorld));
    }
    for (const child of node.children) add(child);
  };
  add(object);
  return { min: box.min.toArray(), max: box.max.toArray() };
}

/** `node`'s transform in `owner`'s frame, `owner` one of its ancestors, from each object's own
 * matrix. */
function relative(node: Object3D, owner: Object3D): Matrix4 {
  const matrix = new Matrix4();
  for (let at: Object3D | null = node; at !== null && at !== owner; at = at.parent) matrix.premultiply(at.matrix);
  return matrix;
}

/** The node that carries a part mounted on `mount.joint` of the part at `on`. */
function jointNode(builder: Builder, on: string, joint: string): Object3D {
  const path = on.split(".");
  const target = instanceAt(builder.scene, path);
  const node = target?.part.joints[joint]?.node;
  if (node === undefined) throw new Error(`${refOf(path)} has no joint "${joint}"`);
  const slash = node.indexOf("/");
  const body = builder.bodies.get(slash < 0 ? on : `${on}.${node.slice(0, slash)}`);
  const found = body?.getObjectByName(slash < 0 ? node : node.slice(slash + 1));
  if (found === undefined) throw new Error(`${refOf(path)} drew no node "${node}" for its joint "${joint}"`);
  return found;
}

/** Hangs the group of each part the scene mounts under what carries it: the node of the joint
 * it sits on, else the group of the part it sits on. The node's turn then carries it, and a
 * part on a part that moves moves too. Each object's matrix must be up to date. */
function hang(builder: Builder, instances: readonly Instance[], groups: readonly Group[]): void {
  for (const [index, instance] of instances.entries()) {
    const { mount } = instance;
    const group = groups[index];
    if (mount === undefined || group === undefined) continue;
    try {
      const owner = builder.groups.get(mount.on);
      if (owner === undefined) throw new Error(`the scene has no part ${refOf(mount.on.split("."))} to mount it on`);
      const parent = mount.joint === undefined ? owner : jointNode(builder, mount.on, mount.joint);
      if (within(parent, group)) throw new Error(`it sits on ${refOf(mount.on.split("."))}, which sits on it`);
      // The frame is in the owner's frame, so undo the node's own place under the owner, and
      // with it the 1000x scale of a GLB body.
      const local = relative(parent, owner).invert().multiply(placed(mount.frame));
      local.decompose(group.position, group.quaternion, group.scale);
      group.updateMatrix();
      parent.add(group);
    } catch (error) {
      builder.errors.push(`${refOf([instance.name])}: ${error instanceof Error ? error.message : String(error)}`);
    }
  }
}

function anchorOf(builder: Builder, at: LeadAt): { group: Group; anchor: Anchor } {
  const group = builder.groups.get(at.path.join("."));
  const anchor = instanceAt(builder.scene, at.path)?.part.anchors.find((item) => item.lead === at.lead);
  if (group === undefined || anchor === undefined) {
    throw new Error(`${refOf(at.path)}: no anchor for lead ${at.lead}`);
  }
  return { group, anchor };
}

function wireEnd(group: Group, anchor: Anchor): WireEnd {
  const at = group.localToWorld(new Vector3(...anchor.at));
  const axis = new Vector3(...anchor.axis).transformDirection(group.matrixWorld);
  return { at: at.toArray(), axis: axis.toArray() };
}

function nearestPair(a: readonly WireEnd[], b: readonly WireEnd[]): readonly [WireEnd, WireEnd] | undefined {
  let best: readonly [WireEnd, WireEnd] | undefined;
  let bestDistance = Number.POSITIVE_INFINITY;
  for (const from of a) {
    for (const to of b) {
      const d = Math.hypot(from.at[0] - to.at[0], from.at[1] - to.at[1], from.at[2] - to.at[2]);
      if (d < bestDistance) {
        best = [from, to];
        bestDistance = d;
      }
    }
  }
  return best;
}

const PALETTE = ["#ff8a1e", "#f2d21b", "#2f9e44", "#2f5fd0", "#7b3ff0", "#f4f4f4"] as const;

/** The wire's own colour, or the next colour in the palette when the scene sets none. */
function wireColour(wire: Wire, index: number): string {
  return wire.color ?? PALETTE[index % PALETTE.length] ?? "#f4f4f4";
}

export function buildScene(scene: SceneMessage, models: ReadonlyMap<string, Group | Error>): BuiltScene {
  const builder: Builder = {
    scene,
    models,
    pinReasons: new Map((scene.not_simulated ?? []).map(({ ref, why }) => [ref, why])),
    groups: new Map(),
    glows: [],
    screens: [],
    presses: [],
    turns: [],
    childTurns: [],
    bodies: new Map(),
    seeThrough: new Set(),
    errors: [],
    materials: [],
    printed: [],
  };
  const root = new Group();
  root.rotation.copy(TO_THREE);

  const groups = scene.instances.map((instance) => build(builder, instance, [instance.name]));
  for (const { at, name, ref, turn } of builder.childTurns) {
    const node = builder.bodies.get(at)?.getObjectByName(name);
    if (node === undefined) builder.errors.push(`${ref}: the child ${at} drew no node "${name}" to turn`);
    else builder.turns.push({ node, ...turn });
  }
  const placed: Footprint[] = [];
  const unplaced: Group[] = [];
  for (const [index, instance] of scene.instances.entries()) {
    const group = groups[index] as Group;
    if (instance.placement === null) {
      unplaced.push(group);
    } else {
      place(group, instance.placement);
      group.updateMatrixWorld(true);
      placed.push(footprint(group));
    }
  }
  const placements = layOut(placed, unplaced.map(footprint));
  for (const [index, group] of unplaced.entries()) {
    const placement = placements[index];
    if (placement !== undefined) place(group, placement);
  }
  for (const group of groups) root.add(group);
  root.updateMatrixWorld(true);
  hang(builder, scene.instances, groups);
  root.updateMatrixWorld(true);

  const slides = builder.presses.map(({ node, owner, slide, channel }) => {
    const parent = node.parent ?? owner;
    const from = parent.worldToLocal(owner.localToWorld(new Vector3(0, 0, 0)));
    const to = parent.worldToLocal(owner.localToWorld(new Vector3(...slide)));
    return { node, rest: node.position.clone(), delta: to.sub(from), channel };
  });
  const dialed: (Omit<DialBinding, "pick"> & { owner: Group })[] = [];
  const turns = builder.turns.map(({ node, owner, axis, angle, channel, horn, value, dial }) => {
    const parent = node.parent ?? owner;
    const from = parent.worldToLocal(owner.localToWorld(new Vector3(0, 0, 0)));
    const to = parent.worldToLocal(owner.localToWorld(new Vector3(...axis)));
    const turned = to.sub(from).normalize();
    if (dial !== undefined) {
      dialed.push({ node, owner, axis: turned, perStep: dial.perStep, param: dial.param, channel });
      // Hover names the param the drag turns, and outlines the dial alone.
      if (tagOf(node) === undefined) tag(node, { ref: dial.param.ref });
    }
    return { node, rest: node.quaternion.clone(), axis: turned, angle, channel, horn, value };
  });

  // A part hung under another keeps its own box, and wires route through a see-through part.
  const tops = new Set<Object3D>(groups);
  const boxes = groups.map((group) => boxOf(group, tops));
  const through = new Set<Object3D>([...tops, ...builder.seeThrough]);
  const solid = groups.filter((group) => !builder.seeThrough.has(group)).map((group) => boxOf(group, through));
  const wires: DrawnWire[] = [];
  for (const [index, wire] of scene.wires.filter((item) => item.kind === "jumper").entries()) {
    try {
      const [a, b] = wire.ends.map((end) => {
        const leads = leadsOf(scene, end);
        if (leads.length === 0) throw new Error(`"${end}" reaches no lead`);
        return leads.map((lead) => {
          const { group, anchor } = anchorOf(builder, lead);
          return wireEnd(group, anchor);
        });
      });
      const ends = a && b ? nearestPair(a, b) : undefined;
      if (ends === undefined) throw new Error("no ends");
      wires.push({ path: routeWire(ends, solid), colour: wireColour(wire, index) });
    } catch (error) {
      builder.errors.push(`wire ${wire.ends.join(" - ")}: ${error instanceof Error ? error.message : String(error)}`);
    }
  }

  const wireBoxes = wires.map(({ path }) => {
    const box = new Box3().setFromPoints(path.points.map((point) => new Vector3(...point)));
    return { min: box.min.toArray(), max: box.max.toArray() };
  });
  // After the boxes, so a pick target, which nothing draws, does not widen its part's box.
  const dials: DialBinding[] = dialed.map(({ owner, ...dial }) => {
    const world = dial.axis.clone().transformDirection((dial.node.parent ?? owner).matrixWorld);
    return { ...dial, pick: pickTarget(dial.node, world, owner) };
  });
  if (builder.errors.length > 0) console.error(`the viewer could not draw all of the scene:\n${builder.errors.join("\n")}`);
  return {
    root,
    glows: builder.glows,
    screens: builder.screens,
    slides,
    turns,
    dials,
    wires,
    boxes: [...boxes, ...wireBoxes],
    errors: builder.errors,
    materials: builder.materials,
    printed: builder.printed,
  };
}

/** Frees what `built` made for itself: its cloned materials and its screens' textures. The
 * models' geometry and textures stay, since every build of the scene shares them. */
export function disposeBuilt(built: BuiltScene): void {
  for (const material of built.materials) material.dispose();
  for (const screen of built.screens) screen.texture?.dispose();
  for (const { pick } of built.dials) {
    pick?.geometry.dispose();
    (pick?.material as MeshBasicMaterial | undefined)?.dispose();
  }
}
