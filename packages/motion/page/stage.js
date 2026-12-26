// Trial. A scene on the canvas: what stands still, and each piece where the last frame has it.

import { Canvas, IDENTITY, placed, quaternion, readGlb, times } from "./draw.js";

const VIEWS = {
  arm: { at: [25, 10, 100], turn: 26, up: 14, far: 540 },
  lid: { at: [60, 10, 55], turn: 28, up: 22, far: 500 },
  cart: { at: [60, 0, 40], turn: 16, up: 9, far: 640, follow: "chassis" },
};
const rgb = (hex) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
const back = (m) => {
  const t = [m[0], m[4], m[8], 0, m[1], m[5], m[9], 0, m[2], m[6], m[10], 0];
  for (const r of [0, 4, 8]) t[r + 3] = -(t[r] * m[3] + t[r + 1] * m[7] + t[r + 2] * m[11]);
  return t;
};

export class Stage {
  /** `glb` gives the bytes of a model by the URL the scene has for it. */
  constructor(name, scene, glb, width, height) {
    this.canvas = new Canvas(width, height);
    this.view = { ...VIEWS[name] };
    this.moving = scene.channels.pieces.map((ref) => ref.slice(1));
    this.horns = scene.channels.horns.map((ref) => ref.slice(1));
    const models = new Map();
    const model = (part) => {
      const url = scene.parts[part]?.model;
      if (!url) return [];
      if (!models.has(url)) models.set(url, readGlb(glb(url)));
      return models.get(url);
    };
    this.tops = scene.instances.filter((top) => top.placement).map((top) => {
      const meshes = [];
      const walk = (inst, inside) => {
        for (const mesh of model(inst.part)) meshes.push({ ...mesh, inside });
        for (const child of inst.children) if (child.placement) walk(child, times(inside, placed(child.placement)));
      };
      walk(top, IDENTITY);
      return { name: top.name, rest: placed(top.placement), meshes };
    });
    // The routes come in the viewer's world, +Y up.
    this.wires = scene.built.wires.map(({ colour, points }) => ({ color: rgb(colour), points: points.map(([x, y, z]) => [x, -z, y]) }));
    this.ground = name === "cart" ? cartGround() : [{ color: [198, 203, 211], points: tile(-190, -150, 290, 180, () => -0.4) }];
  }

  draw(frame) {
    const { canvas, view } = this;
    const pose = new Map(this.moving.map((name, i) => {
      const [x, y, z, ...turn] = frame.pieces[i];
      return [name, quaternion(...turn, [x, y, z])];
    }));
    const carrier = view.follow && pose.get(view.follow);
    const at = carrier ? [view.at[0] + carrier[3], view.at[1], view.at[2] + carrier[11] - 33] : view.at;
    canvas.look(at, view.turn, view.up, view.far);
    const still = JSON.stringify([view.turn, view.up, view.far]);
    if (!carrier && this.kept === still) canvas.back();
    else {
      canvas.clear();
      for (const { points, color } of this.ground) canvas.mesh(points, color, IDENTITY);
      for (const top of this.tops) if (!pose.has(top.name)) this.part(top, top.rest, frame);
      if (!carrier) this.route(IDENTITY);
      if (!carrier) { canvas.keep(); this.kept = still; }
    }
    // A servo that stands still has a horn that turns, so its horn is drawn each time.
    for (const top of this.tops) {
      if (pose.has(top.name)) this.part(top, pose.get(top.name), frame);
      else if (this.horns.includes(top.name)) this.part(top, top.rest, frame, true);
    }
    if (carrier) this.route(times(carrier, back(this.tops.find((top) => top.name === view.follow).rest)));
    return canvas.rgba;
  }

  part({ name, meshes }, world, frame, horn = false) {
    const k = this.horns.indexOf(name);
    for (const { node, points, color, inside } of meshes) {
      const turns = k >= 0 && node === "horn";
      if (turns !== horn && k >= 0) continue;
      const half = turns ? (frame.horn_deg[k] - 90) * Math.PI / 360 : 0;
      this.canvas.mesh(points, color, times(times(world, inside), quaternion(0, 0, Math.sin(half), Math.cos(half))));
    }
  }

  route(world) {
    const move = ([x, y, z]) => [0, 4, 8].map((r) => world[r] * x + world[r + 1] * y + world[r + 2] * z + world[r + 3]);
    for (const { color, points } of this.wires) {
      const path = points.map(move);
      for (let i = 1; i < path.length; i++) this.canvas.line(path[i - 1], path[i], color);
    }
  }
}

function tile(x0, y0, x1, y1, height) {
  const [a, b, c, d] = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]].map(([x, y]) => [x, y, height(x)]);
  return new Float64Array([...a, ...b, ...c, ...a, ...c, ...d]);
}

/** The scene's floor and its 10 degree ramp from x = 600, in tiles of 100 mm. */
function cartGround() {
  const height = (x) => Math.max(0, x - 600) * Math.tan(Math.PI / 18), tiles = [];
  for (let x = -500; x < 4200; x += 100)
    for (let y = -300; y < 300; y += 100) {
      const dark = ((x + y) / 100) & 1, warm = x >= 600;
      tiles.push({ points: tile(x, y, x + 100, y + 100, height), color: warm ? (dark ? [214, 190, 160] : [226, 205, 178]) : dark ? [190, 196, 206] : [205, 210, 218] });
    }
  return tiles;
}
