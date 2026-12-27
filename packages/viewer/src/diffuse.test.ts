import { type BufferGeometry, Color, Group, Mesh, MeshStandardMaterial, PlaneGeometry } from "three";
import { expect, test } from "vitest";
import { diffuse, poseDiffuse } from "./diffuse";
import type { DrawnScene } from "./draw";
import { changes, poseFrame } from "./pose";
import type { FrameMessage } from "./protocol";

/** A flat milky panel of two triangles, 40 by 10 mm and 20 mm over the table, with four LEDs 10 mm
 * apart and 2 mm under it. */
function panel() {
  const mesh = new Mesh<BufferGeometry, MeshStandardMaterial>(new PlaneGeometry(40, 10).rotateX(Math.PI / 2), new MeshStandardMaterial());
  mesh.position.y = 20;
  const group = new Group();
  group.add(mesh);
  group.updateMatrixWorld(true);
  const leds = [-15, -5, 5, 15].map((x) => ({ x, material: new MeshStandardMaterial({ emissive: new Color(0, 0, 0), emissiveIntensity: 0 }) }));
  const lamps = leds.map(({ x }, instance) => ({ instance, node: "lens", at: [x, 20, 0], way: [0, 1, 0], reach: 4.5 }) as const);
  const binding = diffuse({ instance: 9, node: "panel", share: 0.9, lamps }, [mesh], group, leds.map(({ material }) => material), 0);
  const position = mesh.geometry.getAttribute("position");
  const glow = mesh.geometry.getAttribute("glow");
  /** The mix at the vertex nearest `x` along the middle of the panel. */
  const at = (x: number) => {
    const far = (k: number) => Math.hypot(position.getX(k) - x, position.getZ(k));
    let near = 0;
    for (let k = 1; k < position.count; k += 1) if (far(k) < far(near)) near = k;
    return [glow.getX(near), glow.getY(near), glow.getZ(near)] as const;
  };
  const table = binding.sheet.geometry.getAttribute("color").array as Float32Array;
  const light = (led: number, colour: [number, number, number], intensity: number) => {
    leds[led]?.material.emissive.setRGB(...colour);
    (leds[led] as (typeof leds)[number]).material.emissiveIntensity = intensity;
    poseDiffuse(binding);
  };
  return { at, binding, leds, glow: glow as unknown as { version: number; array: Float32Array }, light, table };
}

test("two LEDs' colours mix between them, and the far end stays dark", () => {
  const { at, light } = panel();
  light(0, [1, 0, 0], 1);
  light(1, [0, 0, 1], 1);
  const [red, green, blue] = at(-10);
  expect(red).toBeGreaterThan(0.3);
  expect(blue).toBeGreaterThan(0.3);
  expect(green).toBe(0);
  expect(at(-15)[0]).toBeGreaterThan(at(-15)[2] * 5);
  expect(Math.max(...at(18))).toBeLessThan(0.001);
});

test("an LED that is off gives no light, on the body or on the table", () => {
  const { binding, glow, light, table } = panel();
  poseDiffuse(binding);
  expect(binding.sheet.visible).toBe(false);
  light(2, [0, 1, 0], 1);
  expect(binding.sheet.visible).toBe(true);
  expect(Math.max(...glow.array)).toBeGreaterThan(0.7);
  expect(Math.max(...table)).toBeGreaterThan(0.001);
  light(2, [0, 1, 0], 0);
  expect(binding.sheet.visible).toBe(false);
  expect(Math.max(...glow.array, ...table)).toBe(0);
});

test("a frame that changes no LED mixes nothing again", () => {
  const { binding, glow, light } = panel();
  light(1, [1, 1, 0], 0.5);
  const { version } = glow;
  poseDiffuse(binding);
  expect(glow.version).toBe(version);
  light(1, [1, 1, 0], 0.6);
  expect(glow.version).toBe(version + 1);
});

test("a changed LED behind the body asks for a picture and lights it, and a still one asks for none", () => {
  const { binding, glow, leds } = panel();
  const glows = leds.map(({ material }, channel) => ({ by: { kind: "pixel", channel }, material, base: new Color(1, 1, 1) }));
  const built = { glows, diffused: [binding], screens: [], slides: [], sliders: [], turns: [] } as unknown as DrawnScene;
  const frame = (seq: number, green: number) =>
    ({ type: "frame", seq, t_ps: seq, state: "playing", diagnostics: 0, led_a: [], pins: [], switches: [], pixel_rgb: leds.map(() => [0, green, 0]) }) as FrameMessage;
  poseFrame(built, frame(1, 0), [], []);
  expect(changes(built, frame(1, 0), frame(2, 0), [], [])).toBe(false);
  expect(changes(built, frame(1, 0), frame(3, 255), [], [])).toBe(true);
  poseFrame(built, frame(3, 255), [], []);
  expect(Math.max(...glow.array)).toBeGreaterThan(0.7);
});
