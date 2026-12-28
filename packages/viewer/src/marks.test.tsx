// @vitest-environment happy-dom

import { act, createRoot, extend, useFrame } from "@react-three/fiber";
import { Group, Object3D, Vector3 } from "three";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { Control } from "./controls";
import { createHoverStore } from "./hover";
import { Marks } from "./marks";

declare global {
  var IS_REACT_ACT_ENVIRONMENT: boolean;
}

globalThis.IS_REACT_ACT_ENVIRONMENT = true;
extend({ Group });

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "requestAnimationFrame", "cancelAnimationFrame", "performance", "Date"] });
});

afterEach(() => {
  vi.useRealTimers();
});

const button: Control = {
  kind: "button",
  ref: "@btn1",
  press: "@btn1",
  node: new Object3D(),
  place: { middle: new Vector3(), axis: new Vector3(0, 1, 0), across: new Vector3(1, 0, 0), half: [3, 3], radius: 3 },
} as unknown as Control;

/** The marks of one button on a canvas that draws only when asked, with nothing behind it that
 * draws. `at` is when each picture was drawn, in ms, and `halo` how far its wave had gone. */
async function marks() {
  const at: number[] = [];
  const halo: number[] = [];
  const canvas = document.createElement("canvas");
  const root = createRoot(canvas);
  const gl = { render: () => {}, setPixelRatio: () => {}, setSize: () => {}, dispose: () => {}, domElement: canvas, shadowMap: {}, xr: { addEventListener: () => {}, removeEventListener: () => {} } };
  await root.configure({ frameloop: "demand", gl: gl as never, size: { width: 800, height: 600, top: 0, left: 0 } });
  const Seen = () => {
    useFrame(({ scene }) => {
      at.push(performance.now());
      halo.push((scene.getObjectByName("mark:@btn1") as never as { material: { uniforms: { uHalo: { value: number } } } }).material.uniforms.uHalo.value);
    });
    return null;
  };
  await act(async () => {
    root.render(
      <>
        <Marks controls={[button]} channels={["@btn1"]} frame={{ current: null }} hover={createHoverStore()} first={null} used={false} />
        <Seen />
      </>
    );
  });
  return { at, halo, root };
}

test("the wave asks for about 20 even pictures a second, and rests once it has ended", async () => {
  const { at, halo, root } = await marks();
  await act(() => vi.advanceTimersByTimeAsync(9000));
  // The waves of the opening and of the first button.
  const steps = at.slice(1).map((time, k) => time - (at[k] as number)).slice(2);
  expect(steps.length).toBeGreaterThan(160);
  expect(Math.min(...steps)).toBeGreaterThanOrEqual(42);
  expect(Math.max(...steps)).toBeLessThanOrEqual(60);
  expect(Math.max(...steps) - Math.min(...steps)).toBeLessThanOrEqual(1);
  // The pulse that is on its way at 10 s ends, the picture after it has no wave, and none follows.
  await act(() => vi.advanceTimersByTimeAsync(4000));
  expect(halo.at(-1)).toBe(-1);
  expect(halo.at(-2)).toBeGreaterThan(0.95);
  const drawn = at.length;
  await act(() => vi.advanceTimersByTimeAsync(5000));
  expect(at.length).toBe(drawn);
  // A pointer that moves starts it again.
  window.dispatchEvent(new Event("pointermove"));
  root.unmount();
});
