import type { BrowserContext, Page } from "@playwright/test";
import { collectLogs, expect, headedSession, orbeJson, shot, test, twoFrames, waitState, type OrbeEnvelope } from "../../../e2e/support";

// blocks/knob-dial: a Guition JC3636K718 whose sketch moves its value by 5 each detent, from 0 to
// 100, prints `value=<n> mode=<warm|cool>` on each change, and switches the mode on a tap. The
// knob's ring is a continuous joint of 18 degrees a detent on `@knob.detents`, so a drag around
// it turns the knob, as `orbe set @knob.detents` does.

const VIEW = { width: 1280, height: 720 };
/** Degrees the ring turns a detent: the part's `ring` joint. */
const DETENT_DEG = 18;
/** The radius and height of the ring's flat top, in the part's frame, mm. */
const RIM = { r: 30.5, z: 26 };
/** A point on the housing's wall 3 mm below the ring, which starts at 14 mm: on the light band
 * and the base under it, off the ring's own mesh, in the part's frame, mm. */
const BELOW_RING = { r: 33, z: 11 };

interface Point {
  readonly x: number;
  readonly y: number;
}

/** Where the point of the ring's top at `deg` degrees about +Z from the part's +X is on the page. */
function rimAt(page: Page, deg: number): Promise<Point> {
  return knobAt(page, deg, RIM.r, RIM.z);
}

/** Where the point `r` mm from the knob's axis at height `z`, `deg` degrees about +Z from the
 * part's +X, is on the page. */
function knobAt(page: Page, deg: number, r: number, z: number): Promise<Point> {
  return page.evaluate(
    ([deg, r, z]) => {
      const { scene, camera, size } = window.orbeViewer.get();
      const knob = scene.getObjectByName("@knob");
      const ring = knob?.getObjectByName("ring");
      if (ring === undefined) throw new Error("no @knob ring");
      const a = (deg * Math.PI) / 180;
      const at = knob.localToWorld(ring.position.clone().set(r * Math.cos(a), r * Math.sin(a), z)).project(camera);
      const rect = document.querySelector("canvas").getBoundingClientRect();
      return { x: rect.left + ((at.x + 1) / 2) * size.width, y: rect.top + ((1 - at.y) / 2) * size.height };
    },
    [deg, r, z] as const,
  );
}

/** The camera's place and the point it orbits. */
function cameraOf(page: Page): Promise<number[]> {
  return page.evaluate(() => {
    const { camera, controls } = window.orbeViewer.get();
    return [...camera.position.toArray(), ...controls.target.toArray()];
  });
}

/** The name of the object a press at `at` lands on first, and its parent's. */
function hitAt(page: Page, at: Point): Promise<string[]> {
  return page.evaluate(
    ({ x, y }) => {
      const { scene, camera, raycaster, size } = window.orbeViewer.get();
      const rect = document.querySelector("canvas").getBoundingClientRect();
      raycaster.setFromCamera({ x: ((x - rect.left) / size.width) * 2 - 1, y: -((y - rect.top) / size.height) * 2 + 1 }, camera);
      const hit = raycaster.intersectObject(scene.getObjectByName("@knob"), true)[0]?.object;
      return [hit?.name ?? "", hit?.parent?.name ?? ""];
    },
    at,
  );
}

/** Where pixel (x, y) of `@knob.lcd`'s 360 x 360 image is on the page. */
function pixelAt(page: Page, x: number, y: number): Promise<Point> {
  return page.evaluate(
    ([x, y]) => {
      const { scene, camera, size } = window.orbeViewer.get();
      let mesh;
      scene
        .getObjectByName("@knob.lcd")
        ?.getObjectByName("glass")
        ?.traverse((object) => {
          if (object.isMesh && mesh === undefined) mesh = object;
        });
      if (mesh === undefined) throw new Error("no @knob.lcd glass");
      mesh.geometry.computeBoundingBox();
      const box = mesh.geometry.boundingBox;
      const local = box.max.clone();
      local.x = box.min.x + ((x + 0.5) / 360) * (box.max.x - box.min.x);
      local.y = box.max.y - ((y + 0.5) / 360) * (box.max.y - box.min.y);
      const at = mesh.localToWorld(local).project(camera);
      const rect = document.querySelector("canvas").getBoundingClientRect();
      return { x: rect.left + ((at.x + 1) / 2) * size.width, y: rect.top + ((1 - at.y) / 2) * size.height };
    },
    [x, y] as const,
  );
}

/** A hash of the glass the page shows on `@knob.lcd`, read once the page has drawn two frames.
 * A frame's screens reach the glass only when the page draws, which a slow machine does seldom,
 * and a frame carries a screen's writes before the serial line the sketch prints after them. So
 * once the page shows that line, the second frame it draws after shows that glass. */
async function glass(page: Page): Promise<number> {
  await page.evaluate(
    () =>
      new Promise<void>((resolve) => {
        requestAnimationFrame(() => requestAnimationFrame(() => resolve()));
      }),
  );
  return page.evaluate(() => {
    let data: Uint8Array | undefined;
    window.orbeViewer
      .get()
      .scene.getObjectByName("@knob.lcd")
      ?.getObjectByName("glass")
      ?.traverse((object) => {
        data ??= object.material?.emissiveMap?.image?.data;
      });
    if (data === undefined) throw new Error("no glass image");
    let hash = 2166136261;
    for (const byte of data) hash = Math.imul(hash ^ byte, 16777619) >>> 0;
    return hash;
  });
}

/** The ring's turn from where the model draws it, in whole degrees clockwise seen from above, which
 * is the joint's axis -Z. */
function ringDegrees(page: Page): Promise<number> {
  return page.evaluate(() => {
    const q = window.orbeViewer.get().scene.getObjectByName("@knob")?.getObjectByName("ring")?.quaternion;
    if (q === undefined) throw new Error("no @knob ring");
    // Adding 0 reads -0 as 0.
    return Math.round((2 * Math.atan2(-q.z, q.w) * 180) / Math.PI) + 0;
  });
}

function cursor(page: Page): Promise<string> {
  return page.evaluate(() => document.querySelector("canvas")?.style.cursor ?? "");
}

test.describe("dial", () => {
  // Each test goes on from the dial the one before it left.
  test.describe.configure({ mode: "serial" });
  let context: BrowserContext;
  let page: Page;
  let logs: string[] = [];
  let env: NodeJS.ProcessEnv = process.env;
  let session = { ok: false, url: null as string | null, error: null as unknown, runtime: "" };
  /** Every command the page sent, in order. */
  const sent: { cmd?: string; ref?: string; value?: number | string; x?: number; y?: number }[] = [];
  /** The angle of the ring's point nearest the camera, where each drag starts. */
  let front = 0;
  let restGlass = 0;
  let quarterGlass = 0;

  const orbe = (...args: string[]): OrbeEnvelope => orbeJson(process.env.ORBE ?? "", args, env);
  const sets = () => sent.filter((m) => m.cmd === "set");
  const serial = async () => (await page.locator('[data-testid="serial"]').textContent()) ?? "";
  const detents = () => orbe("get", "@knob.detents").data?.value;

  const paused = () => listed(orbe("pause", "--edges"));

  /** Steps `steps` times 300 ms, two detents at most each, and adds up what each step lists. */
  function stepped(steps: number) {
    const sum = { ok: true, clockwise: 0, counter: 0, printed: [] as (string | undefined)[] };
    for (let k = 0; k < steps; k += 1) {
      const each = listed(orbe("step", "300ms", "--edges"));
      sum.ok &&= each.ok;
      sum.clockwise += each.clockwise;
      sum.counter += each.counter;
      sum.printed.push(...each.printed);
    }
    return sum;
  }

  /** Drags around the ring from `front` by `turn` degrees, clockwise positive seen from above, in
   * moves of `every` degrees, `pause` ms apart, along the ring's top or along `along`. */
  async function drag(turn: number, every: number, pause: number, along = RIM) {
    const start = await knobAt(page, front, along.r, along.z);
    await page.mouse.move(start.x, start.y);
    await page.mouse.down();
    const moves = Math.round(Math.abs(turn) / every);
    for (let k = 1; k <= moves; k += 1) {
      const to = await knobAt(page, front - (Math.sign(turn) * every * k), along.r, along.z);
      await page.mouse.move(to.x, to.y);
      if (pause > 0) await page.waitForTimeout(pause);
    }
    await page.mouse.up();
  }

  /** The detents a reply of `orbe pause --edges` or `orbe step --edges` lists on each knob
   * contact, as the falling edges of its line, and the values the sketch printed. A reply counts
   * the changes and edges it left out in `more` and `edges_more`, so both must be 0. */
  function listed(reply: OrbeEnvelope) {
    type Change = { kind: string; refs?: string[]; level?: string; text?: string };
    const data = reply.data as { changes?: Change[]; edges?: Change[]; more?: number; edges_more?: number } | undefined;
    const changes = data?.changes ?? [];
    const edges = data?.edges ?? [];
    const lows = (name: string) => edges.filter((c) => c.refs?.[0] === name && c.level === "low").length;
    return {
      ok: reply.ok && data?.more === 0 && data?.edges_more === 0,
      clockwise: lows("knob.GPIO1"),
      counter: lows("knob.GPIO2"),
      printed: changes.filter((c) => c.kind === "serial").map((c) => c.text?.trim()),
    };
  }

  test.beforeAll(async ({ browser }) => {
    session = headedSession();
    env = { ...process.env, XDG_RUNTIME_DIR: session.runtime };
    delete env.ORBE_SESSION;
    delete env.ORBE_VIEWER_DIR;
    // Touch too, so one page takes both the mouse and a finger.
    context = await browser.newContext({ viewport: VIEW, hasTouch: true });
    page = await context.newPage();
    logs = collectLogs(page, "all");
    page.on("websocket", (socket) =>
      socket.on("framesent", ({ payload }) => {
        sent.push(JSON.parse(String(payload)));
      }),
    );
  });

  test.afterAll(async () => {
    await context?.close();
  });

  test("the page opens the dial at 0, and hovering the ring shows a grab cursor and says what a hand can do", async () => {
    expect(session.ok, JSON.stringify(session.error)).toBe(true);
    await page.goto(session.url ?? "");
    await page.waitForFunction(() => window.orbeViewer?.get().scene.getObjectByName("@knob")?.getObjectByName("ring") !== undefined, null, {
      timeout: 60_000,
    });
    await waitState(page, "paused");
    expect(orbe("step", "--until", 'serial contains "dial ready"', "--timeout", "2s").ok).toBe(true);
    expect(orbe("step", "20ms").ok).toBe(true);
    await expect.poll(serial, { timeout: 30_000 }).toContain("value=0 mode=warm");
    restGlass = await glass(page);

    let low = -Infinity;
    for (let deg = 0; deg < 360; deg += 10) {
      const at = await rimAt(page, deg);
      if (at.y > low) {
        low = at.y;
        front = deg;
      }
    }
    const rim = await rimAt(page, front);
    await page.mouse.move(rim.x, rim.y);
    await expect.poll(() => cursor(page)).toBe("grab");
    await expect(page.locator('[data-testid="hover-label"]')).toHaveText("Turn knob@knob.detents");
    await shot(page, "dial-hover-ring");
    const middle = await pixelAt(page, 180, 180);
    await page.mouse.move(middle.x, middle.y);
    await expect.poll(() => cursor(page)).toBe("pointer");
    expect({ detents: detents(), ring: await ringDegrees(page) }).toEqual({ detents: 0, ring: 0 });
  });

  test("a quarter turn clockwise on the ring sends sets up to 5 detents, and the dial shows 25", async () => {
    await page.click('[data-testid="play"]');
    await waitState(page, "playing");
    const from = sets().length;
    await drag(90, 5, 16);
    await expect.poll(() => sets().at(-1)?.value).toBe(5);
    const values = sets().slice(from).map((m) => m.value as number);
    expect(sets().slice(from).every((m) => m.ref === "@knob.detents")).toBe(true);
    expect(values.every((v, k) => k === 0 || v > (values[k - 1] as number)), JSON.stringify(values)).toBe(true);
    await expect.poll(() => ringDegrees(page)).toBe(90);
    expect(detents()).toBe(5);
    await expect.poll(serial, { timeout: 60_000 }).toContain("value=25 mode=warm");
    quarterGlass = await glass(page);
    expect(quarterGlass).not.toBe(restGlass);
    await shot(page, "dial-quarter-clockwise");
  });

  test("`orbe pause` lists the page's turn: five clockwise detents and the values the sketch printed", async () => {
    const turned = paused();
    await waitState(page, "paused");
    expect(turned).toEqual({
      ok: true,
      clockwise: 5,
      counter: 0,
      printed: ["value=5 mode=warm", "value=10 mode=warm", "value=15 mode=warm", "value=20 mode=warm", "value=25 mode=warm"],
    });
  });

  test("half a turn counter-clockwise on the paused page sends sets down to -5, ten detents back, and the dial shows 0", async () => {
    const from = sets().length;
    await drag(-180, 5, 16);
    await expect.poll(() => sets().at(-1)?.value).toBe(-5);
    const values = sets().slice(from).map((m) => m.value as number);
    expect(values.every((v, k) => k === 0 || v < (values[k - 1] as number)), JSON.stringify(values)).toBe(true);
    await expect.poll(() => ringDegrees(page)).toBe(-90);
    // The sets land on the paused session once time runs, and its ten detents take 130 ms each.
    expect(stepped(6)).toEqual({
      ok: true,
      clockwise: 0,
      counter: 10,
      printed: ["value=20 mode=warm", "value=15 mode=warm", "value=10 mode=warm", "value=5 mode=warm", "value=0 mode=warm"],
    });
    expect(detents()).toBe(-5);
    await expect.poll(serial).toContain("value=0 mode=warm");
    expect(await glass(page)).not.toBe(quarterGlass);
    await shot(page, "dial-half-counter-clockwise");
  });

  test("a tap on the glass is a touch, not a turn, and switches the dial to cool", async () => {
    const warm = await glass(page);
    const from = sent.length;
    const at = await pixelAt(page, 180, 300);
    await page.mouse.move(at.x, at.y);
    await page.mouse.down();
    await page.mouse.up();
    await expect.poll(() => sent.slice(from).filter((m) => m.cmd === "release").length).toBe(1);
    expect(sent.slice(from).map(({ cmd, ref, x, y }) => ({ cmd, ref, x, y }))).toEqual([
      { cmd: "press", ref: "@knob.tp", x: 180, y: 300 },
      { cmd: "release", ref: "@knob.tp", x: undefined, y: undefined },
    ]);
    expect(orbe("step", "50ms").ok).toBe(true);
    await expect.poll(serial, { timeout: 30_000 }).toContain("tap x=180 y=300");
    await expect.poll(serial, { timeout: 30_000 }).toContain("value=0 mode=cool");
    expect(detents()).toBe(-5);
    expect(await glass(page)).not.toBe(warm);
    await shot(page, "dial-tap");
  });

  test("a fast full turn in four moves sends no detent twice and drops none", async () => {
    const from = sets().length;
    await drag(360, 90, 0);
    await expect.poll(() => sets().at(-1)?.value).toBe(15);
    const values = sets().slice(from).map((m) => m.value as number);
    expect(values.every((v, k) => k === 0 || v > (values[k - 1] as number)), JSON.stringify(values)).toBe(true);
    // Twenty detents at 130 ms each, from -5 to 15, take the sketch from 0 to its top, 100.
    const turned = stepped(10);
    expect({ ok: turned.ok, clockwise: turned.clockwise, counter: turned.counter, last: turned.printed.at(-1) }).toEqual({
      ok: true,
      clockwise: 20,
      counter: 0,
      last: "value=100 mode=cool",
    });
    expect(detents()).toBe(15);
    await shot(page, "dial-fast-turn");
  });

  test("a finger turns the ring as the mouse does: a quarter turn clockwise is five detents, and the camera stays still", async () => {
    const camera = await cameraOf(page);
    const from = sets().length;
    const cdp = await context.newCDPSession(page);
    const touch = async (type: string, at?: Point) =>
      cdp.send("Input.dispatchTouchEvent", { type, touchPoints: at === undefined ? [] : [{ x: at.x, y: at.y, id: 1 }] });
    await touch("touchStart", await rimAt(page, front));
    for (let k = 1; k <= 18; k += 1) {
      await touch("touchMove", await rimAt(page, front - 5 * k));
      await page.waitForTimeout(16);
    }
    await touch("touchEnd");
    await cdp.detach();
    await expect.poll(() => sets().at(-1)?.value).toBe(20);
    const values = sets().slice(from).map((m) => m.value as number);
    expect(values.every((v, k) => k === 0 || v > (values[k - 1] as number)), JSON.stringify(values)).toBe(true);
    const turned = stepped(3);
    expect({ ok: turned.ok, clockwise: turned.clockwise, counter: turned.counter }).toEqual({ ok: true, clockwise: 5, counter: 0 });
    expect(detents()).toBe(20);
    const now = await cameraOf(page);
    expect(Math.max(...now.map((v, k) => Math.abs(v - (camera[k] as number))))).toBeLessThan(1e-6);
  });

  test("two fingers whose first lands on the glass or the ring move the camera, and send the knob nothing", async () => {
    /** Frames the scene again, and runs the controls' damping out, which a pinch's pan leaves
     * creeping for many frames, so the camera is still for the next test. */
    const reframe = async () => {
      await page.keyboard.press("f");
      await twoFrames(page);
      const left = await page.evaluate(() => {
        const { camera, controls } = window.orbeViewer.get();
        let last: number[] = [];
        for (let k = 0; k < 5000; k += 1) {
          controls.update();
          const now: number[] = [...camera.position.toArray(), ...controls.target.toArray()];
          if (last.length > 0 && Math.max(...now.map((v, i) => Math.abs(v - (last[i] as number)))) < 1e-12) return k;
          last = now;
        }
        return -1;
      });
      expect(left).toBeGreaterThanOrEqual(0);
    };
    const cdp = await context.newCDPSession(page);
    const fingers = (type: string, points: Point[]) =>
      cdp.send("Input.dispatchTouchEvent", { type, touchPoints: points.map((at, k) => ({ x: at.x, y: at.y, id: k + 1 })) });
    /** Spreads two fingers apart from `first` and `second`, and gives how far the camera moved, mm.
     * With `apart`, the second lands in a touch event after the first's. */
    const pinch = async (first: Point, second: Point, apart: boolean) => {
      const camera = await cameraOf(page);
      if (apart) await fingers("touchStart", [first]);
      await fingers("touchStart", [first, second]);
      for (let k = 1; k <= 4; k += 1) {
        await fingers("touchMove", [
          { x: first.x - 20 * k, y: first.y - 7 * k },
          { x: second.x + 20 * k, y: second.y + 7 * k },
        ]);
        await page.waitForTimeout(16);
      }
      await fingers("touchEnd", []);
      const moved = async () => {
        const now = await cameraOf(page);
        return Math.max(...now.map((v, k) => Math.abs(v - (camera[k] as number))));
      };
      await expect.poll(moved).toBeGreaterThan(1);
      // Long enough for a late tap or turn to reach the session, which the test expects none of.
      await page.waitForTimeout(400);
      return moved();
    };
    const from = sent.length;
    // Both fingers in one touch event, as a pinch often lands: the first finger's grace has not
    // run out, so its touch on the glass never goes.
    const middle = await pixelAt(page, 180, 180);
    const onGlass = await pinch(middle, { x: middle.x + 70, y: middle.y + 20 }, false);
    await reframe();
    // The second finger in a later event, while the first is on the ring. A turn sends only as
    // the finger moves, so however long the page took between the two, nothing goes.
    const rim = await rimAt(page, front);
    const onRing = await pinch(rim, { x: rim.x + 90, y: rim.y - 30 }, true);
    await cdp.detach();
    const toKnob = sent.slice(from).filter((m) => m.cmd === "press" || m.cmd === "release" || m.cmd === "set");
    expect({ glassMoved: onGlass > 1, ringMoved: onRing > 1, toKnob }).toEqual({ glassMoved: true, ringMoved: true, toKnob: [] });
    // The sketch saw no tap and no turn.
    expect(stepped(1).printed).toEqual([]);
    expect(detents()).toBe(20);
    await shot(page, "dial-two-finger-pinch");
    // Back to the framed view, where the next drag finds the ring's front.
    await reframe();
  });

  test("a finger on the glass that the window loses within its grace sends nothing", async () => {
    const from = sent.length;
    const at = await pixelAt(page, 180, 180);
    await page.evaluate(() => window.addEventListener("pointerdown", () => setTimeout(() => window.dispatchEvent(new Event("blur")), 0), { once: true }));
    const cdp = await context.newCDPSession(page);
    await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [{ x: at.x, y: at.y, id: 1 }] });
    // Longer than the grace.
    await page.waitForTimeout(400);
    await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
    await cdp.detach();
    await twoFrames(page);
    expect(sent.slice(from).filter((m) => m.cmd === "press" || m.cmd === "release")).toEqual([]);
  });

  test("a drag that starts just below the ring, off its mesh, turns it, and the camera stays still", async () => {
    const camera = await cameraOf(page);
    const from = sets().length;
    await drag(90, 5, 16, BELOW_RING);
    const moved = async () => {
      const now = await cameraOf(page);
      return Math.max(...now.map((v, k) => Math.abs(v - (camera[k] as number))));
    };
    await expect.poll(async () => ({ set: sets().at(-1)?.value, moved: (await moved()) > 1e-6 })).toEqual({ set: 25, moved: false });
    const values = sets().slice(from).map((m) => m.value as number);
    expect(values.every((v, k) => k === 0 || v > (values[k - 1] as number)), JSON.stringify(values)).toBe(true);
    await page.waitForTimeout(500);
    expect(await moved()).toBeLessThan(1e-6);
    // The press lands on the dial's pick target, in front of the band and the base.
    expect(await hitAt(page, await knobAt(page, front, BELOW_RING.r, BELOW_RING.z))).toEqual(["pick", "ring"]);
    const turned = stepped(3);
    expect({ ok: turned.ok, clockwise: turned.clockwise, counter: turned.counter }).toEqual({ ok: true, clockwise: 5, counter: 0 });
    expect(detents()).toBe(25);
  });

  test("the page refused nothing", async () => {
    const errors = await page.evaluate(() => document.querySelector('[data-testid="errors"]')?.textContent ?? "");
    expect({ errors, pageErrors: logs.filter((line) => line.startsWith("pageerror")) }).toEqual({ errors: "", pageErrors: [] });
  });

  test("`orbe close` ends the session", async () => {
    const closed = orbe("close");
    await page.waitForSelector('[data-testid="closed"]', { timeout: 10_000 });
    expect(closed.ok).toBe(true);
  });
});
