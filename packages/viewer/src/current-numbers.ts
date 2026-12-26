// The numbers on the board. Each amount shows once, however many wires carry it, and the strongest
// come first. A pointer on any other wire reads its own. They stand beside the board where they can, each with a line to a
// place on its wire that shows, and there are only as many as leave the board to be seen.

import { type Camera, type Object3D, Raycaster, Vector2, Vector3 } from "three";
import { along, type Course } from "./current-course";
import { amps, type Flows, type Line, sameSize, seriesOf } from "./current-flow";
import type { Bounds, Link, Vec3 } from "./protocol";

/** The most numbers on the board at once. */
export const MOST_NUMBERS = 5;
/** Numbers may cover this share of what the circuit takes up in the picture. */
const COVER = 0.06;
/** How often the places are thought over again, in ms. */
const THINK_MS = 220;
/** A number stays where it is unless another place is better by this much. */
const STAY = 1.2;
/** How far beside its wire a number stands, in CSS px, and in which ways. */
const AWAY_PX = [30, 52, 80];
const WAYS = 12;
/** Anything this much nearer to the eye hides a place on a wire, in mm. */
const HIDES_MM = 2.4;
/** How often one place is checked for whether it shows, in ms. A ray through every mesh is the
 * dearest thing here. */
const LOOK_MS = 40;
/** Room between a number and the picture's edge, in px. */
const EDGE_PX = 8;

export interface NumberNode {
  readonly chip: HTMLElement;
  readonly line: SVGLineElement;
  readonly dot: SVGCircleElement;
}

interface Box {
  readonly x: number;
  readonly y: number;
  readonly w: number;
  readonly h: number;
}

interface Place {
  readonly path: number;
  readonly link: number;
  readonly at: Vector3;
  hidden: boolean;
}

interface Shown {
  readonly place: Place;
  readonly away: readonly [number, number];
  amperes: number;
  /** Where it still has to move from, in px. */
  lag: [number, number];
  x: number;
  y: number;
}

const overlap = (a: Box, b: Box) => Math.max(0, Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x)) * Math.max(0, Math.min(a.y + a.h, b.y + b.h) - Math.max(a.y, b.y));

/** Whether something stands before `at`, which lies under `ndc` in the picture. */
const caster = new Raycaster();
const spot = new Vector2();
export function hiddenAt(at: Vector3, camera: Camera, solids: readonly Object3D[], within = HIDES_MM): boolean {
  const seen = at.clone().project(camera);
  caster.setFromCamera(spot.set(seen.x, seen.y), camera);
  const far = caster.ray.direction.dot(at.clone().sub(caster.ray.origin));
  const hit = caster.intersectObjects(solids as Object3D[], true).find(({ object }) => object.visible);
  return hit !== undefined && hit.distance < far - within;
}

export class Numbers {
  private readonly places: Place[] = [];
  private shown: Shown[] = [];
  private thought = -Infinity;
  private next = 0;
  private looked = -Infinity;
  /** The camera's place and lens, and how many places have been checked since it last moved. */
  private seen = "";
  private checked = 0;
  /** What the last layout was thought out for. */
  private laid = "";
  private walls: Box[] = [];

  constructor(
    private readonly course: Course,
    private readonly links: readonly Link[],
    private readonly boxes: readonly Bounds[],
    private readonly boards: ReadonlySet<number>,
  ) {
    const way = new Vector3();
    for (const [path, { steps }] of course.paths.entries()) {
      const wires = steps.filter(({ link }) => links[link]?.kind === "wire");
      for (const { link } of wires.length > 0 ? wires : steps) {
        const line = course.lines[link] as Line;
        if (line.length < 4) continue;
        // Clear of a wire's two black ends.
        for (const share of line.length > 45 ? [0.5, 0.34, 0.66] : [0.5]) {
          const at = new Vector3();
          along(line, line.length * share, at, way);
          this.places.push({ path, link, at, hidden: false });
        }
      }
    }
  }

  /** Lays out the numbers for one frame. */
  draw(nodes: readonly (NumberNode | null)[], flows: Flows, camera: Camera, size: { readonly width: number; readonly height: number }, solids: readonly Object3D[], canvas: HTMLElement, seconds: number): void {
    const seen = [...camera.matrixWorld.elements, ...camera.projectionMatrix.elements].map((value) => value.toFixed(3)).join(" ");
    if (seen !== this.seen) [this.seen, this.checked] = [seen, 0];
    this.look(camera, solids);
    const at = new Vector3();
    const px = (point: Vector3): [number, number] => {
      at.copy(point).project(camera);
      return [((at.x + 1) / 2) * size.width, ((1 - at.y) / 2) * size.height];
    };
    const now = performance.now();
    if (now > this.thought + THINK_MS) {
      this.thought = now;
      this.think(nodes, flows, px, size, canvas);
    }
    for (const [k, node] of nodes.entries()) {
      if (node === null) continue;
      const each = this.shown[k];
      node.chip.style.visibility = each === undefined ? "hidden" : "visible";
      node.line.style.visibility = node.dot.style.visibility = node.chip.style.visibility;
      if (each === undefined) continue;
      const [x, y] = px(each.place.at);
      each.lag = each.lag.map((lag) => (Math.abs(lag) < 0.3 ? 0 : lag * Math.exp(-seconds * 11))) as [number, number];
      each.x = x + each.away[0] + each.lag[0];
      each.y = y + each.away[1] + each.lag[1];
      const says = amps(each.amperes);
      if (node.chip.textContent !== says) node.chip.textContent = says;
      node.chip.style.transform = `translate(${each.x.toFixed(1)}px, ${each.y.toFixed(1)}px) translate(-50%, -50%)`;
      for (const [name, value] of [["x1", x], ["y1", y], ["x2", each.x], ["y2", each.y]] as const) node.line.setAttribute(name, value.toFixed(1));
      node.dot.setAttribute("cx", x.toFixed(1));
      node.dot.setAttribute("cy", y.toFixed(1));
    }
  }

  /** Finds out whether the next place shows. */
  private look(camera: Camera, solids: readonly Object3D[]): void {
    const now = performance.now();
    // Twice round is enough for a camera that stands still.
    if (now < this.looked + LOOK_MS || this.checked >= this.places.length * 2) return;
    this.looked = now;
    this.checked += 1;
    const place = this.places[this.next % this.places.length] as Place;
    this.next += 1;
    place.hidden = hiddenAt(place.at, camera, solids);
  }

  private think(nodes: readonly (NumberNode | null)[], flows: Flows, px: (point: Vector3) => [number, number], size: { readonly width: number; readonly height: number }, canvas: HTMLElement): void {
    const series = seriesOf(flows, this.course.paths);
    // Nothing moved and the same paths carry current, so the places stand and only the amounts change.
    const laid = [this.seen, size.width, size.height, ...this.places.map(({ hidden }) => (hidden ? 1 : 0)), ...series.map(({ paths }) => paths.join(","))].join("|");
    if (laid === this.laid) {
      for (const each of this.shown) each.amperes = series.find(({ paths }) => paths.includes(each.place.path))?.amperes ?? each.amperes;
      return;
    }
    this.laid = laid;
    const point = new Vector3();
    const flat = ({ min, max }: Bounds): Box => {
      let [x0, y0, x1, y1] = [Infinity, Infinity, -Infinity, -Infinity];
      for (let corner = 0; corner < 8; corner += 1) {
        const [x, y] = px(point.set((corner & 1 ? max : min)[0], (corner & 2 ? max : min)[1], (corner & 4 ? max : min)[2]));
        [x0, y0, x1, y1] = [Math.min(x0, x), Math.min(y0, y), Math.max(x1, x), Math.max(y1, y)];
      }
      return { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
    };
    const parts = this.boxes.map(flat);
    const room = parts.reduce((sum, { w, h }, k) => sum + (this.boards.has(k) ? w * h * 0.6 : 0), 0) || size.width * size.height * 0.25;
    const chip = nodes[0]?.chip;
    const [w, h] = [Math.max(chip?.offsetWidth ?? 0, 48), Math.max(chip?.offsetHeight ?? 0, 22)];
    const most = Math.max(2, Math.min(MOST_NUMBERS, nodes.length, Math.floor((room * COVER) / (w * h))));

    // The page's own cards.
    const frame = canvas.getBoundingClientRect();
    this.walls = [...(canvas.closest(".orbe-viewer")?.querySelectorAll<HTMLElement>(".shadow-orbe:not([data-number])") ?? [])].map((card) => {
      const box = card.getBoundingClientRect();
      return { x: box.x - frame.x - 4, y: box.y - frame.y - 4, w: box.width + 8, h: box.height + 8 };
    });
    // Points along every line, which a number would rather not cover.
    const dots: [number, number][] = [];
    for (const [k, line] of this.course.lines.entries()) {
      if (this.links[k]?.kind !== "wire") continue;
      for (let n = 0; n < line.points.length; n += 2) dots.push(px(point.fromArray(line.points[n] as Vec3 as unknown as number[])));
    }
    const taken: Box[] = [];
    const before = this.shown;
    const after: Shown[] = [];
    for (const { paths, amperes } of series) {
      if (after.length >= most) break;
      // A second path with the same amount says nothing new.
      if (after.some((other) => sameSize(other.amperes, amperes))) continue;
      const was = before.find(({ place }) => paths.includes(place.path));
      let best: { cost: number; place: Place; away: [number, number] } | undefined;
      for (const place of this.places) {
        if (place.hidden || !paths.includes(place.path)) continue;
        const [x, y] = px(place.at);
        if (x < 0 || y < 0 || x > size.width || y > size.height) continue;
        if (this.walls.some((wall) => overlap({ x, y, w: 1, h: 1 }, wall) > 0)) continue;
        for (const far of AWAY_PX) {
          for (let turn = 0; turn < WAYS; turn += 1) {
            const angle = (turn / WAYS) * Math.PI * 2;
            const away: [number, number] = [Math.cos(angle) * (far + w / 4), Math.sin(angle) * far];
            const box = { x: x + away[0] - w / 2, y: y + away[1] - h / 2, w, h };
            if (box.x < EDGE_PX || box.y < EDGE_PX || box.x + w > size.width - EDGE_PX || box.y + h > size.height - EDGE_PX) continue;
            const wide = { x: box.x - 4, y: box.y - 4, w: w + 8, h: h + 8 };
            if (taken.some((other) => overlap(wide, other) > 0) || this.walls.some((wall) => overlap(wide, wall) > 0)) continue;
            let cost = far / 60;
            for (const [k, part] of parts.entries()) cost += (overlap(box, part) / (w * h)) * (this.boards.has(k) ? 0.9 : 2.2);
            for (const [dx, dy] of dots) if (dx > box.x && dx < box.x + w && dy > box.y && dy < box.y + h) cost += 0.5;
            // Its line runs under no other number.
            for (const share of [0.25, 0.5, 0.75]) if (taken.some((other) => overlap({ x: x + away[0] * share, y: y + away[1] * share, w: 1, h: 1 }, other) > 0)) cost += 1;
            if (was?.place === place && was.away[0] === away[0] && was.away[1] === away[1]) cost -= STAY;
            if (best === undefined || cost < best.cost) best = { cost, place, away };
          }
        }
      }
      if (best === undefined) continue;
      const { place, away } = best;
      const [x, y] = px(place.at);
      taken.push({ x: x + away[0] - w / 2, y: y + away[1] - h / 2, w, h });
      const same = was !== undefined && was.place === place && was.away[0] === away[0] && was.away[1] === away[1];
      after.push(same ? { ...was, amperes } : { place, away, amperes, x: 0, y: 0, lag: was === undefined ? [0, 0] : [was.x - x - away[0], was.y - y - away[1]] });
    }
    // Each keeps its node while it can, so none blinks.
    this.shown = after;
  }
}
