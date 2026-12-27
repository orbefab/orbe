// The circuit while a build guide shows: what is not built yet stays away, what a step adds comes
// in piece by piece, and what is there already steps back. It moves the viewer's own parts, and
// puts every one of them back when the guide closes.

import { useFrame, useThree } from "@react-three/fiber";
import { type RefObject, useEffect, useLayoutEffect, useMemo, useRef } from "react";
import { BackSide, Box3, Group, Mesh, MeshStandardMaterial, type Object3D, Raycaster, Vector3 } from "three";
import type { Box } from "../camera-frame";
import { type DrawnScene, drawnBox, tagOf } from "../draw";
import type { SceneMessage } from "../protocol";
import { applyRoom, roomTexture } from "../stage";
import type { StageTheme } from "../stage-theme";
import type { Rect } from "../view-fit";
import { housingMaterial, WIRE_RADIUS_MM, WIRE_ROUGHNESS } from "../wire-mesh";
import { type Aim, type Guide, type GuideStep, type Mark, marksOf, wireAt, wireName } from "./guide";
import { clamp, type Goes, ground, housing, LooseWire, type Move, paleOf, partMove, pin, schedule, smooth, wireMove } from "./motion";
import { layout, paint, type Shown, spots, type Tag } from "./tags";

/** The step that shows and how far it is. The stage moves `t` on, and the page reads it. */
export interface Play {
  step: number;
  t: number;
  playing: boolean;
  /** How long the step is, in seconds. The stage says so once it has worked it out. */
  long: number;
  /** It shows its end at once, as a step a person comes back to does. */
  still: boolean;
}

/** How far a piece that is not there yet stands, in mm, and how long it takes to go or come. */
const AWAY_MM = 260;
const AWAY_S = 0.45;
/** What a piece that is there already keeps of its own colour is one less this. */
const PALE = 0.74;
/** A box for the camera is cut at this height, so a high wire does not push the board away. */
const LOW_MM = 24;

interface Piece {
  readonly name: string;
  readonly box: Box3;
  readonly pales: ReadonlySet<{ value: number }>;
  /** Puts it `away` from its place, in the viewer's world, or out of sight. */
  readonly put: (away: Vector3 | null) => void;
  readonly wire?: LooseWire;
  readonly object: Object3D;
  /** From 0, in its place, to 1, gone. */
  away: number;
}

interface Pieces {
  readonly all: ReadonlyMap<string, Piece>;
  readonly wires: Group;
  readonly undo: () => void;
}

/** The scene's top parts and wires, each one apart from the rest: its own materials, so it alone
 * turns pale, and its own way to move. */
function takeApart(built: DrawnScene, own: (material: MeshStandardMaterial) => void): Pieces {
  const all = new Map<string, Piece>();
  const undo: (() => void)[] = [];
  const made: MeshStandardMaterial[] = [];
  const copy = (material: MeshStandardMaterial, pales: Set<{ value: number }>) => {
    const mine = material.clone();
    mine.userData = {};
    pales.add(paleOf(mine));
    made.push(mine);
    return mine;
  };
  built.root.updateMatrixWorld(true);
  for (const group of built.root.children) {
    const name = tagOf(group)?.ref.slice(1);
    if (name === undefined) continue;
    const pales = new Set<{ value: number }>();
    const copies = new Map<MeshStandardMaterial, MeshStandardMaterial>();
    group.traverse((mesh) => {
      if (!(mesh instanceof Mesh) || !(mesh.material instanceof MeshStandardMaterial)) return;
      const material = mesh.material;
      // A lamp's or a screen's material is this part's alone already, and a frame lights it by name.
      if (mesh.userData.ownMaterial === true) {
        pales.add(paleOf(material));
        return;
      }
      let mine = copies.get(material);
      if (mine === undefined) {
        mine = copy(material, pales);
        copies.set(material, mine);
      }
      mesh.material = mine;
      undo.push(() => {
        mesh.material = material;
      });
    });
    const rest = group.position.clone();
    const put = (away: Vector3 | null) => {
      group.visible = away !== null;
      if (away !== null) group.position.set(rest.x + away.x, rest.y - away.z, rest.z + away.y);
    };
    undo.push(() => put(new Vector3()));
    all.set(name, { name, box: drawnBox(group), pales, put, object: group, away: 0 });
  }
  const wires = new Group();
  built.wires.forEach((wire, index) => {
    const pales = new Set<{ value: number }>();
    const group = new Group();
    const colour = copy(new MeshStandardMaterial({ color: wire.colour, roughness: WIRE_ROUGHNESS, metalness: 0 }), pales);
    const box = copy(housingMaterial, pales);
    const metal = copy(new MeshStandardMaterial({ color: "#c9ccd1", roughness: 0.35, metalness: 0.9 }), pales);
    for (const material of [colour, box, metal]) own(material);
    const tube = new Mesh(undefined, colour);
    const plugs = wire.ends.map(({ axis }) => {
      const plug = new Group();
      plug.add(new Mesh(housing, box));
      // An end that points up from a board goes in with a pin. One on a part's own pins is a socket.
      if (Math.abs(axis[1]) > 0.5) plug.add(new Mesh(pin, metal));
      return plug;
    });
    group.add(tube, ...plugs);
    group.traverse((mesh) => {
      mesh.castShadow = mesh.receiveShadow = true;
    });
    wires.add(group);
    const loose = new LooseWire(wire, group, tube, plugs);
    const put = (away: Vector3 | null) => {
      group.visible = away !== null;
      group.position.copy(away ?? new Vector3());
    };
    undo.push(() => loose.dispose());
    all.set(wireName(index), { name: wireName(index), box: new Box3().setFromObject(group), pales, put, wire: loose, object: group, away: 0 });
  });
  return {
    all,
    wires,
    undo: () => {
      for (const each of undo) each();
      for (const { pales } of all.values()) for (const pale of pales) pale.value = 0;
      for (const material of made) material.dispose();
    },
  };
}

/** What `step` adds, as the names of its pieces. */
function addedBy(scene: SceneMessage, step: GuideStep): string[] {
  return [...step.parts, ...step.wires.map((wire) => wireName(wireAt(scene, wire)))];
}

const boxOf = ({ min, max }: Box3): Box => ({ min: [min.x, min.y, min.z], max: [max.x, max.y, max.z] });
const eyeFrom = (turn: number, up: number) => {
  const [a, e] = [(turn * Math.PI) / 180, (up * Math.PI) / 180];
  return new Vector3(Math.cos(e) * Math.sin(a), Math.sin(e), Math.cos(e) * Math.cos(a));
};
const ray = new Raycaster();

/** How much of the wires a step adds another of them hides, seen from `eye`, from 0 to 1. */
function covered(wires: readonly (readonly Vector3[])[], eye: Vector3): number {
  const right = new Vector3(eye.z, 0, -eye.x).normalize();
  const top = eye.clone().cross(right);
  const seen = wires.map((points) => points.map((point) => [point.dot(right), point.dot(top)] as const));
  const hidden = seen.flatMap((points, k) => points.map(([x, y]) => seen.some((others, n) => n !== k && others.some(([a, b]) => Math.hypot(a - x, b - y) < 2.2 * WIRE_RADIUS_MM))));
  return hidden.length === 0 ? 0 : hidden.filter(Boolean).length / hidden.length;
}

/** Where the camera stands for each step: close to what it adds, from the one of a few calm
 * places that hides the fewest holes and the least wire. The first one shows it all. */
function aimsOf(scene: SceneMessage, guide: Guide, pieces: Pieces, narrow: boolean): Aim[] {
  const added = guide.steps.map((step) => addedBy(scene, step));
  const every = new Set(added.flat());
  const boards = [...pieces.all.values()].filter(({ name }) => !every.has(name));
  const board = new Box3();
  for (const { box } of boards) board.union(box);
  if (board.isEmpty()) for (const { box } of pieces.all.values()) board.union(box);
  // A cable that runs off the table does not count beyond this.
  const reach = board.clone().expandByVector(new Vector3(26, 60, 200));
  for (const part of guide.steps.flatMap(({ parts }) => parts)) {
    const piece = pieces.all.get(part);
    if (piece !== undefined && guide.plugs[part] === undefined) reach.union(piece.box.clone().expandByScalar(6));
  }
  const low = (box: Box3) => {
    box.max.y = Math.min(box.max.y, LOW_MM);
    return box;
  };
  const had = board.clone();
  const there = [...boards];
  const aims: Aim[] = [];
  let side = 14;
  for (const [index, step] of guide.steps.entries()) {
    const own = (added[index] ?? []).flatMap((name) => pieces.all.get(name) ?? []);
    const near = new Box3();
    for (const { box } of own) {
      const seen = box.clone().intersect(reach);
      near.union(seen);
      had.union(seen);
    }
    if (own.length === 0) near.copy(had);
    near.expandByVector(new Vector3(14, 0, 14));
    near.min.max(had.min);
    near.max.min(had.max);
    const wide = own.some(({ name }) => guide.plugs[name] !== undefined) || step.wires.length === 0;
    const close = step.close ?? (wide ? (narrow ? 0.12 : 0) : narrow ? 0.62 : 0.4);
    const box = low(new Box3(had.min.clone().lerp(near.min, close), had.max.clone().lerp(near.max, close)));
    const marks = marksOf(scene, step);
    const wires = step.wires.map((wire) => (scene.built.wires[wireAt(scene, wire)]?.points ?? []).map((point) => new Vector3(...point)));
    let best: { turn: number; up: number; cost: number } | null = null;
    // A tall picture looks further down, which fills it.
    for (const up of step.up === undefined ? (narrow ? [60, 67, 74] : [50, 58, 66, 74]) : [step.up]) {
      const turns = step.turn === undefined ? [14, -14, 28, -28, 0].sort((a, b) => Math.abs(a - side) - Math.abs(b - side)) : [step.turn];
      for (const turn of turns) {
        const eye = eyeFrom(turn, up);
        const cost = marks.filter(({ at }) => {
          ray.set(at.clone().add(new Vector3(0, 0.6, 0)), eye);
          return there.some(({ object, box }) => !boards.some((each) => each.object === object) && ray.ray.intersectsBox(box) && ray.intersectObject(object, true).length > 0);
        }).length + 0.6 * covered(wires, eye) + (up - 50) * 0.01 + Math.abs(turn - side) * 0.01;
        if (best === null || cost < best.cost) best = { turn, up, cost };
      }
    }
    side = best?.turn ?? side;
    aims.push({ box: boxOf(box), turn: side, up: best?.up ?? 50 });
    there.push(...own);
  }
  const all = new Box3();
  for (const { name, box } of pieces.all.values()) if (guide.plugs[name] === undefined) all.union(box.clone().intersect(reach));
  aims.unshift({ box: boxOf(low(all.clone())), turn: -8, up: 44 });
  return aims;
}

/** How a part goes in, from what the scene says of it. */
function goesOf(scene: SceneMessage, guide: Guide, part: string, box: Box3): Goes {
  const socket = guide.plugs[part];
  if (socket !== undefined) {
    const into = scene.built.instances.find(({ path }) => path === socket.split(".")[0]);
    const m = into?.matrix ?? [];
    // Along the longer side between the two, which is the cable's own direction.
    const [dx, dz] = [(m[12] ?? 0) - (box.min.x + box.max.x) / 2, -(m[13] ?? 0) - (box.min.z + box.max.z) / 2];
    return { how: "socket", way: Math.abs(dx) >= Math.abs(dz) ? new Vector3(Math.sign(dx), 0, 0) : new Vector3(0, 0, Math.sign(dz)) };
  }
  const holes = marksOf(scene, { title: "", parts: [part], wires: [] });
  const [first] = holes;
  return first === undefined ? { how: "table", deep: 12 } : { how: "holes", deep: Math.max(0, first.at.y - box.min.y) };
}

export function GuideStage({
  scene,
  built,
  guide,
  play,
  open,
  narrow,
  room,
  colours,
  svg,
  onAim,
  onTick,
  calm,
}: {
  scene: SceneMessage;
  built: DrawnScene;
  guide: Guide;
  play: RefObject<Play>;
  /** The guide shows. Once it closes, every piece comes back and the stage lets go of them. */
  open: boolean;
  narrow: boolean;
  room: Rect | null;
  colours: StageTheme;
  svg: RefObject<SVGSVGElement | null>;
  /** Where the camera should stand, or null once the guide lets go of it. */
  onAim: (aim: Aim | null) => void;
  /** Called on each picture of a step that plays, and once when it ends. */
  onTick: () => void;
  /** The person asked for less motion, so each step shows its end. */
  calm: boolean;
}) {
  const gl = useThree((state) => state.gl);
  const stage = useThree((state) => state.scene);
  useLayoutEffect(() => {
    ground.value.set(colours.background);
  }, [colours.background]);
  const taken = useRef<Pieces | null>(null);
  const holder = useMemo(() => new Group(), []);
  const aims = useRef<Aim[]>([]);
  const given = useRef({ step: -1, open: false });
  const own = useRef<{ step: number; moves: readonly Move[]; landed: number; marks: readonly Mark[]; names: ReadonlySet<string> }>({ step: -1, moves: [], landed: 0, marks: [], names: new Set() });
  const last = useRef<{ html: string; tags: readonly Tag[] }>({ html: "", tags: [] });

  const pieces = () => {
    if (taken.current !== null) return taken.current;
    const texture = roomTexture(gl);
    const next = takeApart(built, (material) => {
      material.shadowSide = BackSide;
      applyRoom(material, texture);
    });
    holder.add(next.wires);
    const fixed = stage.getObjectByName("stage-wires");
    if (fixed !== undefined) fixed.visible = false;
    taken.current = next;
    return next;
  };
  const letGo = () => {
    if (taken.current === null) return;
    holder.remove(taken.current.wires);
    taken.current.undo();
    taken.current = null;
    const fixed = stage.getObjectByName("stage-wires");
    if (fixed !== undefined) fixed.visible = true;
    for (const { object, nodes } of filled.current) for (const node of nodes) node.visible = object.visible;
    own.current = { step: -1, moves: [], landed: 0, marks: [], names: new Set() };
  };
  // A new scene, or the viewer going, puts the parts of this one back.
  useLayoutEffect(() => letGo, [built]);
  useEffect(() => {
    aims.current = [];
  }, [narrow, guide, built]);

  /** The nodes a later step fills, which stay hidden until it. */
  const filled = useRef<{ step: number; object: Object3D; nodes: readonly Object3D[] }[]>([]);
  useLayoutEffect(() => {
    filled.current = guide.steps.flatMap(({ fills = [] }, k) =>
      fills.flatMap(({ part, nodes }) => {
        const object = built.root.children.find((group) => tagOf(group)?.ref === `@${part}`);
        const meshes: Object3D[] = [];
        object?.traverse((mesh) => {
          if (mesh instanceof Mesh && nodes.includes((mesh.material as MeshStandardMaterial).name)) meshes.push(mesh);
        });
        return object === undefined ? [] : [{ step: k + 1, object, nodes: meshes }];
      }),
    );
  }, [built, guide]);

  useFrame((state, delta) => {
    if (!open && taken.current === null) return;
    const dt = Math.min(delta, 0.1);
    const now = play.current;
    const { all } = pieces();
    const step = open && now.step <= guide.steps.length ? now.step : 0;
    const current = guide.steps[step - 1];

    if (given.current.step !== step || given.current.open !== open || (open && aims.current.length === 0)) {
      if (open && aims.current.length === 0) aims.current = aimsOf(scene, guide, pieces(), narrow);
      given.current = { step, open };
      onAim(open ? (aims.current[step] ?? aims.current[0] ?? null) : null);
    }
    if (own.current.step !== step) {
      const makers = current === undefined ? [] : addedBy(scene, current).flatMap((name) => {
        const piece = all.get(name);
        if (piece === undefined) return [];
        const { wire } = piece;
        if (wire !== undefined) return [(at: number) => wireMove(name, wire, at)];
        return [(at: number) => partMove(name, goesOf(scene, guide, name, piece.box), at, piece.put)];
      });
      const { moves, landed } = schedule(makers);
      own.current = { step, moves, landed, marks: current === undefined ? [] : marksOf(scene, current), names: new Set(moves.map(({ piece }) => piece)) };
      now.long = current === undefined ? 0 : moves.length === 0 ? (current.fills === undefined ? 0 : 1.6) : landed + 0.7;
      if (calm || now.still) {
        now.t = now.long;
        now.playing = false;
      }
      onTick();
    }
    if (now.playing && open) {
      now.t = Math.min(now.long, now.t + dt);
      if (now.t >= now.long) now.playing = false;
      onTick();
    }

    // Which pieces are there before this step, and where each one is on its way out or back.
    const before = new Set(step === 0 ? all.keys() : guide.steps.slice(0, step - 1).flatMap((each) => addedBy(scene, each)));
    const later = new Set(guide.steps.flatMap((each) => addedBy(scene, each)));
    let moving = false;
    for (const piece of all.values()) {
      const move = own.current.moves.find((each) => each.piece === piece.name);
      const there = !later.has(piece.name) || before.has(piece.name);
      if (move !== undefined && now.t > move.start) {
        if (piece.wire !== undefined) piece.put(new Vector3());
        piece.away = 0;
        move.place(now.t);
      } else {
        const to = there ? 0 : 1;
        piece.away = calm ? to : piece.away + clamp(to - piece.away, -dt / AWAY_S, dt / AWAY_S);
        if (piece.away !== to) moving = true;
        piece.wire?.pose(piece.wire.home, 1);
        piece.put(piece.away >= 1 ? null : new Vector3(0, AWAY_MM * (to === 1 ? piece.away ** 2.4 : smooth(piece.away)), 0));
      }
      const pale = step === 0 || own.current.moves.length === 0 || own.current.names.has(piece.name) ? 0 : PALE;
      for (const uniform of piece.pales) {
        uniform.value = calm ? pale : uniform.value + (pale - uniform.value) * (1 - Math.exp(-dt * 7));
        if (Math.abs(uniform.value - pale) > 0.004) moving = true;
      }
    }
    for (const { step: at, nodes } of filled.current) for (const node of nodes) node.visible = step === 0 || step > at || (step === at && now.t > 0.7);
    if (!open && !moving) letGo();

    // The names, on the camera of this very picture.
    const layer = svg.current;
    if (layer === null) return;
    const { camera, size } = state;
    let html = "";
    let tags: Tag[] = [];
    if (open && current !== undefined && room !== null) {
      camera.updateMatrixWorld();
      const shown = own.current.marks.flatMap((mark): Shown[] => {
        const move = own.current.moves.find(({ piece }) => piece === mark.piece);
        if (move === undefined) return [];
        const lands = move.lands[mark.end ?? 0];
        const begins = mark.end === undefined || lands < Math.max(...move.lands) ? move.start : Math.min(...move.lands) - 0.1;
        if (now.t < begins) return [];
        const wire = all.get(mark.piece)?.wire;
        return [
          {
            mark,
            full: now.t >= lands,
            show: clamp((now.t - begins) / 0.4),
            pulse: calm ? 0 : (now.t - lands) / 0.6,
            ...(wire === undefined || mark.end === undefined || now.t >= lands ? {} : { tip: wire.ends[mark.end].at }),
          },
        ];
      });
      // How many px a millimetre is at the middle of the picture.
      const [a, b] = [new Vector3(), new Vector3(1, 0, 0).applyQuaternion(camera.quaternion)].map((at) => at.add(own.current.marks[0]?.at ?? new Vector3()).project(camera)) as [Vector3, Vector3];
      const mm = (Math.hypot(b.x - a.x, ((b.y - a.y) * size.height) / size.width) * size.width) / 2;
      const found = spots(shown, camera, size.width, size.height);
      tags = layout(found, room, mm);
      // A name glides to its new place rather than jumping there.
      for (const tag of tags) {
        const was = last.current.tags.find(({ mark }) => mark.id === tag.mark.id);
        if (was === undefined) continue;
        const share = 1 - Math.exp(-dt * 13);
        const [ox, oy] = [was.cx - was.x, was.cy - was.y];
        tag.cx = tag.x + ox + (tag.cx - tag.x - ox) * share;
        tag.cy = tag.y + oy + (tag.cy - tag.y - oy) * share;
      }
      html = paint(found, tags, mm);
    }
    if (html !== last.current.html) layer.innerHTML = html;
    last.current = { html, tags };
  });
  return <primitive object={holder} />;
}
