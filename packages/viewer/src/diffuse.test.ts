import { BoxGeometry, Color, DoubleSide, Group, Mesh, MeshStandardMaterial, PlaneGeometry, Vector3 } from "three";
import { expect, test } from "vitest";
import { type DiffuseBinding, diffuse, mix, poseDiffuse, spreadShares } from "./diffuse";

/** `count` points evenly around a ring of radius `r`. */
const ring = (count: number, r: number) =>
  Array.from({ length: count }, (_, k) => new Vector3(r * Math.cos((2 * Math.PI * k) / count), 0, r * Math.sin((2 * Math.PI * k) / count)));

/** The mix at each point, one colour per lamp. */
function mixed(points: Vector3[], lamps: Vector3[], spread: number, colours: number[]): number[] {
  const into = new Float32Array(points.length * 3);
  mix(spreadShares(points, lamps, spread), Float32Array.from(colours), into);
  return [...into];
}

test("a ring of LEDs at one colour gives a band of that colour, with a faint swell at each LED", () => {
  const lamps = ring(12, 31.5);
  const red = mixed(ring(360, 32.9), lamps, 6.6, lamps.flatMap(() => [1, 0.5, 0]));
  const reds = red.filter((_, k) => k % 3 === 0);
  expect(Math.max(...reds)).toBeCloseTo(1, 3);
  expect(Math.min(...reds)).toBeGreaterThan(0.8);
  expect(red[1] as number).toBeCloseTo((red[0] as number) / 2, 5);
  expect(red[2]).toBe(0);
});

test("one LED lights its own stretch of the band and leaves the far side dark", () => {
  const lamps = ring(12, 31.5);
  const light = mixed(ring(12, 32.9), lamps, 6.6, lamps.flatMap((_, k) => (k === 0 ? [1, 1, 1] : [0, 0, 0])));
  const at = (led: number) => light[led * 3] as number;
  expect(at(0)).toBeGreaterThan(0.85);
  expect(at(1)).toBeLessThan(0.1);
  expect(at(1)).toBeGreaterThan(0);
  for (const far of [3, 4, 5, 6, 7, 8, 9]) expect(at(far)).toBe(0);
});

function panel(): { binding: DiffuseBinding; lamps: MeshStandardMaterial[]; mesh: Mesh } {
  const part = new Group();
  const mesh = new Mesh(new PlaneGeometry(40, 10).rotateX(Math.PI / 2), new MeshStandardMaterial({ opacity: 0.3, side: DoubleSide, transparent: true }));
  mesh.position.y = 20;
  const top = new Mesh(new BoxGeometry(40, 2, 10));
  top.position.y = 24;
  part.add(mesh, top);
  part.updateMatrixWorld(true);
  const lamps = [-15, -5, 5, 15].map(() => new MeshStandardMaterial({ emissive: new Color(0, 0, 0), emissiveIntensity: 0 }));
  const binding = diffuse(mesh, part, lamps.map((material, k) => ({ material, at: new Vector3(-15 + 10 * k, 21, 0) })), 4, 0);
  return { binding, lamps, mesh };
}

test("a flat panel of two triangles gets the vertices to hold a mix, and hides what is behind it", () => {
  const { mesh } = panel();
  expect(mesh.geometry.getAttribute("position").count).toBeGreaterThan(60);
  expect((mesh.material as MeshStandardMaterial).transparent).toBe(false);
});

test("a panel shows its LEDs' light, and nothing once they are off, and mixes only on a change", () => {
  const { binding, lamps, mesh } = panel();
  const onTable = () => Math.max(...(binding.table?.geometry.getAttribute("color").array as Float32Array));
  const glow = mesh.geometry.getAttribute("glow");
  const brightest = () => Math.max(...(glow.array as Float32Array));
  poseDiffuse(binding);
  expect(binding.lit).toBe(false);
  expect(brightest()).toBe(0);
  const [first] = lamps as [MeshStandardMaterial];
  first.emissive.set(0, 0, 1);
  first.emissiveIntensity = 1;
  poseDiffuse(binding);
  expect(binding.lit).toBe(true);
  expect(binding.table?.visible).toBe(true);
  expect(brightest()).toBeGreaterThan(0.8);
  expect(onTable()).toBeGreaterThan(0.005);
  const version = (glow as unknown as { version: number }).version;
  poseDiffuse(binding);
  expect((glow as unknown as { version: number }).version).toBe(version);
  first.emissiveIntensity = 0;
  poseDiffuse(binding);
  expect(brightest()).toBe(0);
  expect(binding.table?.visible).toBe(false);
});
