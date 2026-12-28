import { expect, test } from "vitest";
import { Pace } from "./pace";

/** A device drawing one page. `turn` moves the view for `gaps`, `rest` leaves it still until the
 * page asks for no more pictures. Both say for each picture whether it was soft. */
function device() {
  const pace = new Pace();
  let now = 1000;
  return {
    turn: (gaps: readonly number[]) => gaps.map((gap) => pace.picture((now += gap), true).soft),
    rest(gaps: readonly number[]): boolean[] {
      const soft: boolean[] = [];
      for (const gap of gaps) {
        const drawn = pace.picture((now += gap), false);
        soft.push(drawn.soft);
        if (!drawn.again) break;
      }
      return soft;
    },
    wait: (ms: number) => (now += ms),
  };
}
/** A screen of 60 pictures a second on a device that misses every other one: 40 a second. */
const missing = (count: number) => Array.from({ length: count }, (_, k) => (k % 2 === 0 ? 16.7 : 33.3));
const every = (count: number, gap: number) => Array.from({ length: count }, () => gap);
/** How often the pictures change between sharp and soft. */
const changes = (soft: readonly boolean[]) => soft.filter((each, k) => k > 0 && each !== soft[k - 1]).length;

test("a device that keeps up is never soft, though each turn starts late and one stops", () => {
  const fast = device();
  for (let k = 0; k < 20; k += 1) {
    const gaps = [66, 33, 33, ...every(80, 16.7), k === 7 ? 900 : 33, ...every(80, 16.7)];
    expect(fast.turn(gaps)).not.toContain(true);
    // It rests after 150 ms and asks for nothing more.
    expect(fast.rest(every(500, 16.7)).length).toBeLessThan(12);
    fast.wait(3000);
  }
});

test("a hand that moves now and then is not a slow device", () => {
  const fast = device();
  for (let k = 0; k < 200; k += 1) {
    expect(fast.turn([400, 16.7])).toEqual([false, false]);
    fast.rest(every(500, 16.7));
  }
});

test("a slow device turns soft once in a turn, rests sharp and starts its next turn soft", () => {
  const slow = device();
  const first = slow.turn([...missing(60), ...every(120, 16.7)]);
  expect(first[30]).toBe(false);
  expect(first.at(-1)).toBe(true);
  expect(changes(first)).toBe(1);
  const still = slow.rest(missing(500));
  expect(still.at(-1)).toBe(false);
  expect(changes(still)).toBe(1);
  expect(slow.turn(every(300, 16.7))).not.toContain(false);
  // The full picture was tried just now, so this rest asks for nothing.
  expect(slow.rest(missing(500)).length).toBeLessThan(12);
});

test("a device slow for a moment is sharp again from its next turn", () => {
  const busy = device();
  expect(busy.turn(missing(100)).at(-1)).toBe(true);
  busy.rest(every(500, 16.7));
  expect(busy.turn(every(300, 16.7))).not.toContain(true);
});

test("a screen of 30 pictures a second is no slow device", () => {
  expect(device().turn(every(300, 33.3))).not.toContain(true);
});
