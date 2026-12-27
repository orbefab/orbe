// The air of the bench on one wooden board: a thermometer, and a dial each for how damp the air is and
// for its pressure. It has only what a part in the scene senses. Its red column and its needles are
// what a hand moves, and they stand at what the session has.

import { CanvasTexture, CircleGeometry, CylinderGeometry, Group, LatheGeometry, Mesh, MeshStandardMaterial, PlaneGeometry, SphereGeometry, SRGBColorSpace, Vector2, Vector3 } from "three";
import { RoundedBoxGeometry } from "three/addons/geometries/RoundedBoxGeometry.js";
import { wood } from "./props";
import type { WorldName, WorldQuantity } from "./protocol";

export type AirName = Exclude<WorldName, "light">;
export const AIR: readonly AirName[] = ["temperature", "humidity", "pressure"];

/** What each shows when nobody says more: a room and the weather outside it, not all a part takes. A
 * typed value may go past it. `step` is what a drag catches. */
const SHOWS: Readonly<Record<AirName, { readonly from: number; readonly to: number; readonly step: number; readonly sign: string }>> = {
  temperature: { from: -20, to: 60, step: 0.5, sign: "°C" },
  humidity: { from: 0, to: 100, step: 1, sign: "%RH" },
  pressure: { from: 95000, to: 105000, step: 100, sign: "Pa" },
};

export interface Gauge {
  readonly name: AirName;
  readonly channel: number;
  readonly from: number;
  readonly to: number;
  readonly step: number;
  /** What a press on it lands on. */
  readonly pick: Mesh;
  /** Where the end of its column or its needle stands at `share`, on the board. */
  readonly at: (share: number) => Vector3;
  readonly show: (share: number) => void;
}

/** The value where a hand has it, on a step a person would say. */
export const airAt = ({ from, to, step }: Gauge, share: number): number => Number((Math.round((from + share * (to - from)) / step) * step).toPrecision(8)) + 0;
export const airShare = ({ from, to }: Gauge, value: number): number => Math.max(0, Math.min(1, (value - from) / (to - from)));

export interface Station {
  readonly object: Group;
  readonly gauges: readonly Gauge[];
  /** Half its width, how tall it stands and half its depth, in mm. */
  readonly size: readonly [wide: number, tall: number, deep: number];
}

const TALL = 76;
const FOOT = 5;
const PER_MM = 10;
const TUBE_MM = 25;
const DIAL_MM = 39;
const [LOW, HIGH] = [FOOT + 13, TALL - 5];
const RING = 15.5;
/** A dial's needle goes three quarters of the way round. */
const SWEEP = 0.75 * Math.PI;

/** Round values from `from` to `to`, `most` of them at the most. */
export function marksOf(from: number, to: number, most: number): readonly number[] {
  const rough = (to - from) / (most - 1);
  const ten = 10 ** Math.floor(Math.log10(rough));
  const step = ([1, 2, 5, 10].find((each) => each * ten >= rough - 1e-9) as number) * ten;
  const marks: number[] = [];
  for (let at = Math.ceil(from / step - 1e-9) * step; at <= to + 1e-6 * step; at += step) marks.push(Number(at.toPrecision(8)) + 0);
  return marks;
}
const short = (value: number) => (Math.abs(value) >= 10000 ? `${value / 1000}k` : String(value));

const plain = (color: string, rough = 0.5) => new MeshStandardMaterial({ color, roughness: rough });

export function stationOf(world: readonly WorldQuantity[], senses: ReadonlySet<string>, range: (name: AirName) => { readonly from?: number; readonly to?: number } | undefined): Station | null {
  const has = AIR.flatMap((name) => {
    const channel = world.findIndex((each) => each.name === name);
    return channel < 0 || !senses.has(name) ? [] : [{ name, channel, ...SHOWS[name], ...range(name) }];
  });
  if (has.length === 0) return null;
  const dials = has.filter(({ name }) => name !== "temperature");
  const tube = has.length > dials.length;
  const wide = (tube ? TUBE_MM : 0) + (dials.length > 0 ? DIAL_MM : 0) + 2;
  const object = new Group();
  object.name = "stage-air";
  const put = (mesh: Mesh, x: number, y: number, z: number, into = object) => {
    mesh.position.set(x, y, z);
    mesh.castShadow = true;
    mesh.receiveShadow = true;
    mesh.userData.lookSmooth = true;
    into.add(mesh);
    return mesh;
  };
  put(new Mesh(new RoundedBoxGeometry(wide, TALL - FOOT + 2, 4, 4, 1.6), wood().pale), 0, (TALL + FOOT) / 2 - 1, -2);
  put(new Mesh(new RoundedBoxGeometry(wide + 8, FOOT, 17, 4, 1.6), wood().dark), 0, FOOT / 2, -2);
  // Its figures and lines, burnt into the wood.
  const canvas = document.createElement("canvas");
  canvas.width = wide * PER_MM;
  canvas.height = TALL * PER_MM;
  const pen = canvas.getContext("2d") as CanvasRenderingContext2D;
  pen.scale(PER_MM, PER_MM);
  pen.translate(wide / 2, TALL);
  pen.strokeStyle = "#3b2513";
  pen.fillStyle = "#3b2513";
  pen.textBaseline = "middle";
  const write = (text: string, x: number, y: number, size: number, align: CanvasTextAlign) => {
    pen.font = `650 ${size}px system-ui, sans-serif`;
    pen.textAlign = align;
    pen.fillText(text, x, -y);
  };
  const line = (x1: number, y1: number, x2: number, y2: number, width: number) => {
    pen.lineWidth = width;
    pen.beginPath();
    pen.moveTo(x1, -y1);
    pen.lineTo(x2, -y2);
    pen.stroke();
  };
  const gauges: Gauge[] = [];
  const area = (geometry: PlaneGeometry | CircleGeometry, x: number, y: number, name: string) => {
    const mesh = new Mesh(geometry);
    mesh.position.set(x, y, 4);
    // A press finds it, and nothing draws it.
    mesh.visible = false;
    mesh.name = name;
    object.add(mesh);
    return mesh;
  };
  for (const { name, channel, from, to, step, sign } of has) {
    const share = (value: number) => (value - from) / (to - from);
    if (name === "temperature") {
      const x = -wide / 2 + 9;
      const y = (at: number) => LOW + at * (HIGH - LOW);
      for (const mark of marksOf(from, to, 9)) line(x + 3.4, y(share(mark)), x + 5.4, y(share(mark)), 0.35);
      for (const mark of marksOf(from, to, 5)) {
        line(x + 3.4, y(share(mark)), x + 6.8, y(share(mark)), 0.6);
        write(short(mark), x + 7.6, y(share(mark)), 4.4, "left");
      }
      write(sign, x + 5.4, LOW - 6.6, 4.4, "left");
      const red = plain("#e2402b", 0.35);
      put(new Mesh(new CylinderGeometry(2.5, 2.5, HIGH - LOW + 5, 20), new MeshStandardMaterial({ color: "#eef3f6", roughness: 0.12, transparent: true, opacity: 0.35, depthWrite: false })), x, (LOW + HIGH) / 2, 1.4).castShadow = false;
      put(new Mesh(new SphereGeometry(4.2, 24, 16), red), x, LOW - 5, 1.6);
      const column = put(new Mesh(new CylinderGeometry(1.6, 1.6, 1, 16), red), x, LOW, 1.6);
      // A small bead on the glass, to take hold of.
      const bead = put(new Mesh(new LatheGeometry([new Vector2(2.7, -1.7), new Vector2(4.1, -1.2), new Vector2(4.1, 1.2), new Vector2(2.7, 1.7)], 28), wood().dark), x, LOW, 1.4);
      gauges.push({
        name,
        channel,
        from,
        to,
        step,
        pick: area(new PlaneGeometry(TUBE_MM, TALL - FOOT), x + 3.5, (TALL + FOOT) / 2, name),
        at: (at) => new Vector3(x, y(at), 1.5),
        show: (at) => {
          const up = y(at);
          column.scale.y = up - LOW + 4;
          column.position.y = (up + LOW - 4) / 2;
          bead.position.y = up;
        },
      });
      continue;
    }
    const k = dials.findIndex((each) => each.name === name);
    const [x, y] = [wide / 2 - DIAL_MM / 2 - 1, dials.length === 1 ? (TALL + FOOT) / 2 : k === 0 ? TALL - 19 : 23];
    const turn = (at: number) => SWEEP - at * 2 * SWEEP;
    const on = (at: number, far: number): readonly [number, number] => [x + far * Math.sin(-turn(at)), y + far * Math.cos(turn(at))];
    pen.fillStyle = "#f6f1e3";
    pen.beginPath();
    pen.arc(x, -y, RING, 0, 2 * Math.PI);
    pen.fill();
    pen.fillStyle = "#3b2513";
    for (const mark of marksOf(from, to, 11)) line(...on(share(mark), 14.2), ...on(share(mark), 12.9), 0.35);
    for (const mark of marksOf(from, to, 6)) {
      line(...on(share(mark), 14.2), ...on(share(mark), 12.2), 0.6);
      write(short(mark), ...on(share(mark), 9.3), 3.5, "center");
    }
    write(sign, x, y - 10.6, 3.5, "center");
    const outline = [[RING - 0.6, 0], [RING - 0.4, 1.6], [RING + 0.6, 2.2], [RING + 1.8, 1.6], [RING + 2, 0]].map(([a, b]) => new Vector2(a, b));
    put(new Mesh(new LatheGeometry(outline, 56), wood().dark), x, y, 0).rotation.x = Math.PI / 2;
    const needle = new Group();
    needle.position.set(x, y, 1);
    put(new Mesh(new RoundedBoxGeometry(1.1, 15, 0.5, 2, 0.2), plain("#e2402b", 0.4)), 0, 4.6, 0, needle);
    put(new Mesh(new CylinderGeometry(1.9, 1.9, 1.2, 24), wood().dark), 0, 0, 0.2, needle).rotation.x = Math.PI / 2;
    object.add(needle);
    gauges.push({
      name,
      channel,
      from,
      to,
      step,
      pick: area(new CircleGeometry(RING + 2, 32), x, y, name),
      at: (at) => new Vector3(...on(at, 11), 1),
      show: (at) => void (needle.rotation.z = turn(at)),
    });
  }
  const texture = new CanvasTexture(canvas);
  texture.colorSpace = SRGBColorSpace;
  texture.anisotropy = 8;
  const figures = put(new Mesh(new PlaneGeometry(wide, TALL), new MeshStandardMaterial({ map: texture, transparent: true, roughness: 0.8, depthWrite: false })), 0, TALL / 2, 0.12);
  figures.castShadow = false;
  figures.renderOrder = 1;
  return { object, gauges, size: [wide / 2 + 4, TALL, 11] };
}
