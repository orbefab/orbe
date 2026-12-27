// The numbers beside the board. Each amount shows once, however many wires carry it, and the
// strongest come first. They stand clear of the board where they can, each with a line to a place
// on its wire that shows, and there are only as many as leave the board to be seen.

import { type Camera, type Object3D, Raycaster, Vector2, Vector3 } from "three";
import { along, type Course } from "./current-course";
import { amps, type Flows, type Line, sameSize, seriesOf } from "./current-flow";
import type { Bounds } from "./protocol";
import { clip, type Rect } from "./view-fit";

/** The most numbers at once. */
export const MOST_NUMBERS = 5;
/** Numbers may cover this share of what the breadboards take up in the picture. */
const COVER = 0.06;
/** How often the places are thought over again, in ms. */
const THINK_MS = 220;
/** A number stays where it is unless another place is better by this much. */
const STAY = 1.2;
/** How far beside its wire a number stands, in CSS px, and in how many directions. */
const AWAY_PX = [30, 52, 80];
const WAYS = 12;
/** Anything this much nearer to the eye hides a place on a wire, in mm. */
const HIDES_MM = 2.4;
/** How often places are checked for whether they show, in ms, and the share of a drawn frame's time
 * that may take. A ray through every mesh is the dearest thing here. */
const LOOK_MS = 40;
const LOOK_SHARE = 0.15;
/** Room between a number and the picture's edge, in px. */
const EDGE_PX = 8;

export interface NumberNode {
  readonly chip: HTMLElement;
  readonly line: SVGLineElement;
  readonly dot: SVGCircleElement;
}

interface Size {
  readonly width: number;
  readonly height: number;
}

/** Where a number may point. */
interface Place {
  readonly path: number;
  readonly at: Vector3;
  hidden: boolean;
}

interface Shown {
  readonly place: Place;
  readonly away: readonly [number, number];
  amperes: number;
  /** Where it still has to move from, in px, and where it is. */
  lag: readonly [number, number];
  x: number;
  y: number;
}

const overlap = (a: Rect, b: Rect) => {
  const both = clip(a, b);
  return both === null ? 0 : both.width * both.height;
};
const around = ({ x, y, width, height }: Rect, by: number): Rect => ({ x: x - by, y: y - by, width: width + 2 * by, height: height + 2 * by });

const spot = new Vector3();
/** Where `at` is in the picture, in CSS px. */
export function pixel(at: Vector3, camera: Camera, { width, height }: Size): [number, number] {
  spot.copy(at).project(camera);
  return [((spot.x + 1) / 2) * width, ((1 - spot.y) / 2) * height];
}

const caster = new Raycaster();
/** Whether something of `solids` stands more than `within` mm before `at`. */
export function hiddenAt(at: Vector3, camera: Camera, solids: Object3D[], within = HIDES_MM): boolean {
  const seen = at.clone().project(camera);
  caster.setFromCamera(new Vector2(seen.x, seen.y), camera);
  const far = caster.ray.direction.dot(at.clone().sub(caster.ray.origin));
  const hit = caster.intersectObjects(solids, true).find(({ object }) => object.visible);
  return hit !== undefined && hit.distance < far - within;
}

export class Numbers {
  private readonly places: Place[] = [];
  private readonly wires: Vector3[];
  private shown: Shown[] = [];
  /** The camera's place and lens, how many places have been checked since it last moved, and until
   * when, in ms, the numbers may still change. */
  private seen = "";
  private checked = 0;
  private until = 0;
  private changes = -1;
  private thought = -Infinity;
  private looked = -Infinity;
  /** What the last layout was thought out for. */
  private laid = "";

  /** `boxes` are the parts' boxes, and `boards` which of them are breadboards. */
  constructor(private readonly course: Course, private readonly flows: Flows, private readonly boxes: readonly Bounds[], private readonly boards: ReadonlySet<number>) {
    const isWire = (link: number) => flows.links[link]?.kind === "wire";
    this.wires = course.lines.flatMap(({ points }, k) => (isWire(k) ? points.filter((_, n) => n % 2 === 0).map((at) => new Vector3(...at)) : []));
    for (const [path, { steps }] of course.paths.entries()) {
      const wires = steps.filter(({ link }) => isWire(link));
      for (const { link } of wires.length > 0 ? wires : steps) {
        const line = course.lines[link] as Line;
        if (line.length < 4) continue;
        // Clear of a wire's two black ends.
        for (const share of line.length > 45 ? [0.5, 0.34, 0.66] : [0.5]) {
          const at = new Vector3();
          along(line, line.length * share, at, new Vector3());
          this.places.push({ path, at, hidden: false });
        }
      }
    }
  }

  /** Lays out the numbers for one drawn frame. True while they have yet to come to rest. */
  draw(nodes: readonly (NumberNode | null)[], camera: Camera, size: Size, solids: () => Object3D[], canvas: HTMLElement, seconds: number): boolean {
    const now = performance.now();
    const seen = [...camera.matrixWorld.elements, ...camera.projectionMatrix.elements].map((value) => value.toFixed(3)).join(" ");
    if (seen !== this.seen || this.changes !== this.flows.changes) this.until = now + 2 * THINK_MS;
    if (seen !== this.seen) this.checked = 0;
    this.seen = seen;
    this.changes = this.flows.changes;
    // Once round is enough for a camera that stands still.
    const checking = this.checked < this.places.length;
    if (checking && now > this.looked + LOOK_MS) {
      const all = solids();
      do {
        const place = this.places[this.checked] as Place;
        place.hidden = hiddenAt(place.at, camera, all);
        this.checked += 1;
      } while (this.checked < this.places.length && performance.now() < now + Math.min(seconds, 0.2) * 1000 * LOOK_SHARE);
      this.looked = now;
      this.until = now + 2 * THINK_MS;
    }
    if (now > this.thought + THINK_MS) {
      this.thought = now;
      this.think(nodes, camera, size, canvas);
    }
    let moving = false;
    for (const [k, node] of nodes.entries()) {
      if (node === null) continue;
      const each = this.shown[k];
      for (const { style } of [node.chip, node.line, node.dot]) style.visibility = each === undefined ? "hidden" : "visible";
      if (each === undefined) continue;
      const [x, y] = pixel(each.place.at, camera, size);
      const [dx, dy] = each.lag.map((lag) => (Math.abs(lag) < 0.3 ? 0 : lag * Math.exp(-seconds * 11))) as [number, number];
      each.lag = [dx, dy];
      moving ||= dx !== 0 || dy !== 0;
      each.x = x + each.away[0] + dx;
      each.y = y + each.away[1] + dy;
      const says = amps(each.amperes);
      if (node.chip.textContent !== says) node.chip.textContent = says;
      node.chip.style.transform = `translate(${each.x.toFixed(1)}px, ${each.y.toFixed(1)}px) translate(-50%, -50%)`;
      for (const [name, value] of Object.entries({ x1: x, y1: y, x2: each.x, y2: each.y })) node.line.setAttribute(name, value.toFixed(1));
      node.dot.setAttribute("cx", x.toFixed(1));
      node.dot.setAttribute("cy", y.toFixed(1));
    }
    return moving || checking || now < this.until;
  }

  private think(nodes: readonly (NumberNode | null)[], camera: Camera, size: Size, canvas: HTMLElement): void {
    const series = seriesOf(this.flows, this.course.paths);
    // The page's own cards.
    const frame = canvas.getBoundingClientRect();
    const cards = canvas.closest(".orbe-viewer")?.querySelectorAll(".shadow-orbe:not([data-number], [data-testid=hover-label])") ?? [];
    const walls = [...cards].map((card): Rect => {
      const { x, y, width, height } = card.getBoundingClientRect();
      return around({ x: x - frame.x, y: y - frame.y, width, height }, 4);
    });
    // Nothing moved and the same paths carry current, so the places stand and only the amounts change.
    const laid = JSON.stringify([this.seen, size.width, size.height, walls, this.places.map(({ hidden }) => hidden), series.map(({ paths }) => paths)]);
    if (laid === this.laid) {
      for (const each of this.shown) each.amperes = series.find(({ paths }) => paths.includes(each.place.path))?.amperes ?? each.amperes;
      return;
    }
    this.laid = laid;
    const parts = this.boxes.map(({ min, max }): Rect => {
      const corners = [0, 1, 2, 3, 4, 5, 6, 7].map((k) => pixel(new Vector3((k & 1 ? max : min)[0], (k & 2 ? max : min)[1], (k & 4 ? max : min)[2]), camera, size));
      const [xs, ys] = [corners.map(([x]) => x), corners.map(([, y]) => y)];
      const [x, y] = [Math.min(...xs), Math.min(...ys)];
      return { x, y, width: Math.max(...xs) - x, height: Math.max(...ys) - y };
    });
    const room = parts.reduce((sum, { width, height }, k) => sum + (this.boards.has(k) ? width * height * 0.6 : 0), 0) || size.width * size.height * 0.25;
    const chip = nodes[0]?.chip;
    const [width, height] = [Math.max(chip?.offsetWidth ?? 0, 48), Math.max(chip?.offsetHeight ?? 0, 22)];
    const most = Math.max(2, Math.min(MOST_NUMBERS, nodes.length, Math.floor((room * COVER) / (width * height))));
    const inside = around({ x: 0, y: 0, ...size }, -EDGE_PX);
    // Points along every wire, which a number would rather not cover.
    const dots = this.wires.map((at) => pixel(at, camera, size));
    const holds = ({ x, y, width, height }: Rect, [px, py]: readonly [number, number]) => px > x && px < x + width && py > y && py < y + height;
    const taken: Rect[] = [];
    const after: Shown[] = [];
    for (const { paths, amperes } of series) {
      if (after.length >= most) break;
      // A second path with the same amount says nothing new.
      if (after.some((other) => sameSize(other.amperes, amperes))) continue;
      const was = this.shown.find(({ place }) => paths.includes(place.path));
      let best: { cost: number; place: Place; away: [number, number]; box: Rect } | undefined;
      for (const place of this.places) {
        if (place.hidden || !paths.includes(place.path)) continue;
        const [x, y] = pixel(place.at, camera, size);
        if (!holds(inside, [x, y]) || walls.some((wall) => holds(wall, [x, y]))) continue;
        for (const far of AWAY_PX) {
          for (let turn = 0; turn < WAYS; turn += 1) {
            const angle = (turn / WAYS) * Math.PI * 2;
            const away: [number, number] = [Math.cos(angle) * (far + width / 4), Math.sin(angle) * far];
            const box = { x: x + away[0] - width / 2, y: y + away[1] - height / 2, width, height };
            if (box.x < inside.x || box.y < inside.y || box.x + width > size.width - EDGE_PX || box.y + height > size.height - EDGE_PX) continue;
            if ([...taken, ...walls].some((other) => overlap(around(box, 4), other) > 0)) continue;
            let cost = far / 60;
            for (const [k, part] of parts.entries()) cost += (overlap(box, part) / (width * height)) * (this.boards.has(k) ? 0.9 : 2.2);
            for (const dot of dots) if (holds(box, dot)) cost += 0.5;
            // Its line runs under no other number.
            for (const share of [0.25, 0.5, 0.75]) if (taken.some((other) => holds(other, [x + away[0] * share, y + away[1] * share]))) cost += 1;
            if (was?.place === place && was.away[0] === away[0] && was.away[1] === away[1]) cost -= STAY;
            if (best === undefined || cost < best.cost) best = { cost, place, away, box };
          }
        }
      }
      if (best === undefined) continue;
      const { place, away, box } = best;
      taken.push(box);
      // One that moves glides there from where it was.
      const lag: [number, number] = was === undefined ? [0, 0] : [was.x - box.x - width / 2, was.y - box.y - height / 2];
      after.push({ place, away, amperes, lag, x: 0, y: 0 });
    }
    this.shown = after;
  }
}
