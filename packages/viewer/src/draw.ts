// Draws a scene message's built scene with three.js, a group per instance holding a clone of
// its part's model, placed and coloured as the session built it. The build itself runs once, in
// Rust, so this file only turns it into objects and keeps what a press, a drag and a frame move.
// One turn at the root maps the part frame into the viewer's world.

import {
  Box3,
  type BufferGeometry,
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
import type { Box } from "./camera-frame";
import { type DiffuseBinding, diffuse, disposeDiffuse } from "./diffuse";
import { glowColour } from "./glow";
import type { BuiltInstance, GlowDrive, LiveParam, Ref, SceneMessage, Vec3, WireEnd } from "./protocol";
import { darkGlass, planarUv, type ScreenBinding } from "./screen";
import { stepOf } from "./world";

/** The one mapping from the part frame (mm, +Z up) into the viewer's world (mm, +Y up):
 * part (x, y, z) lands at world (x, z, -y). It is the same turn glTF puts on a GLB's root. */
export const TO_THREE = new Euler(-Math.PI / 2, 0, 0);

const GLTF_TURN = [-Math.SQRT1_2, 0, 0, Math.SQRT1_2];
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
  // A quaternion and its negative are the same turn, and exporters write either.
  const near = (sign: number) =>
    q.toArray().every((part, i) => Math.abs(part - sign * (GLTF_TURN[i] ?? 0)) < TURN_TOLERANCE);
  const onlyTurn =
    (near(1) || near(-1)) &&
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

export interface SlideBinding {
  readonly node: Object3D;
  readonly rest: Vector3;
  readonly delta: Vector3;
  /** The switch's index in a frame's `switches`. */
  readonly channel: number;
}

/** A node that slides with a param, such as a slide switch's knob with its `position`. */
export interface SliderBinding {
  readonly node: Object3D;
  /** The group of the instance that draws the node. */
  readonly body: Object3D;
  /** Where the model draws it, halfway. */
  readonly rest: Vector3;
  /** From its place at `min` to its place at `max`. */
  readonly delta: Vector3;
  readonly min: number;
  readonly max: number;
  /** The param's index in a frame's `params`, or -1 when none runs it. */
  readonly channel: number;
  /** The param a click sets, or undefined when none is live. */
  readonly param: LiveParam | undefined;
  /** The instance's own value of the param, which poses the node when no frame says more. */
  readonly value: number;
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

/** What a hand can move on a part, and the switch a push on it closes. */
interface Handle {
  /** The node a press must start on. Its joints turn it about axes through its origin. */
  readonly node: Object3D;
  /** The group of the instance that draws the node. */
  readonly body: Object3D;
  /** The name a person gives it, the path of the part its params belong to, such as `pot1`. */
  readonly name: string;
  /** The switch a push on it closes, such as `@joy.sw`. */
  readonly press: Ref | undefined;
}

/** A node a person turns by dragging it: a turn joint that follows a live param, either counted in
 * whole steps with no ends, such as a knob display's ring by `@knob.detents`, or between two ends,
 * such as a potentiometer's shaft by `@pot1.position`. A drag sends that param's `set`, as its `-`
 * and `+` controls do. */
export interface DialBinding extends Handle {
  /** The turn axis in the node's parent frame, a unit vector. A turn right-handed about it is
   * toward the param's larger values. */
  readonly axis: Vector3;
  /** Radians the joint turns for one step of the param, as `stepOf` gives it. */
  readonly perStep: number;
  /** Radians the joint turns from one end to the other, or undefined for a dial with no ends. */
  readonly sweep: number | undefined;
  readonly param: LiveParam;
  /** The param's index in a frame's `params`. */
  readonly channel: number;
  /** An unseen mesh under `node` that a press can land on, a band around the dial a little wider
   * than it and reaching a little down the part it turns on, so a press that a person aims at the
   * dial and lands just off its own mesh still turns it. Undefined when the node draws nothing. */
  readonly pick: Mesh | undefined;
}

/** One way a stick tilts, by a live param with two ends. */
export interface TiltBinding {
  /** The turn axis in the node's parent frame, a unit vector. A turn right-handed about it is
   * toward the param's larger values. */
  readonly axis: Vector3;
  /** Radians from one end to the other. */
  readonly sweep: number;
  readonly param: LiveParam;
  readonly channel: number;
  /** The param's value where the stick stands straight, and how far each end is from it. */
  readonly middle: number;
  readonly half: number;
}

/** A node two joints tilt about axes that cross, such as a joystick's cap. */
export interface StickBinding extends Handle {
  readonly tilts: readonly [TiltBinding, TiltBinding];
  /** It goes back to the middle when a hand lets go. */
  readonly spring: boolean;
}

/** How far a dial's pick target reaches out past the dial's widest point, in mm. */
const PICK_OUT_MM = 2;
/** How far a dial's pick target reaches along its axis past its end on the part's side, in mm. */
const PICK_DOWN_MM = 6;

/** Whether `object` is a dial's pick target, which nothing draws. */
export function isPickTarget(object: Object3D): boolean {
  return object.userData.orbePick === true;
}

/** The box around every mesh under `object` that draws, in the viewer's world. A dial's pick target does not draw:
 * it is not `visible`, so the renderer, its shadows and every walk that skips what is not
 * visible leave it out. */
export function drawnBox(object: Object3D): Box3 {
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
export function drawnBoxes(drawn: DrawnScene): readonly Box[] {
  const boxes: Box[] = [];
  const box = new Box3();
  drawn.root.updateMatrixWorld(true);
  drawn.root.traverse((object) => {
    if (!(object instanceof Mesh) || !object.visible) return;
    object.geometry.boundingBox ?? object.geometry.computeBoundingBox();
    if (object.geometry.boundingBox === null) return;
    box.copy(object.geometry.boundingBox).applyMatrix4(object.matrixWorld);
    boxes.push({ min: [box.min.x, box.min.y, box.min.z], max: [box.max.x, box.max.y, box.max.z] });
  });
  if (boxes.length === 0) return drawn.boxes;
  return [...boxes, ...drawn.boxes.slice(drawn.boxes.length - drawn.wires.length)];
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

/** Whether `object` is `node` or under it. */
export function within(object: Object3D, node: Object3D): boolean {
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

/** A jumper as the session routed it. */
export interface DrawnWire {
  /** The tube's points, from the housing at one end to the housing at the other. */
  readonly points: readonly Vec3[];
  readonly ends: readonly [WireEnd, WireEnd];
  readonly colour: string;
}

export interface DrawnSolder {
  readonly points: readonly Vec3[];
  readonly radius: number;
  readonly height: number;
  readonly colour: string;
  readonly metal: boolean;
}

/** Cuts the legs of `body`, a part's own model, at `trim` in its group's frame, by moving every
 * point below there up to it. The geometry is the instance's own from then on. */
function trimLegs(body: Object3D, trim: number): void {
  body.updateMatrixWorld(true);
  const point = new Vector3();
  const back = new Matrix4();
  body.traverse((mesh) => {
    if (!(mesh instanceof Mesh)) return;
    mesh.geometry.boundingBox ?? mesh.geometry.computeBoundingBox();
    if (new Box3().copy(mesh.geometry.boundingBox as Box3).applyMatrix4(mesh.matrixWorld).min.z >= trim) return;
    mesh.geometry = mesh.geometry.clone();
    back.copy(mesh.matrixWorld).invert();
    const at = mesh.geometry.getAttribute("position");
    for (let index = 0; index < at.count; index += 1) {
      point.fromBufferAttribute(at, index).applyMatrix4(mesh.matrixWorld);
      if (point.z >= trim) continue;
      point.setZ(trim).applyMatrix4(back);
      at.setXYZ(index, point.x, point.y, point.z);
    }
    mesh.geometry.computeBoundingBox();
    mesh.geometry.computeBoundingSphere();
  });
}

/** Turns the whole scene over about its left to right line, as a hand turns a board to solder it:
 * the columns keep their order, and what was at the back comes to the front. */
function turnOver(boxes: readonly Box[]) {
  const all = new Box3();
  for (const { min, max } of boxes) all.union(new Box3(new Vector3(...min), new Vector3(...max)));
  const [y, z] = all.isEmpty() ? [0, 0] : [all.min.y + all.max.y, all.min.z + all.max.z];
  const point = (p: Vec3): Vec3 => [p[0], y - p[1], z - p[2]];
  return {
    matrix: new Matrix4().makeRotationX(Math.PI).setPosition(0, y, z),
    point,
    end: ({ at, axis }: WireEnd): WireEnd => ({ at: point(at), axis: [axis[0], -axis[1], -axis[2]] }),
    box: ({ min, max }: Box): Box => ({ min: [min[0], y - max[1], z - max[2]], max: [max[0], y - min[1], z - min[2]] }),
  };
}

export interface DrawnScene {
  /** In the viewer's world. */
  readonly root: Group;
  readonly glows: readonly GlowBinding[];
  /** Each milky body that shows the light of the LEDs behind it. */
  readonly diffused: readonly DiffuseBinding[];
  /** Each screen node the session sends a glass for. */
  readonly screens: readonly ScreenBinding[];
  readonly slides: readonly SlideBinding[];
  readonly sliders: readonly SliderBinding[];
  readonly turns: readonly TurnBinding[];
  /** Each turn joint a drag turns, a subset of `turns`. */
  readonly dials: readonly DialBinding[];
  /** Each node a drag tilts, by two of `turns`. */
  readonly sticks: readonly StickBinding[];
  readonly wires: readonly DrawnWire[];
  /** What is soldered or cut on a hole board's copper side. */
  readonly solder: readonly DrawnSolder[];
  /** One box per top-level instance that draws, and per wire, in the viewer's world. */
  readonly boxes: readonly Box[];
  /** One line per instance or wire the viewer could not draw as the scene says, each
   * starting with its ref. The rest of the scene still draws. */
  readonly errors: readonly string[];
  /** The materials the drawing cloned for its instances. No model shares them. */
  readonly materials: readonly MeshStandardMaterial[];
  /** The materials of every printed part, checked by its mesh, such as a case. They draw
   * see-through until {@link showPrinted} draws them solid. */
  readonly printed: readonly MeshStandardMaterial[];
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

/** The node of `body` the build names, or an error naming it. */
function namedNode(body: Object3D, name: string, part: string): Object3D {
  const node = body.getObjectByName(name);
  if (node === undefined) throw new Error(`${part}: the GLB has no node "${name}"`);
  return node;
}

/** What one instance's drawing adds to the scene, kept apart until all of it draws. */
interface Drawing {
  readonly glows: GlowBinding[];
  readonly screens: ScreenBinding[];
  readonly materials: MeshStandardMaterial[];
  printed: MeshStandardMaterial[];
}

/** Applies what the build set on `instance`'s body, which is hover tags, colours, glows, screens
 * and a printed part's look. Throws when the body lacks a node the build names, and then leaves
 * `drawing` as it was. */
function applyBody(instance: BuiltInstance, body: Object3D, drawing: Drawing): void {
  const named = (name: string) => namedNode(body, name, instance.part);
  for (const lead of instance.leads ?? []) {
    for (const name of lead.nodes) {
      const node = body.getObjectByName(name);
      if (node !== undefined) tag(node, lead.why === undefined ? { ref: lead.ref } : { ref: lead.ref, why: lead.why });
    }
  }
  const cloned: MeshStandardMaterial[] = [];
  const glows: GlowBinding[] = [];
  const screens: ScreenBinding[] = [];
  for (const { node, colour } of instance.colours ?? []) {
    for (const material of ownMaterials(named(node), cloned)) material.color.set(colour);
  }
  for (const { node, by } of instance.glows ?? []) {
    for (const material of ownMaterials(named(node), cloned)) {
      material.emissive.copy(glowColour(material.color));
      material.emissiveIntensity = 0;
      material.toneMapped = false;
      glows.push({ material, base: material.color.clone(), by });
    }
  }
  for (const { node, channel, touch } of instance.screens ?? []) {
    const glass = named(node);
    planarUv(glass);
    const materials = ownMaterials(glass, cloned);
    darkGlass(materials);
    screens.push({ materials, channel, glass, ...(touch === undefined ? {} : { touch }), shown: undefined, texture: undefined });
  }
  const printed: MeshStandardMaterial[] = [];
  if (instance.printed === true) {
    const materials = ownMaterials(body, cloned);
    // A GLB written with no finish loads as bare metal, which draws dark.
    for (const material of materials) material.metalness = 0;
    showPrinted(materials, true);
    printed.push(...materials);
  }
  drawing.glows.push(...glows);
  drawing.screens.push(...screens);
  drawing.materials.push(...cloned);
  drawing.printed.push(...printed);
}

/** A turn a hand can make, while the scene draws. */
interface Turned {
  readonly node: Object3D;
  readonly axis: Vector3;
  readonly per: number;
  readonly perStep: number;
  readonly sweep: number | undefined;
  readonly param: LiveParam;
  readonly channel: number;
  readonly owner: Group;
  readonly body: Group;
  readonly name: string;
  readonly spring: boolean;
}

/** The part a param belongs to, such as `pot1` for `@pot1.position`. */
const partOf = (ref: Ref): string => ref.slice(1, ref.lastIndexOf("."));

/** The switch a push on the shaft `node` closes: a part beside `owner` in the same module that
 * presses and that the shaft, along `axis`, stands on, as an encoder's push switch. */
function pushedUnder(node: Object3D, axis: Vector3, owner: Object3D): Ref | undefined {
  const origin = node.getWorldPosition(new Vector3());
  if (owner.parent === null || tagOf(owner.parent)?.instance === undefined) return undefined;
  for (const beside of owner.parent.children) {
    const tagged = tagOf(beside);
    if (beside === owner || tagged?.instance?.pressable !== true) continue;
    const box = drawnBox(beside);
    const from = box.getCenter(new Vector3());
    const nearest = origin.clone().addScaledVector(axis, from.sub(origin).dot(axis));
    if (box.containsPoint(nearest)) return tagged.ref;
  }
  return undefined;
}

/** Where a milky body's light falls on the table, in mm from the scene's lowest point: just over
 * the stage's floor and its shadow. */
const TABLE_MM = -0.15;

/** The milky bodies the build found LEDs behind, once every group hangs where it belongs. */
function diffusers({ built }: SceneMessage, bodies: readonly (Object3D | undefined)[], groups: readonly Group[], drawing: Drawing): DiffuseBinding[] {
  const table = Math.min(...built.boxes.map((box) => box.min[1])) + TABLE_MM;
  const meshesOf = (instance: number, node: string) => {
    const meshes: Mesh<BufferGeometry, MeshStandardMaterial>[] = [];
    bodies[instance]?.getObjectByName(node)?.traverse((object) => {
      if (object instanceof Mesh && object.material instanceof MeshStandardMaterial) meshes.push(object);
    });
    return meshes;
  };
  return (built.diffuse ?? []).flatMap((body) => {
    const meshes = meshesOf(body.instance, body.node);
    const lamps = body.lamps.map((lamp) => meshesOf(lamp.instance, lamp.node)[0]?.material);
    // A copy of a model the page could not draw as the build did shows as it loaded.
    if (meshes.length === 0 || !lamps.every((lamp) => lamp !== undefined)) return [];
    for (const mesh of meshes) ownMaterials(mesh, drawing.materials);
    // A printed shade is solid, so its light shows, while the printed parts around it are not.
    const milky = meshes.map((mesh) => mesh.material);
    showPrinted(milky, false);
    drawing.printed = drawing.printed.filter((material) => !milky.includes(material));
    return [diffuse(body, meshes, groups[body.instance] as Group, lamps, table)];
  });
}

/** Draws the built scene of `scene` from the parts' loaded models, each model URL's body or
 * why it could not be read. */
export function drawScene(scene: SceneMessage, models: ReadonlyMap<string, Group | Error>, under = false): DrawnScene {
  const { built } = scene;
  const errors: string[] = [...(built.errors ?? [])];
  for (const warning of built.warnings ?? []) console.warn(warning);
  const drawing: Drawing = { glows: [], screens: [], materials: [], printed: [] };
  const root = new Group();
  root.rotation.copy(TO_THREE);

  const groups: Group[] = [];
  // Each instance's body, where the build's nodes are found, or undefined when it draws as its
  // GLB loaded or not at all.
  const bodies: (Object3D | undefined)[] = [];
  for (const instance of built.instances) {
    const ref: Ref = `@${instance.path}`;
    const group = new Group();
    group.name = ref;
    new Matrix4().fromArray(instance.matrix).decompose(group.position, group.quaternion, group.scale);
    groups.push(group);
    const model = scene.parts[instance.part]?.model ?? null;
    const template = model === null ? undefined : models.get(model);
    let error = instance.error;
    // The session read the model, and the page loads it apart, so a model the page could not
    // load is an error here too.
    if (error === undefined && model !== null && !(template instanceof Group)) {
      error = template instanceof Error ? template.message : `model ${model} is not loaded`;
      errors.push(`${ref}: ${error}`);
    }
    let body = template instanceof Group ? template.clone(true) : undefined;
    if (error === undefined && body !== undefined) {
      try {
        applyBody(instance, body, drawing);
      } catch (thrown) {
        error = thrown instanceof Error ? thrown.message : String(thrown);
        errors.push(`${ref}: ${error}`);
        body = (template as Group).clone(true);
      }
    }
    if (body !== undefined && instance.trim !== undefined) trimLegs(body, instance.trim);
    if (body !== undefined) group.add(body);
    bodies.push(error === undefined ? body : undefined);
    tag(
      group,
      error === undefined
        ? { ref, instance: { pressable: instance.pressable }, ...(instance.why === undefined ? {} : { why: instance.why }) }
        : { ref, instance: { pressable: false }, error }
    );
  }
  // Each group goes under what holds it, the root, its parent instance's group, or a node of
  // that instance's body that it is mounted on.
  for (const [index, instance] of built.instances.entries()) {
    const group = groups[index] as Group;
    const on = instance.on;
    if (on === undefined) {
      root.add(group);
      continue;
    }
    const owner = groups[on.instance];
    const node = on.node === undefined ? owner : bodies[on.instance]?.getObjectByName(on.node);
    if (node === undefined) {
      errors.push(`@${instance.path}: the viewer found no node "${on.node}" to hang it on`);
      root.add(group);
    } else node.add(group);
  }
  const over = under ? turnOver(built.boxes) : undefined;
  if (over !== undefined) root.applyMatrix4(over.matrix);
  root.updateMatrixWorld(true);
  const diffused = diffusers(scene, bodies, groups, drawing);

  const nodeOf = (index: number, name: string): Object3D | undefined => bodies[index]?.getObjectByName(name);
  const slides: SlideBinding[] = [];
  for (const slide of built.slides) {
    const node = nodeOf(slide.instance, slide.node);
    if (node === undefined) continue;
    slides.push({ node, rest: node.position.clone(), delta: new Vector3(...slide.delta), channel: slide.channel });
  }
  const sliders: SliderBinding[] = [];
  for (const { instance, node: name, delta, ...slider } of built.sliders) {
    const node = nodeOf(instance, name);
    if (node === undefined) continue;
    sliders.push({ ...slider, node, body: groups[instance] as Group, rest: node.position.clone(), delta: new Vector3(...delta), param: scene.params?.[slider.channel] });
  }
  const turns: TurnBinding[] = [];
  const dials: DialBinding[] = [];
  const dialed: Omit<Turned, "spring" | "per">[] = [];
  /** Each turn a hand can make, between two ends. */
  const bounded: Turned[] = [];
  for (const turn of built.turns) {
    const node = nodeOf(turn.instance, turn.node);
    if (node === undefined) continue;
    const axis = new Vector3(...turn.axis);
    const { per, zero } = turn;
    turns.push({
      node,
      rest: node.quaternion.clone(),
      axis,
      angle: (value) => value * per + zero,
      channel: turn.channel,
      horn: turn.horn,
      value: turn.value,
    });
    const channel = turn.sets ?? (turn.horn ? -1 : turn.channel);
    const param = scene.params?.[channel];
    if (param === undefined || param.bool === true) continue;
    const common = { node, axis, param, channel, owner: groups[turn.owner] as Group, body: groups[turn.instance] as Group, name: partOf(param.ref) };
    if (turn.dial !== undefined) {
      dialed.push({ ...common, perStep: turn.dial, sweep: undefined });
      // Hover names the param the drag turns, and outlines the dial alone.
      if (!turn.horn && tagOf(node) === undefined) tag(node, { ref: param.ref });
      continue;
    }
    const [low, high] = [param.min ?? param.above, param.max ?? param.below];
    if (low === undefined || high === undefined || per <= 0) continue;
    bounded.push({ ...common, per, perStep: per * stepOf(param), sweep: per * (high - low), spring: turn.spring === true });
  }
  const sticks: StickBinding[] = [];
  const pressable = (group: Object3D | undefined) => (group === undefined ? undefined : tagOf(group)?.instance?.pressable === true ? tagOf(group)?.ref : undefined);
  /** The params a hand already sets, so a pot inside a joystick is not a second control. */
  const taken = new Set<number>();
  for (const [index, first] of bounded.entries()) {
    const second = bounded.slice(index + 1).find((turn) => turn.node === first.node && turn.channel !== first.channel);
    if (second === undefined || taken.has(first.channel) || taken.has(second.channel)) continue;
    taken.add(first.channel).add(second.channel);
    const tilt = ({ axis, sweep, param, channel, per }: Turned): TiltBinding => {
      const half = (sweep as number) / per / 2;
      return { axis, sweep: sweep as number, param, channel, middle: ((param.min ?? param.above) as number) + half, half };
    };
    const names = first.name.split(".");
    const others = second.name.split(".");
    const apart = names.findIndex((name, k) => name !== others[k]);
    sticks.push({
      node: first.node,
      body: first.body,
      name: (apart < 0 ? names : names.slice(0, apart)).join(".") || first.name,
      press: pressable(first.body),
      tilts: [tilt(first), tilt(second)],
      spring: first.spring && second.spring,
    });
  }
  for (const turn of bounded) {
    if (taken.has(turn.channel)) continue;
    taken.add(turn.channel);
    dialed.push(turn);
  }
  // After the session's boxes, so a pick target, which nothing draws, widens no part's box.
  for (const { node, body, axis, perStep, sweep, param, channel, name, owner } of dialed) {
    const world = axis.clone().transformDirection((node.parent ?? owner).matrixWorld);
    dials.push({ node, body, axis, perStep, sweep, param, channel, name, press: pressable(body) ?? pushedUnder(node, world, owner), pick: pickTarget(node, world, owner) });
  }
  if (errors.length > 0) console.error(`the viewer could not draw all of the scene:\n${errors.join("\n")}`);
  return {
    root,
    glows: drawing.glows,
    diffused,
    screens: drawing.screens,
    slides,
    sliders,
    turns,
    dials,
    sticks,
    wires: built.wires.map(({ points, ends: [from, to], colour }) => ({
      points: over === undefined ? points : points.map(over.point),
      ends: over === undefined ? [from as WireEnd, to as WireEnd] : [over.end(from as WireEnd), over.end(to as WireEnd)],
      colour,
    })),
    solder: (built.solder ?? []).map((mark) => (over === undefined ? mark : { ...mark, points: mark.points.map(over.point) })),
    boxes: over === undefined ? built.boxes : built.boxes.map(over.box),
    errors,
    materials: drawing.materials,
    printed: drawing.printed,
  };
}

/** Frees what `drawn` made for itself: its cloned materials and its screens' textures. The
 * models' geometry and textures stay, since every drawing of the scene shares them. */
export function disposeDrawn(drawn: DrawnScene): void {
  for (const material of drawn.materials) material.dispose();
  for (const body of drawn.diffused) disposeDiffuse(body);
  for (const screen of drawn.screens) screen.texture?.dispose();
  for (const { pick } of drawn.dials) {
    pick?.geometry.dispose();
    (pick?.material as MeshBasicMaterial | undefined)?.dispose();
  }
}
