// @vitest-environment happy-dom
import { Box3, type Group, Mesh, Vector3 } from "three";
import { beforeEach, expect, test, vi } from "vitest";
import { gloveHand } from "./hand-glove";
import { robotHand } from "./hand-robot";
import { skinHand } from "./hand-skin";
import { HANDS, TONES } from "./hands";
import { woodHand } from "./props";

const kept = new Map<string, string>();

beforeEach(() => {
  vi.resetModules();
  kept.clear();
  vi.stubGlobal("localStorage", { getItem: (key: string) => kept.get(key) ?? null, setItem: (key: string, value: string) => kept.set(key, value) });
  // happy-dom draws nothing, and the patterns of the wood and the glove are pictures.
  const pen = new Proxy({}, { get: () => () => undefined, set: () => true });
  HTMLCanvasElement.prototype.getContext = (() => pen) as unknown as HTMLCanvasElement["getContext"];
});

test("the page keeps the hand and the tone a person picks, and passes over one it does not know", async () => {
  const before = await import("./hands");
  before.setHand("robot");
  before.setHand("claw");
  expect(before.handChoice()).toMatchObject({ id: "robot", own: false });
  before.setTone(4);
  before.setTone(TONES.length);
  vi.resetModules();
  expect((await import("./hands")).handChoice()).toEqual({ id: "robot", tone: 4, own: true });
  kept.set("orbe-viewer-hand", "claw 99");
  vi.resetModules();
  expect((await import("./hands")).handChoice()).toMatchObject({ id: "wood", own: false });
});

test("a pick stays over the hand the address asked for", async () => {
  window.history.replaceState(null, "", "?project=lamp&hand=glove&tone=1");
  const hands = await import("./hands");
  expect(hands.handChoice()).toEqual({ id: "glove", tone: 1, own: true });
  hands.setHand("robot");
  expect(window.location.search).toBe("?project=lamp");
});

test("until a person picks a tone, any of them may show", async () => {
  const seen = new Set<number>();
  for (const at of [0, 0.5, 0.99]) {
    vi.resetModules();
    vi.spyOn(Math, "random").mockReturnValue(at);
    seen.add((await import("./hands")).handChoice().tone);
  }
  vi.restoreAllMocks();
  expect(seen).toEqual(new Set([0, 3, 5]));
});

/** Where the line out of the sensor first meets the hand, and the room the hand takes. */
function measured(hand: Group): { palm: number; box: Box3 } {
  hand.updateMatrixWorld(true);
  let palm = Number.POSITIVE_INFINITY;
  const [a, b, c] = [new Vector3(), new Vector3(), new Vector3()];
  hand.traverse((mesh) => {
    if (!(mesh instanceof Mesh)) return;
    const at = mesh.geometry.getAttribute("position");
    const index = mesh.geometry.index;
    for (let k = 0; k < (index?.count ?? at.count); k += 3) {
      const [i, j, l] = [0, 1, 2].map((n) => index?.getX(k + n) ?? k + n) as [number, number, number];
      a.fromBufferAttribute(at, i).applyMatrix4(mesh.matrixWorld);
      b.fromBufferAttribute(at, j).applyMatrix4(mesh.matrixWorld);
      c.fromBufferAttribute(at, l).applyMatrix4(mesh.matrixWorld);
      const area = (b.x - a.x) * (c.z - a.z) - (c.x - a.x) * (b.z - a.z);
      if (Math.abs(area) < 1e-9) continue;
      const u = (b.x * c.z - c.x * b.z) / area;
      const w = (c.x * a.z - a.x * c.z) / area;
      if (u < 0 || w < 0 || u + w > 1) continue;
      palm = Math.min(palm, u * a.y + w * b.y + (1 - u - w) * c.y);
    }
  });
  return { palm, box: new Box3().setFromObject(hand, true) };
}

test("every style is one hand to the sensor: the same place, size and pose", async () => {
  const styles = { wood: woodHand(), robot: robotHand(), skin: await skinHand(TONES[0]), glove: await gloveHand() };
  expect(Object.keys(styles)).toEqual(HANDS.map(({ id }) => id));
  const wood = measured(styles.wood);
  for (const [name, hand] of Object.entries(styles)) {
    const { palm, box } = measured(hand);
    expect(Math.abs(palm - wood.palm), `${name}: its palm`).toBeLessThan(0.6);
    for (const side of ["x", "y", "z"] as const) {
      expect(Math.abs(box.min[side] - wood.box.min[side]), `${name}: least ${side}`).toBeLessThan(2.5);
      expect(Math.abs(box.max[side] - wood.box.max[side]), `${name}: most ${side}`).toBeLessThan(2.5);
    }
  }
});
