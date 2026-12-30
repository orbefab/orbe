import { createHash } from "node:crypto";
import type { Browser, BrowserContext, CDPSession, Page } from "@playwright/test";
import { BACKS, collectLogs, expect, menuFits, openCard, openInputs, pointOn, rendersDir, shot, stageTheme, startCards, test, textOf, twoFrames, viewSettled, waitState } from "../../../e2e/support";

const VIEW = { width: 1280, height: 720 };
const near = (a: number[], b: number[], tolerance = 1e-3) => a.length === b.length && a.every((value, i) => Math.abs(value - b[i]) <= tolerance);
const SWITCH: Record<string, string> = { "@btn1": "stem", "@nano.sw_reset": "button" };

const sha256 = (text: string) => createHash("sha256").update(text).digest("hex");

/** Serves nano-button-led with `part` of the registry too, and its scene as `edit` leaves it. */
async function serveWith(context: BrowserContext, base: string, part: string, edit: (scene: string) => string) {
  const registry = `${base}/registry`;
  const json = async (path: string) => (await fetch(`${registry}/${path}`)).json();
  const index = await json("index.json");
  const row = index.items.find(({ name }: { name: string }) => name === "nano-button-led");
  const added = index.items.find(({ name }: { name: string }) => name === part);
  const record = await json(row.url);
  const file = record.files.find(({ path }: { path: string }) => path === "scene.jsonc");
  const scene = edit(await (await fetch(`${registry}/${file.url}`)).text());
  Object.assign(file, { sha256: sha256(scene), url: `files/${sha256(scene)}`, bytes: Buffer.byteLength(scene) });
  record.registryDependencies.push(`${added.name}@${added.version}`);
  const files = [...record.files].sort((a, b) => (a.path < b.path ? -1 : 1));
  record.hash = `sha256:${sha256(files.map(({ sha256, path }) => `${sha256}  ${path}\n`).join(""))}`;
  const text = JSON.stringify(record);
  Object.assign(row, { sha256: sha256(text), bytes: Buffer.byteLength(text) });
  for (const [path, body] of [["index.json", JSON.stringify(index)], [row.url, text], [file.url, scene]] as const)
    await context.route(`${registry}/${path}`, (route) => route.fulfill({ body }));
}

/** A pin header on the breadboard that nothing is wired to. */
const serveOpenHeader = (context: BrowserContext, base: string) =>
  serveWith(context, base, "pin-header-1x3", (scene) =>
    scene
      .replace('"parts": {', '"parts": { "header": { "type": "pin-header-1x3", "not_simulated": "Nothing in the circuit is wired to it." },')
      .replace('"layout": {', '"layout": { "header": { "on": { "1": "bb.f26" } },'),
  );

/** A capacitor no solver can charge on D13, so the session faults as it opens. */
const serveFault = (context: BrowserContext, base: string) =>
  serveWith(context, base, "capacitor-ceramic-disc", (scene) =>
    scene.replace('"parts": {', '"parts": { "c1": { "type": "capacitor-ceramic-disc", "capacitance": "1e300" },').replace('"wires": [', '"wires": [["c1.a", "nano.D13"], ["c1.b", "nano.GND"],'),
  );

/** The page with no token and no `?block=`, which runs nano-button-led in the Worker. */
async function open(browser: Browser, base: string, { touch = false, openHeader = false } = {}) {
  const context = await browser.newContext({ viewport: VIEW, hasTouch: touch });
  if (openHeader) await serveOpenHeader(context, base);
  // No card covers the scene, so a press lands where the test aims it.
  await startCards(context, []);
  const page = await context.newPage();
  const logs = collectLogs(page, "all");
  await page.goto(`${base}/`);
  await page.waitForFunction(
    () => {
      const scene = window.orbeViewer?.get().scene;
      return scene?.getObjectByName("@bb") !== undefined && scene.getObjectByName("@btn1")?.getObjectByName("stem") !== undefined;
    },
    null,
    { timeout: 120_000 },
  );
  await waitState(page, "paused");
  await still(page);
  // With no graphics card the pictures of the load are still being drawn. Reading a pixel waits for them.
  await page.evaluate(() => {
    const gl = window.orbeViewer.get().gl.getContext();
    gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array(4));
  });
  const rest = await pose(page, "@btn1");
  const cdp = await context.newCDPSession(page);
  return { context, page, logs, rest, cdp };
}

/** Damping steps once per `controls.update()`, which the rig calls once per drawn frame.
 * The checks read the settled pose, so step `update()` here until the pose is still. */
async function still(page: Page) {
  const result = await page.evaluate(() => {
    let last: number[] | undefined;
    let calm = 0;
    let frames = 0;
    let now: number[] = [];
    while (calm < 5 && frames < 600) {
      window.orbeViewer.get().controls.update();
      const { controls, camera } = window.orbeViewer.get();
      now = [...controls.target.toArray(), ...camera.position.toArray(), camera.zoom];
      calm = last !== undefined && now.every((value, i) => Math.abs(value - last[i]) < 0.01) ? calm + 1 : 0;
      last = now;
      frames += 1;
    }
    return { frames, calm, now };
  });
  const settled = result as { frames: number; calm: number; now: number[] };
  if (settled.calm < 5) throw new Error(`the camera still moved after ${settled.frames} frames: ${JSON.stringify(settled.now)}`);
}

/** The camera holds still, so a press lands where the test aims it. A pointer that moved while it
 * held btn1 turned the camera too, and that turn eases out over many frames after the lift.
 * `viewSettled` sees only the view offset, and draws the frames that show the pose. */
async function cameraAtRest(page: Page) {
  await still(page);
  await viewSettled(page);
}

type Pose = { target: number[]; position: number[] };

/** Waits until a swing or a step the page eases has ended, and gives where the camera then stands:
 * ten frames running that move it less than a ten-thousandth of a mm. */
const rested = (page: Page): Promise<Pose> =>
  page.evaluate(
    () =>
      new Promise((resolve, reject) => {
        let last: number[] = [];
        let calm = 0;
        // A step takes some 40 frames to ease out, and a busy machine with no graphics card draws one a second.
        const until = performance.now() + 90_000;
        const look = () => {
          const { controls, camera } = window.orbeViewer.get();
          const now = [...controls.target.toArray(), ...camera.position.toArray()] as number[];
          calm = last.length > 0 && now.every((value, i) => Math.abs(value - last[i]) < 1e-4) ? calm + 1 : 0;
          last = now;
          if (calm >= 10) resolve({ target: now.slice(0, 3), position: now.slice(3) });
          else if (performance.now() > until) reject(new Error(`the camera still moves: ${JSON.stringify(now)}`));
          else requestAnimationFrame(look);
        };
        requestAnimationFrame(look);
      }),
  );

const lookFrom = ({ position, target }: Pose) => position.map((value, i) => value - target[i]);
/** How far above its target the camera stands, from 1 straight over it to -1 straight under it. */
const above = (pose: Pose) => lookFrom(pose)[1] / Math.hypot(...lookFrom(pose));

/** Goes to the top, or from there back to where the view was. */
async function goTop(page: Page, top: boolean) {
  await page.keyboard.press("t");
  expect(above(await rested(page)) > 0.999, "straight over the build").toBe(top);
}

const watchPointer = (page: Page) =>
  page.evaluate(() => {
    window.orbeViewer.get().gl.domElement.addEventListener("pointerdown", (event: PointerEvent) => {
      window.lastPointer = event.pointerId;
    });
  });

const dispatchPointer = (page: Page, type: string, init: Record<string, unknown>) =>
  page.evaluate(
    ([type, init]) => {
      const canvas = window.orbeViewer.get().gl.domElement;
      const before = canvas.hasPointerCapture(window.lastPointer);
      canvas.dispatchEvent(new PointerEvent(type, { bubbles: true, pointerId: window.lastPointer, ...init }));
      return { before, after: canvas.hasPointerCapture(window.lastPointer) };
    },
    [type, init] as const,
  );

const errorsShown = (page: Page) => page.evaluate(() => document.querySelector('[data-testid="errors"]')?.textContent ?? null);

function pose(page: Page, ref: string): Promise<number[]> {
  const node = SWITCH[ref];
  if (node === undefined) throw new Error(`no switch node for ${ref}`);
  return page.evaluate(
    ([ref, node]) => {
      const object = window.orbeViewer.get().scene.getObjectByName(ref)?.getObjectByName(node);
      if (object === undefined) throw new Error(`no ${ref} ${node}`);
      // World millimetres. The node's own position is in the GLB's metres.
      return object.getWorldPosition(object.position.clone()).toArray() as number[];
    },
    [ref, node] as const,
  );
}

const shifted = (rest: number[], now: number[]) => now.some((value, i) => Math.abs(value - (rest[i] ?? 0)) > 0.05);

/** A press lands at `now`, and a frame shows a contact only once time has moved past it. */
async function play(page: Page): Promise<void> {
  if ((await textOf(page, "state")) === "playing") return;
  await page.click('[data-testid="play"]');
  await waitState(page, "playing");
}

/** Wait until the switch has travelled, or returned, because the Worker answers after the click. */
async function waitHeld(page: Page, ref: string, rest: number[], held: boolean): Promise<void> {
  const node = SWITCH[ref];
  await page.waitForFunction(
    ({ ref, node, rest, held }) => {
      const object = window.orbeViewer.get().scene.getObjectByName(ref)?.getObjectByName(node);
      if (object === undefined) return false;
      const now = object.getWorldPosition(object.position.clone()).toArray() as number[];
      const moved = now.some((value: number, i: number) => Math.abs(value - rest[i]) > 0.05);
      return moved === held;
    },
    { ref, node, rest, held },
    { timeout: 10_000 },
  );
}

/** The switch is still where `held` says, after long enough for a late frame to arrive. */
async function remains(page: Page, ref: string, rest: number[], held: boolean): Promise<void> {
  await page.waitForTimeout(400);
  const now = await pose(page, ref);
  expect(shifted(rest, now), `${ref} held=${held} ${JSON.stringify({ rest, now })}`).toBe(held);
}

const pointAt = (page: Page, ref: string, at: number[]) =>
  page.evaluate(
    ([ref, at]) => {
      const { scene, camera, size } = window.orbeViewer.get();
      const group = scene.getObjectByName(ref);
      const screen = group.localToWorld(group.position.clone().set(...at)).project(camera);
      return { x: ((screen.x + 1) / 2) * size.width, y: ((1 - screen.y) / 2) * size.height };
    },
    [ref, at] as const,
  );

/** A point in the frame's margin. The scene fills the view inside that margin, so a drag
 * that starts here is on the mat and the camera pans. */
const pointOnMat = (page: Page) =>
  page.evaluate(() => {
    const { scene, camera, size, raycaster, pointer } = window.orbeViewer.get();
    const kind = (x: number, y: number) => {
      raycaster.setFromCamera(pointer.clone().set((x / size.width) * 2 - 1, 1 - (y / size.height) * 2), camera);
      const hit = raycaster.intersectObjects(scene.children, true)[0];
      return hit?.object.geometry?.type === "PlaneGeometry";
    };
    const x = size.width - 28;
    for (const y of [size.height / 2, 28, size.height - 28]) {
      if (kind(x, y)) return { x, y };
    }
    throw new Error("the right margin does not show the mat");
  });

const hitAt = (page: Page, at: { x: number; y: number }) =>
  page.evaluate(
    ([x, y]) => {
      const { scene, camera, size, raycaster, pointer } = window.orbeViewer.get();
      raycaster.setFromCamera(pointer.clone().set((x / size.width) * 2 - 1, 1 - (y / size.height) * 2), camera);
      const hit = raycaster.intersectObjects(scene.children, true)[0];
      if (hit === undefined) return null;
      if (hit.object.geometry.type === "PlaneGeometry") return "mat";
      for (let node = hit.object; node !== null; node = node.parent) if (node.userData.orbe) return node.userData.orbe.ref;
      return hit.object.type;
    },
    [at.x, at.y] as const,
  );

const label = (page: Page) =>
  page
    .locator('[data-testid="hover-label"]')
    .innerText({ timeout: 300 })
    .catch(() => null);

async function hoverUntil(page: Page, at: { x: number; y: number }, ref: string) {
  for (let r = 0; r <= 8; r += 1) {
    const ring = r === 0 ? [[0, 0]] : [[r, 0], [-r, 0], [0, r], [0, -r], [r, r], [-r, -r], [r, -r], [-r, r]];
    for (const [dx, dy] of ring) {
      await page.mouse.move(at.x + dx, at.y + dy);
      await page.waitForTimeout(40);
      // A part a hand can touch says so first, then its ref.
      if ((await label(page))?.split("\n").includes(ref) === true) return { x: at.x + dx, y: at.y + dy };
    }
  }
  return null;
}

async function click(page: Page, at: { x: number; y: number }) {
  await page.mouse.move(at.x, at.y);
  await page.mouse.down();
  await page.waitForTimeout(80);
  await page.mouse.up();
  await page.waitForTimeout(80);
}

const touch = (cdp: CDPSession, type: string, points: { x: number; y: number; id: number }[]) =>
  cdp.send("Input.dispatchTouchEvent", { type, touchPoints: points.map(({ x, y, id }) => ({ x, y, id })) });

/** Points the camera at `ref`'s `node` from `distance` mm, and waits until the page draws it. A
 * point projects through the camera's matrices, which only a drawn frame refreshes. */
async function lookAt(page: Page, ref: string, node: string, distance: number) {
  await page.evaluate(
    ([ref, node, distance]) => {
      const { scene, camera, controls } = window.orbeViewer.get();
      const target = scene.getObjectByName(ref).getObjectByName(node).getWorldPosition(camera.position.clone());
      const offset = camera.position.clone().sub(controls.target).setLength(distance);
      controls.target.copy(target);
      camera.position.copy(target).add(offset);
      controls.update();
      camera.updateMatrixWorld();
    },
    [ref, node, distance] as const,
  );
  await twoFrames(page);
}

async function downOn(page: Page, ref: string, rest: number[]) {
  await play(page);
  const node = SWITCH[ref];
  if (node === undefined) throw new Error(`no switch node for ${ref}`);
  const at = await pointOn(page, ref, node);
  await page.mouse.move(at.x, at.y);
  await page.mouse.down();
  await waitHeld(page, ref, rest, true);
  return at;
}

const LEDS = ["@led1", "@nano.led_l", "@nano.led_pwr", "@nano.led_tx", "@nano.led_rx"] as const;

function intensities(page: Page): Promise<Record<string, number>> {
  return page.evaluate((refs) => {
    const scene = window.orbeViewer.get().scene;
    const out: Record<string, number> = {};
    for (const ref of refs) {
      const material = scene.getObjectByName(ref)?.getObjectByName("body")?.material;
      const emissive = material?.emissive;
      const lit = emissive?.r > 0 || emissive?.g > 0 || emissive?.b > 0;
      if (lit && typeof material?.emissiveIntensity === "number") out[ref] = material.emissiveIntensity;
    }
    return out;
  }, LEDS);
}

/** Pixels the bloom pass, or the hover outline, changes. `hide` true covers every glowing body
 * and the clear lens over it, so a bloom difference is something other than an LED blooming.
 * `"full"` covers only a body at intensity 1 or more, so a dimmer LED is still drawn. The
 * read is the composited frame, because a metal highlight may pass luminance 1 and still must
 * not bloom. */
function effectDelta(page: Page, hide: boolean | "full", effect: "bloom" | "outline" = "bloom"): Promise<{ pixels: number; max: number; leds: Record<string, number> }> {
  return page.evaluate(async ([hide, effect]) => {
    const state = () => window.orbeViewer.get();
    // The first bloom, or every outline: the hovered part's and the selected part's.
    const findEffects = (scene: any) => {
      const found: any[] = [];
      const walk = (node: any) => {
        if (node === undefined || node === null) return;
        const object = node.object;
        const bloom = object?.luminanceMaterial !== undefined && typeof object.intensity === "number";
        const outline = object?.visibleEdgeColor !== undefined && object?.blendMode?.opacity !== undefined;
        if (effect === "bloom" ? bloom && found.length === 0 : outline) found.push(object);
        for (const child of node.children ?? []) walk(child);
      };
      walk(scene.__r3f);
      if (found.length === 0) throw new Error(`no ${effect} effect`);
      return found;
    };
    const frame = () =>
      new Promise<Uint8Array>((resolve, reject) => {
        const live = state();
        const subscribe = live.internal?.subscribe;
        if (typeof subscribe !== "function") {
          reject(new Error(`no frame subscribe, keys ${Object.keys(live.internal ?? {}).join(",")}`));
          return;
        }
        const ref = {
          current: () => {
            try {
              stop();
              const { gl } = state();
              const context = gl.getContext();
              const width = gl.domElement.width;
              const height = gl.domElement.height;
              context.bindFramebuffer(context.FRAMEBUFFER, null);
              const pixels = new Uint8Array(width * height * 4);
              context.readPixels(0, 0, width, height, context.RGBA, context.UNSIGNED_BYTE, pixels);
              resolve(pixels);
            } catch (error) {
              reject(error instanceof Error ? error : new Error(String(error)));
            }
          },
        };
        const stop = subscribe(ref, 2, { getState: state });
        const timer = setTimeout(() => reject(new Error(`frame did not render, subscribers ${live.internal.subscribers?.length}`)), 2000);
        const finish = ref.current;
        ref.current = () => {
          clearTimeout(timer);
          finish();
        };
        // The page draws only on a change, and what this test changed is not the page's.
        live.invalidate();
      });
    const glowing = (material: any, minimum: number) => {
      const intensity = material?.emissiveIntensity ?? 0;
      const lit = minimum === 0 ? intensity > 0 : intensity >= minimum;
      return lit && (material?.emissive?.r > 0 || material?.emissive?.g > 0 || material?.emissive?.b > 0);
    };
    const hideLeds = (scene: any, minimum: number) => {
      const hidden: { visible: boolean }[] = [];
      const groups = new Set<any>();
      scene.traverse((object: any) => {
        if (!object.isMesh) return;
        const materials = Array.isArray(object.material) ? object.material : [object.material];
        if (materials.some((material: any) => glowing(material, minimum)) && object.parent !== undefined) groups.add(object.parent);
      });
      for (const group of groups) {
        group.traverse((node: any) => {
          if (!node.isMesh) return;
          const materials = Array.isArray(node.material) ? node.material : [node.material];
          const glow = materials.some((material: any) => glowing(material, minimum));
          const clear = materials.some((material: any) => material?.transparent || material?.opacity < 1);
          if (glow || clear) {
            hidden.push(node);
            node.visible = false;
          }
        });
      }
      return hidden;
    };
    const { scene } = state();
    const hidden = hide === false ? [] : hideLeds(scene, hide === "full" ? 1 : 0);
    const strengths = findEffects(scene).map((found) => (effect === "bloom" ? found : found.blendMode.opacity));
    const key = effect === "bloom" ? "intensity" : "value";
    const before = strengths.map((strength) => strength[key]);
    try {
      const on = await frame();
      for (const strength of strengths) strength[key] = 0;
      const off = await frame();
      let energy = 0;
      let pixels = 0;
      let max = 0;
      for (let i = 0; i < on.length; i += 4) {
        energy += on[i]! + on[i + 1]! + on[i + 2]!;
        const delta = Math.max(Math.abs(on[i]! - off[i]!), Math.abs(on[i + 1]! - off[i + 1]!), Math.abs(on[i + 2]! - off[i + 2]!));
        if (delta > max) max = delta;
        if (delta > 1) pixels += 1;
      }
      if (energy === 0) throw new Error("the composited frame read back blank");
      const { camera, gl } = state();
      const width = gl.domElement.width;
      const height = gl.domElement.height;
      const leds: Record<string, number> = {};
      for (const ref of ["@led1", "@nano.led_l", "@nano.led_pwr"]) {
        const group = scene.getObjectByName(ref);
        let body: any;
        group?.traverse((node: any) => {
          const materials = Array.isArray(node.material) ? node.material : [node.material];
          if (node.isMesh && materials.some((material: any) => material?.emissive !== undefined && material.emissiveIntensity > 0)) body = node;
        });
        if (body === undefined) continue;
        body.geometry.boundingBox ?? body.geometry.computeBoundingBox();
        const centre = body.geometry.boundingBox.getCenter(body.position.clone()).applyMatrix4(body.matrixWorld).project(camera);
        const cx = Math.round(((centre.x + 1) / 2) * width);
        const cy = Math.round(((centre.y + 1) / 2) * height);
        let peak = 0;
        for (let y = Math.max(0, cy - 6); y <= Math.min(height - 1, cy + 6); y += 1) {
          for (let x = Math.max(0, cx - 6); x <= Math.min(width - 1, cx + 6); x += 1) {
            const i = (y * width + x) * 4;
            peak = Math.max(peak, Math.abs(on[i]! - off[i]!), Math.abs(on[i + 1]! - off[i + 1]!), Math.abs(on[i + 2]! - off[i + 2]!));
          }
        }
        leds[ref] = peak;
      }
      return { pixels, max, leds };
    } finally {
      strengths.forEach((strength, k) => {
        strength[key] = before[k];
      });
      for (const node of hidden) node.visible = true;
    }
  }, [hide, effect] as const);
}

const bloomDelta = (page: Page, hide: boolean | "full") => effectDelta(page, hide, "bloom");
const outlineDelta = (page: Page) => effectDelta(page, false, "outline");

/** How many meshes each outline holds: the hovered part's, then the selected part's. */
function outlined(page: Page): Promise<number[]> {
  return page.evaluate(() => {
    const sizes: number[] = [];
    const walk = (node: any) => {
      if (node === undefined || node === null) return;
      if (node.object?.visibleEdgeColor !== undefined) sizes.push(node.object.selection.size);
      for (const child of node.children ?? []) walk(child);
    };
    walk(window.orbeViewer.get().scene.__r3f);
    return sizes;
  });
}

/** The session is paused, damping is off and the marks do not pulse, so two frames differ only by
 * the effect.
 * A click on the page would move the pointer, so the play control is clicked in the page. */
async function withStill<T>(page: Page, read: () => Promise<T>): Promise<T> {
  const playing = (await textOf(page, "state")) === "playing";
  if (playing) {
    await page.evaluate(() => document.querySelector<HTMLButtonElement>('[data-testid="play"]')?.click());
    await waitState(page, "paused");
  }
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.evaluate(() => {
    const controls = window.orbeViewer.get().controls;
    controls.enableDamping = false;
    controls.update();
  });
  try {
    return await read();
  } finally {
    await page.emulateMedia({ reducedMotion: null });
    await page.evaluate(() => {
      window.orbeViewer.get().controls.enableDamping = true;
    });
    if (playing) {
      await page.evaluate(() => document.querySelector<HTMLButtonElement>('[data-testid="play"]')?.click());
      await waitState(page, "playing");
    }
  }
}

function expectNoPixels(page: Page, read: () => Promise<{ pixels: number }>, message: string): Promise<void> {
  return withStill(page, () => expect.poll(read, { message, timeout: 10_000 }).toMatchObject({ pixels: 0 }));
}

async function orbit(page: Page, polarDeg: number, azimuthDeg: number) {
  await page.evaluate(({ polarDeg, azimuthDeg }) => {
    const { camera, controls } = window.orbeViewer.get();
    const target = controls.target;
    const distance = camera.position.distanceTo(target);
    const polar = (polarDeg * Math.PI) / 180;
    const azimuth = (azimuthDeg * Math.PI) / 180;
    camera.position.set(
      target.x + distance * Math.sin(polar) * Math.sin(azimuth),
      target.y + distance * Math.cos(polar),
      target.z + distance * Math.sin(polar) * Math.cos(azimuth),
    );
    camera.up.set(0, 1, 0);
    camera.lookAt(target);
    controls.update();
  }, { polarDeg, azimuthDeg });
  await still(page);
}

const ORBIT_POSES = [
  { name: "23 deg off vertical at 90 deg azimuth", polar: 23, azimuth: 90 },
  { name: "30 deg off vertical at 100 deg azimuth", polar: 30, azimuth: 100 },
];

/** The pointer is up and over the mat, so nothing is hovered. A press captures the pointer,
 * and until it is released a move still hovers the part that was pressed. */
async function restPointer(page: Page) {
  await page.mouse.up();
  const mat = await pointOnMat(page);
  await page.mouse.move(mat.x, mat.y);
  await expect.poll(() => label(page)).toBeNull();
}

/** An LED at intensity 1 or more blooms. One below that does not, which is read with the
 * brighter bodies hidden, because their halo reaches a dimmer LED's window. */
async function expectBloomFollowsCurrent(page: Page, label: string) {
  return withStill(page, async () => {
    const glow = await intensities(page);
    const lit = await bloomDelta(page, false);
    for (const [ref, intensity] of Object.entries(glow)) {
      if (intensity < 1) continue;
      expect(lit.leds[ref] ?? 0, `${label} ${ref} at ${intensity} ${JSON.stringify(lit)}`).toBeGreaterThan(0);
    }
    expect(Object.values(glow).some((intensity) => intensity >= 1), `${label} no LED at full ${JSON.stringify(glow)}`).toBe(true);
    await expect.poll(() => bloomDelta(page, "full"), {
      message: `${label} an LED below its full current bloomed`,
      timeout: 10_000,
    }).toMatchObject({ pixels: 0 });
    return lit;
  });
}

async function holdButton(page: Page, rest: number[]) {
  await downOn(page, "@btn1", rest);
  await page.waitForFunction(
    () => (window.orbeViewer.get().scene.getObjectByName("@led1")?.getObjectByName("body")?.material?.emissiveIntensity ?? 0) >= 1,
    null,
    { timeout: 15_000 },
  );
}

/** How much of the breadboard and the Nano on it, as the camera draws them, every card and the
 * cube cover, as a share of their box, and the box's width in CSS px. */
function boardCover(page: Page) {
  return page.evaluate(() => {
    const { scene, camera, size } = window.orbeViewer.get();
    const rect = document.querySelector("canvas").getBoundingClientRect();
    let x0 = Infinity;
    let y0 = Infinity;
    let x1 = -Infinity;
    let y1 = -Infinity;
    for (const name of ["@bb", "@nano"]) {
      const part = scene.getObjectByName(name);
      let mesh;
      part.traverse((object) => {
        if (object.isMesh && mesh === undefined) mesh = object;
      });
      mesh.geometry.computeBoundingBox();
      // three's Box3, which the page does not export.
      const box = new mesh.geometry.boundingBox.constructor().setFromObject(part);
      for (const x of [box.min.x, box.max.x])
        for (const y of [box.min.y, box.max.y])
          for (const z of [box.min.z, box.max.z]) {
            const at = camera.position.clone().set(x, y, z).project(camera);
            const px = rect.left + ((at.x + 1) / 2) * size.width;
            const py = rect.top + ((1 - at.y) / 2) * size.height;
            x0 = Math.min(x0, px);
            x1 = Math.max(x1, px);
            y0 = Math.min(y0, py);
            y1 = Math.max(y1, py);
          }
    }
    let covered = 0;
    for (const card of document.querySelectorAll("[data-card], [data-corner]")) {
      const c = card.getBoundingClientRect();
      covered += Math.max(0, Math.min(x1, c.right) - Math.max(x0, c.left)) * Math.max(0, Math.min(y1, c.bottom) - Math.max(y0, c.top));
    }
    return { width: x1 - x0, share: covered / ((x1 - x0) * (y1 - y0)) };
  });
}

/** The cards that show, once they hold for ten drawn frames running, so a layout that flips between
 * two ways at one width fails. */
async function steadyCards(page: Page): Promise<string[]> {
  const seen = await page.evaluate(
    () =>
      new Promise<string[]>((resolve) => {
        const all: string[] = [];
        const look = () => {
          all.push([...document.querySelectorAll("[data-card]")].map((card) => card.getAttribute("data-card")).sort().join());
          if (all.length < 20) requestAnimationFrame(look);
          else resolve(all);
        };
        requestAnimationFrame(look);
      }),
  );
  // The first frames may still show the width before; the last ten never change.
  expect(new Set(seen.slice(10)).size).toBe(1);
  return (seen.at(-1) as string).split(",");
}

// Parallel, so CI can shard single tests. A describe that shares one page stays in default
// mode, and that whole describe stays on one shard.
test.describe.configure({ mode: "parallel" });

test.describe("viewer page", () => {
  test.describe.configure({ mode: "parallel" });

  test("the viewer box's touch-action is none, so a finger on it never scrolls the page", async ({ browser, host }) => {
    const { context, page } = await open(browser, host.base);
    await expect(page.getByTestId("viewer")).toHaveCSS("touch-action", "none");
    await context.close();
  });

  test.describe("the mouse on btn1", () => {
    test.describe.configure({ mode: "default" });
    let opened: Awaited<ReturnType<typeof open>>;

    test.beforeAll(async ({ browser, host }) => {
      opened = await open(browser, host.base);
    });

    // Each test ends with btn1 up. A click may have opened a card, which moves the picture.
    test.beforeEach(() => cameraAtRest(opened.page));

    test.afterAll(async () => {
      await opened?.context.close();
    });

    test("the right button alone on btn1 sends nothing", async () => {
      const { page, rest } = opened;
      await play(page);
      const stem = await pointOn(page, "@btn1", "stem");
      await page.mouse.move(stem.x, stem.y);
      await page.mouse.down({ button: "right" });
      await page.mouse.up({ button: "right" });
      await remains(page, "@btn1", rest, false);
      expect(await textOf(page, "state")).toBe("playing");
      expect(await errorsShown(page)).toBeNull();
    });

    test("with the left button held on btn1, the right button going down and up does not release it, and the left up does", async () => {
      const { page, rest } = opened;
      await watchPointer(page);
      await downOn(page, "@btn1", rest);
      await page.mouse.down({ button: "right" });
      await page.mouse.up({ button: "right" });
      await remains(page, "@btn1", rest, true);
      await dispatchPointer(page, "pointerup", { pointerType: "mouse", button: 2, buttons: 1 });
      await remains(page, "@btn1", rest, true);
      await page.mouse.up();
      await waitHeld(page, "@btn1", rest, false);
    });

    test("in a chord on btn1, the left button lifting first releases it while the right is still down", async () => {
      const { page, rest } = opened;
      const stem = await pointOn(page, "@btn1", "stem");
      await page.mouse.move(stem.x, stem.y);
      await downOn(page, "@btn1", rest);
      await page.mouse.down({ button: "right" });
      await page.mouse.up();
      await waitHeld(page, "@btn1", rest, false);
      await page.mouse.up({ button: "right" });
      await remains(page, "@btn1", rest, false);
    });

    test("losing the pointer capture releases btn1 before the up, and the up on the mat sends nothing", async () => {
      const { page, rest } = opened;
      await play(page);
      const stem = await pointOn(page, "@btn1", "stem");
      const mat = await pointOnMat(page);
      await watchPointer(page);
      await page.mouse.move(stem.x, stem.y);
      await page.mouse.down();
      await page.mouse.move(stem.x + 1, stem.y);
      await waitHeld(page, "@btn1", rest, true);
      const lost = await page.evaluate(() => {
        const { controls, gl } = window.orbeViewer.get();
        const canvas = gl.domElement;
        // A drag turns the view, also from a button, which would take the mat from under the up.
        controls.enabled = false;
        const had = canvas.hasPointerCapture(window.lastPointer);
        canvas.releasePointerCapture(window.lastPointer);
        return had;
      });
      await page.mouse.move(mat.x, mat.y, { steps: 5 });
      await waitHeld(page, "@btn1", rest, false);
      await page.mouse.up();
      await remains(page, "@btn1", rest, false);
      expect({ lost, upOn: await hitAt(page, mat) }).toEqual({ lost: true, upOn: "mat" });
      await page.evaluate(() => {
        window.orbeViewer.get().controls.enabled = true;
      });
    });

    test("the window losing focus releases btn1 once", async () => {
      const { page, rest } = opened;
      await downOn(page, "@btn1", rest);
      await page.evaluate(() => window.dispatchEvent(new Event("blur")));
      await waitHeld(page, "@btn1", rest, false);
      await page.mouse.up();
      await remains(page, "@btn1", rest, false);
    });
  });

  test.describe("a finger on the page", () => {
    test.describe.configure({ mode: "default" });
    let opened: Awaited<ReturnType<typeof open>>;

    test.beforeAll(async ({ browser, host }) => {
      opened = await open(browser, host.base, { touch: true });
    });

    // Each test ends with btn1 up. A click may have opened a card, which moves the picture.
    test.beforeEach(() => cameraAtRest(opened.page));

    test.afterAll(async () => {
      await opened?.context.close();
    });

    // First, in the view the page opens with. After the other tests' touches a jumper wire lies one
    // pixel beside the stem's centre, and the second finger would land on it.
    test("a second finger on btn1 while it is held sends no second press, and lifting it does not release the first finger's", async () => {
      const { page, rest, cdp } = opened;
      await play(page);
      const stem = await pointOn(page, "@btn1", "stem");
      const secondFingerOn = await hitAt(page, { x: stem.x + 1, y: stem.y });
      const f1 = { ...stem, id: 1 };
      const f2 = { x: stem.x + 1, y: stem.y, id: 2 };
      await touch(cdp, "touchStart", [f1]);
      await waitHeld(page, "@btn1", rest, true);
      await touch(cdp, "touchStart", [f1, f2]);
      await page.waitForTimeout(120);
      await touch(cdp, "touchEnd", [f2]);
      await remains(page, "@btn1", rest, true);
      await touch(cdp, "touchEnd", [f1]);
      await waitHeld(page, "@btn1", rest, false);
      expect(secondFingerOn).toBe("@btn1");
      expect(await errorsShown(page)).toBeNull();
    });

    test("a finger moving while it holds btn1 keeps the press, and its lift releases it", async () => {
      const { page, rest, cdp } = opened;
      await play(page);
      const stem = await pointOn(page, "@btn1", "stem");
      await touch(cdp, "touchStart", [{ ...stem, id: 1 }]);
      await waitHeld(page, "@btn1", rest, true);
      for (let step = 1; step <= 5; step += 1) {
        await touch(cdp, "touchMove", [{ x: stem.x + 3 * step, y: stem.y + 2 * step, id: 1 }]);
        await page.waitForTimeout(40);
      }
      await remains(page, "@btn1", rest, true);
      await touch(cdp, "touchEnd", []);
      await waitHeld(page, "@btn1", rest, false);
    });

    test("a pointercancel on btn1's pointer releases it while the canvas still has the capture, and the lift sends nothing", async () => {
      const { page, rest, cdp } = opened;
      await play(page);
      const stem = await pointOn(page, "@btn1", "stem");
      await watchPointer(page);
      await touch(cdp, "touchStart", [{ ...stem, id: 1 }]);
      await waitHeld(page, "@btn1", rest, true);
      const capture = await dispatchPointer(page, "pointercancel", { pointerType: "touch" });
      await waitHeld(page, "@btn1", rest, false);
      await touch(cdp, "touchEnd", []);
      await remains(page, "@btn1", rest, false);
      expect(capture.before && capture.after).toBe(true);
    });

    test("one finger turns the build over the floor and on under it, and the house brings the first view back", async () => {
      const { page, cdp } = opened;
      // The finger that slid on the held button turned the view.
      await page.keyboard.press("f");
      const before = await rested(page);
      await expect(page.getByTestId("turn-home")).toHaveCSS("opacity", "0");
      const mat = await pointOnMat(page);
      const pull = async (dy: number) => {
        await touch(cdp, "touchStart", [{ ...mat, id: 1 }]);
        for (let step = 1; step <= 10; step += 1) {
          await touch(cdp, "touchMove", [{ x: mat.x, y: mat.y + (dy * step) / 10, id: 1 }]);
          await page.waitForTimeout(16);
        }
        await touch(cdp, "touchEnd", []);
        return rested(page);
      };
      const under = await pull(-260);
      expect(above(under), JSON.stringify({ before, under })).toBeLessThan(-0.2);
      await shot(page, "under");
      await page.getByTestId("turn-home").tap();
      const back = await rested(page);
      expect(Math.max(...lookFrom(back).map((value, i) => Math.abs(value - lookFrom(before)[i])))).toBeLessThan(1e-2);
      await expect(page.getByTestId("turn-home")).toHaveCSS("opacity", "0");
    });
  });

  test("a keypad has one mark before any press, a key held in the list is the key the sketch reads, and a short page says the list goes on", async ({ browser, host }) => {
    const context = await browser.newContext({ viewport: VIEW });
    try {
      await startCards(context, []);
      const page = await context.newPage();
      await page.goto(`${host.base}/?block=nano-keypad`);
      const lit = () => page.evaluate(() => window.orbeViewer?.get().scene.getObjectByName("marks")?.children.filter((mark: any) => mark.visible).map((mark: any) => mark.name));
      await expect.poll(lit, { timeout: 60_000 }).toEqual(["mark:@pad"]);
      await play(page);
      await openCard(page, "serial");
      await expect(page.getByTestId("serial")).toContainText("ready", { timeout: 60_000 });
      await openInputs(page);
      const key = await page.getByRole("button", { name: "Press pad.k2" }).boundingBox();
      if (key === null) throw new Error("the key has no box");
      await page.mouse.move(key.x + key.width / 2, key.y + key.height / 2);
      await page.mouse.down();
      await expect(page.getByTestId("serial")).toContainText("2", { timeout: 60_000 });
      await page.mouse.up();
      // On a short page the list goes on below, says so, and stops once its end is there.
      const below = page.getByTestId("inputs-more");
      await expect(below).toHaveCount(0);
      await page.setViewportSize({ width: 640, height: 360 });
      await expect(below).toBeVisible();
      await page.getByTestId("inputs").evaluate((list) => list.parentElement?.scrollTo(0, list.scrollHeight));
      await expect(below).toHaveCount(0);
    } finally {
      await context.close();
    }
  });

  test("on a phone, a full Serial leaves all of a keypad in view and shows its newest line", async ({ browser, host }) => {
    const context = await browser.newContext({ viewport: { width: 416, height: 572 }, hasTouch: true, isMobile: true });
    try {
      await startCards(context, ["inputs", "serial"]);
      const page = await context.newPage();
      await page.goto(`${host.base}/?block=nano-keypad`);
      await expect(page.getByTestId("play")).toBeVisible({ timeout: 60_000 });
      await play(page);
      const text = page.getByTestId("serial").locator("pre");
      await expect(text).toContainText("ready", { timeout: 60_000 });
      const inputs = page.locator("[data-card=inputs]");
      const before = await inputs.boundingBox();
      const cdp = await context.newCDPSession(page);
      const pressed = ["1", "5", "9", "2", "6"];
      const times: string[] = [];
      const note = async (what: string) => times.push(`${what} by ${Math.round(performance.now())} ms, simulated ${await textOf(page, "time")}`);
      for (const [k, name] of pressed.entries()) {
        const key = await page.getByRole("button", { name: `Press pad.k${name}`, exact: true }).boundingBox();
        if (key === null) throw new Error("the key has no box");
        await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [{ x: key.x + key.width / 2, y: key.y + key.height / 2 }] });
        await note(`${name} down`);
        await expect(text, times.join("\n")).toContainText(new RegExp(pressed.slice(0, k + 1).map((each) => `key=${each}`).join("\\s+")), { timeout: 60_000 });
        await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
        await note(`${name} up`);
        await page.waitForTimeout(150);
      }
      const keys = inputs.getByRole("button", { name: /^Press pad\./ });
      await expect(keys).toHaveCount(16);
      for (const key of await keys.all()) await expect(key).toBeInViewport({ ratio: 1 });
      expect(await inputs.boundingBox()).toEqual(before);
      // It holds more than it shows, and stands at its end.
      const { over, left, shows } = await text.evaluate((node) => ({ over: node.scrollHeight - node.clientHeight, left: node.scrollHeight - node.clientHeight - node.scrollTop, shows: node.clientHeight }));
      expect(over).toBeGreaterThan(0);
      expect(left).toBeLessThan(2);
      expect(shows).toBeGreaterThanOrEqual(20);
    } finally {
      await context.close();
    }
  });

  test("on a phone, all 21 keys of an infrared remote show at once", async ({ browser, host }) => {
    for (const width of [416, 360, 430]) {
      const context = await browser.newContext({ viewport: { width, height: 572 }, hasTouch: true, isMobile: true });
      try {
        await startCards(context, ["inputs"]);
        const page = await context.newPage();
        await page.goto(`${host.base}/?block=nano-remote-lamp`);
        await expect(page.getByTestId("play")).toBeVisible({ timeout: 60_000 });
        const inputs = page.locator("[data-card=inputs]");
        const keys = inputs.getByRole("button", { name: /^Press remote\./ });
        await expect(keys).toHaveCount(21);
        for (const key of await keys.all()) {
          await expect(key).toBeInViewport({ ratio: 1 });
          const box = await key.boundingBox();
          expect(box).not.toBeNull();
          expect(box!.height).toBeGreaterThanOrEqual(32);
        }
        await expect(page.getByTestId("inputs-more")).toHaveCount(0);
      } finally {
        await context.close();
      }
    }
  });

  test("on a busy phone, a tap whose click comes late is one press, and the next key is read", async ({ browser, host }) => {
    const context = await browser.newContext({ viewport: { width: 416, height: 572 }, hasTouch: true, isMobile: true });
    try {
      await startCards(context, ["inputs", "serial"]);
      // The browser makes the click as the finger lifts, and this page gets it only after 200 ms.
      await context.addInitScript(() => {
        window.addEventListener(
          "click",
          (event) => {
            if (!event.isTrusted || !(event.target as Element).closest("[data-testid=hold-to-press]")) return;
            event.stopPropagation();
            const { target, detail, timeStamp } = event;
            const late = new PointerEvent("click", { bubbles: true, cancelable: true, detail });
            Object.defineProperty(late, "timeStamp", { value: timeStamp });
            setTimeout(() => target?.dispatchEvent(late), 200);
          },
          { capture: true }
        );
      });
      const page = await context.newPage();
      await page.goto(`${host.base}/?block=nano-keypad`);
      await expect(page.getByTestId("play")).toBeVisible({ timeout: 60_000 });
      await play(page);
      const text = page.getByTestId("serial").locator("pre");
      await expect(text).toContainText("ready", { timeout: 60_000 });
      const cdp = await context.newCDPSession(page);
      await cdp.send("Emulation.setCPUThrottlingRate", { rate: 4 });
      let read = "ready";
      for (const name of ["5", "9"]) {
        const key = await page.getByRole("button", { name: `Press pad.k${name}`, exact: true }).boundingBox();
        if (key === null) throw new Error("the key has no box");
        await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [{ x: key.x + key.width / 2, y: key.y + key.height / 2 }] });
        read += ` key=${name}`;
        await expect(text).toHaveText(read, { timeout: 30_000 });
        await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
        // Past the late click, and past the hold it would start.
        await page.waitForTimeout(400);
      }
      await expect(text).toHaveText(read);
    } finally {
      await context.close();
    }
  });

  test.describe("clicks that send nothing, and reset", () => {
    test.describe.configure({ mode: "default" });
    let context: BrowserContext;
    let board: { x: number; y: number } | null = null;
    let matHit: string | null = null;
    let btnMoved = true;
    let resetHeld = false;
    let resetReleased = true;
    let partTitle: string | null = null;

    test.beforeAll(async ({ browser, host }) => {
      const opened = await open(browser, host.base);
      context = opened.context;
      const { page, rest } = opened;
      await play(page);
      board = await hoverUntil(page, await pointAt(page, "@nano", [3, -6, 4.2]), "@nano");
      if (board !== null) await click(page, board);
      // A click on a part selects it: the Part card reads it, and the picture moves beside it.
      partTitle = await page.locator('[data-card="part"] header').textContent({ timeout: 10_000 });
      await viewSettled(page);
      const mat = await pointOnMat(page);
      matHit = await hitAt(page, mat);
      await click(page, mat);
      await remains(page, "@btn1", rest, false);
      btnMoved = shifted(rest, await pose(page, "@btn1"));
      const resetRest = await pose(page, "@nano.sw_reset");
      const reset = await hoverUntil(page, await pointOn(page, "@nano.sw_reset", "button"), "@nano.sw_reset");
      if (reset === null) throw new Error("the Nano's reset button is not under the pointer");
      await page.mouse.move(reset.x, reset.y);
      await page.mouse.down();
      await waitHeld(page, "@nano.sw_reset", resetRest, true);
      resetHeld = true;
      await page.mouse.up();
      await waitHeld(page, "@nano.sw_reset", resetRest, false);
      resetReleased = shifted(resetRest, await pose(page, "@nano.sw_reset"));
      expect(await errorsShown(page)).toBeNull();
      expect(await textOf(page, "state")).toBe("playing");
    });

    test.afterAll(async () => {
      await context?.close();
    });

    test("clicks on the Nano's board and on the mat send nothing, and the board's click selects @nano", () => {
      expect({ board: board !== null, matHit, btnMoved, partTitle: partTitle?.includes("@nano") }).toEqual({
        board: true,
        matHit: "mat",
        btnMoved: false,
        partTitle: true,
      });
    });

    test("a click on the Nano's reset button presses and releases @nano.sw_reset", () => {
      expect({ resetHeld, resetReleased }).toEqual({ resetHeld: true, resetReleased: false });
    });
  });

  test("T looks straight down with +X to the right and -Z up the screen, zooms and pans there, and T goes back", async ({ browser, host }) => {
    const { context, page } = await open(browser, host.base);
    try {
      const before = await rested(page);
      // The first frame comes at the moment of the press, so it moves nothing, and the swing goes on.
      await page.evaluate(
        () =>
          new Promise<void>((resolve) => {
            const at = performance.now();
            performance.now = () => at;
            window.dispatchEvent(new KeyboardEvent("keydown", { key: "t" }));
            let frames = 0;
            const look = () => {
              frames += 1;
              if (frames < 4) return requestAnimationFrame(look);
              delete (performance as { now?: () => number }).now;
              resolve();
            };
            requestAnimationFrame(look);
          }),
      );
      expect(above(await rested(page)), "straight over the build").toBeGreaterThan(0.999);
      await shot(page, "top");
      const axes = await page.evaluate(() => {
        const { camera } = window.orbeViewer.get();
        const column = (i: number) => camera.matrixWorld.elements.slice(i * 4, i * 4 + 3).map((v: number) => +v.toFixed(3));
        return { right: column(0), screenUp: column(1) };
      });
      expect(near(axes.right, [1, 0, 0]) && near(axes.screenUp, [0, 0, -1]), JSON.stringify(axes)).toBe(true);
      await goTop(page, false);
      const back = await rested(page);
      expect(Math.max(...back.position.map((value, i) => Math.abs(value - before.position[i])))).toBeLessThan(1e-2);
      await goTop(page, true);
      const mat = await pointOnMat(page);
      await page.mouse.move(mat.x, mat.y);
      const whole = await rested(page);
      await page.mouse.down({ button: "right" });
      await page.mouse.move(mat.x - 120, mat.y, { steps: 10 });
      await page.mouse.up({ button: "right" });
      const panned = await rested(page);
      expect(panned.target[0] - whole.target[0]).toBeGreaterThan(5);
      expect(Math.abs(panned.target[2] - whole.target[2])).toBeLessThan(0.5);
      await page.mouse.wheel(0, -400);
      await expect.poll(async () => Math.hypot(...lookFrom(await rested(page)))).toBeLessThan(Math.hypot(...lookFrom(panned)) / 1.05);
    } finally {
      await context.close();
    }
  });

  test.describe("hover reasons", () => {
    test.describe.configure({ mode: "default" });
    let context: BrowserContext;
    let page: Page;

    test.beforeAll(async ({ browser, host }) => {
      const opened = await open(browser, host.base, { openHeader: true });
      context = opened.context;
      page = opened.page;
    });

    test.afterAll(async () => {
      await context?.close();
    });

    test("hover on a not-simulated pin shows its reason", async () => {
      // The plastic is one mesh, so its middle is pin 2, which the viewer finds by where it is.
      await lookAt(page, "@header", "housing", 45);
      const pin = await hoverUntil(page, await pointOn(page, "@header", "housing"), "@header.2");
      const text = await label(page);
      expect({ pin: pin !== null, text }).toEqual({
        pin: true,
        text: "@header.2\nnot simulated: Nothing in the circuit is wired to it.",
      });
      await shot(page, "hover-header");
    });

    test("hover on a not-simulated part shows its reason", async () => {
      await lookAt(page, "@nano.led_tx", "body", 45);
      const led = await hoverUntil(page, await pointOn(page, "@nano.led_tx", "body"), "@nano.led_tx");
      const text = await label(page);
      expect({ led: led !== null, text }).toEqual({
        led: true,
        text: "@nano.led_tx\nnot simulated: The real CH340G blinks it with USB serial traffic, and the simulated CH340G drives only TXD and DTR.",
      });
    });
  });

  test("each 0603 LED takes its colour's tint, and the lit power LED glows in the red tint", async ({ browser, host }) => {
    const { context, page } = await open(browser, host.base);
    try {
      const colours = await page.evaluate(() => {
        const { scene } = window.orbeViewer.get();
        const material = (ref: string) => scene.getObjectByName(ref).getObjectByName("body").material;
        const ratio = (colour: { r: number; g: number; b: number }) => [colour.g / colour.r, colour.b / colour.r].map((v: number) => +v.toFixed(3));
        return {
          led_tx: `#${material("@nano.led_tx").color.getHexString()}`,
          led_rx: `#${material("@nano.led_rx").color.getHexString()}`,
          led_pwr: ratio(material("@nano.led_pwr").emissive),
          red: ratio(material("@nano.led_rx").color),
        };
      });
      expect(
        colours.led_tx === "#c5d6b0" && colours.led_rx === "#e0b0a4" && near(colours.led_pwr, colours.red),
        JSON.stringify(colours),
      ).toBe(true);
    } finally {
      await context.close();
    }
  });

  test(`only an LED at or above its full current blooms, from the side and from the top`, async ({ browser, host }) => {
    const { context, page, rest } = await open(browser, host.base);
    try {
      await stageTheme(page, "dark");
      await restPointer(page);
      await expectNoPixels(page, () => outlineDelta(page), `nothing hovered, yet the outline drew`);
      await holdButton(page, rest);
      await still(page);
      const lit = await expectBloomFollowsCurrent(page, "dark");
      expect(Object.keys(lit.leds).sort(), `lit LEDs ${JSON.stringify(lit)}`).toEqual(["@led1", "@nano.led_l", "@nano.led_pwr"]);
      for (const pose of ORBIT_POSES) {
        await orbit(page, pose.polar, pose.azimuth);
        await expectNoPixels(page, () => bloomDelta(page, true), `${pose.name}`);
      }
      await goTop(page, true);
      await expectNoPixels(page, () => bloomDelta(page, true), `from the top`);
      await page.mouse.up();
      await waitHeld(page, "@btn1", rest, false);
      await page.waitForFunction(
        () => (window.orbeViewer.get().scene.getObjectByName("@led1")?.getObjectByName("body")?.material?.emissiveIntensity ?? 1) < 1,
        null,
        { timeout: 15_000 },
      );
      const dark = await intensities(page);
      expect(Object.values(dark).every((intensity) => intensity < 1), `${JSON.stringify(dark)}`).toBe(true);
      await expectNoPixels(page, () => bloomDelta(page, false), `from the top, the button released`);
      await goTop(page, false);
      await expectNoPixels(page, () => bloomDelta(page, false), `3D, button released`);
    } finally {
      await context.close();
    }
  });

  test("hovering the Nano outlines it, a held button outlines nothing it moves over, and its lit LED still blooms", async ({ browser, host }) => {
    const { context, page, rest } = await open(browser, host.base);
    try {
      await stageTheme(page, "dark");
      const nano = await pointAt(page, "@nano", [3, -6, 4.2]);
      expect(await hoverUntil(page, nano, "@nano")).not.toBeNull();
      const hovered = await outlineDelta(page);
      expect(hovered.pixels > 0, `the hovered Nano has no outline ${JSON.stringify(hovered)}`).toBe(true);

      // A press is not a hover, and a move with the button down highlights nothing it crosses.
      await holdButton(page, rest);
      await still(page);
      const before = await expectBloomFollowsCurrent(page, "before the move");
      await page.mouse.move(nano.x, nano.y, { steps: 4 });
      await still(page);
      expect(await label(page)).toBeNull();
      // The lit LED changes frame to frame, so this reads what each outline holds, not pixels.
      expect(await outlined(page)).toEqual([0, 0]);
      const after = await bloomDelta(page, false);
      const led = before.leds["@led1"] ?? 0;
      expect(led, `the button's LED did not bloom ${JSON.stringify(before)}`).toBeGreaterThan(0);
      expect(after.leds["@led1"], `@led1's bloom after the move ${JSON.stringify(after)}`).toBeGreaterThan(0);

      await page.mouse.up();
      await orbit(page, 23, 90);
      expect(await hoverUntil(page, await pointAt(page, "@nano", [3, -6, 4.2]), "@nano")).not.toBeNull();
      await still(page);
      await expectNoPixels(page, () => bloomDelta(page, true), "with the Nano hovered, something other than an LED bloomed");
      await restPointer(page);
      await expectNoPixels(page, () => outlineDelta(page), "the outline stayed after the pointer left");
    } finally {
      await context.close();
    }
  });

  test("a live resize from 1440 to 700 px with Inputs, Serial and the cube on keeps both cards, covers no board and lands where a fresh load does", async ({ browser, host }) => {
    const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    await startCards(context, ["inputs", "serial"]);
    await context.addCookies([{ name: "orbe-viewer-cube", value: "on", url: host.base }]);
    const page = await context.newPage();
    try {
      await page.goto(`${host.base}/`);
      await page.waitForFunction(() => window.orbeViewer?.get().scene.getObjectByName("@bb") !== undefined, null, { timeout: 120_000 });
      await waitState(page, "paused");
      await expect(page.getByTestId("turn-cube")).toBeVisible();
      await viewSettled(page);
      expect((await boardCover(page)).share).toBeLessThan(0.02);
      // The window narrows a step at a time, as a drag on its edge does, to a phone's width and back.
      for (const width of [1100, 1000, 700, 600, 599, 600, 700]) {
        await page.setViewportSize({ width, height: 768 });
        expect(await steadyCards(page), `${width} px`).toEqual(["inputs", "serial"]);
        const [inputs, serial] = await Promise.all(["inputs", "serial"].map((card) => page.locator(`[data-card=${card}]`).boundingBox()));
        if (inputs === null || serial === null) throw new Error("a card has no box");
        expect(serial.x + serial.width <= inputs.x || serial.y + serial.height <= inputs.y, `${width} px: ${JSON.stringify({ inputs, serial })}`).toBe(true);
      }
      await viewSettled(page);
      const live = await boardCover(page);
      await shot(page, "narrow-700-live-resize");
      // A fresh load at the same size, for the same numbers.
      await page.reload();
      await page.waitForFunction(() => window.orbeViewer?.get().scene.getObjectByName("@bb") !== undefined, null, { timeout: 120_000 });
      await waitState(page, "paused");
      await viewSettled(page);
      const fresh = await boardCover(page);
      console.log(`board covered after a live resize to 700 x 768: ${(live.share * 100).toFixed(2)} %, ${live.width.toFixed(0)} px wide; after a fresh load: ${(fresh.share * 100).toFixed(2)} %, ${fresh.width.toFixed(0)} px wide`);
      expect(live.share).toBeLessThan(0.02);
      expect(live.width).toBeGreaterThan(200);
      expect(Math.abs(live.width - fresh.width)).toBeLessThan(fresh.width * 0.1);
    } finally {
      await context.close();
    }
  });

  test("More's menu is whole at each width and text size, with Only the circuit on and off", async ({ browser, host }) => {
    const { context, page, cdp } = await open(browser, host.base);
    try {
      for (const standard of [16, 24]) {
        await cdp.send("Page.setFontSizes", { fontSizes: { standard } });
        for (const width of [320, 390, 620]) {
          await page.setViewportSize({ width, height: 720 });
          for (const only of [false, true]) {
            await menuFits(page, `${width} px, text ${standard}, Only the circuit ${only ? "on" : "off"}`);
            await page.keyboard.press("h");
          }
        }
      }
    } finally {
      await context.close();
    }
  });

  test("a session that faulted says why with Only the circuit on, and shows no warning and no Play", async ({ browser, host }) => {
    const context = await browser.newContext({ viewport: VIEW });
    await serveFault(context, host.base);
    const page = await context.newPage();
    try {
      await page.goto(`${host.base}/`);
      const fault = page.getByTestId("fault");
      await expect(fault).toContainText("error[", { timeout: 120_000 });
      await expect(page.getByTestId("play")).toBeVisible();
      await page.keyboard.press("h");
      await expect(page.getByTestId("play")).toHaveCount(0);
      await expect(fault).toBeInViewport({ ratio: 1 });
      await expect(page.getByTestId("warnings")).toHaveCount(0);
      await expect(page.locator("[data-testid^=chip-]")).toHaveCount(0);
      await shot(page, "fault-only-the-circuit");
    } finally {
      await context.close();
    }
  });

  test("F pressed as an orbit drag ends swings back to the whole build and holds it there, so a later resize frames it afresh", async ({ browser, host }) => {
    const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    await startCards(context, ["inputs", "serial"]);
    const page = await context.newPage();
    const poseNow = () =>
      page.evaluate(() => {
        const { controls, camera } = window.orbeViewer.get();
        return [...controls.target.toArray(), ...camera.position.toArray(), camera.zoom] as number[];
      });
    try {
      await page.goto(`${host.base}/`);
      await page.waitForFunction(() => window.orbeViewer?.get().scene.getObjectByName("@bb") !== undefined, null, { timeout: 120_000 });
      await waitState(page, "paused");
      await viewSettled(page);
      const framed = await poseNow();
      // A spot on the canvas that no card covers and no part is under, so a drag there orbits.
      const at = await page.evaluate(() => {
        const { scene, camera, size, raycaster, pointer, gl } = window.orbeViewer.get();
        const rect = gl.domElement.getBoundingClientRect();
        for (let fy = 0.15; fy <= 0.85; fy += 0.05) {
          for (let fx = 0.3; fx <= 0.7; fx += 0.05) {
            const x = rect.left + fx * size.width;
            const y = rect.top + fy * size.height;
            if (document.elementFromPoint(x, y) !== gl.domElement) continue;
            raycaster.setFromCamera(pointer.clone().set(fx * 2 - 1, 1 - fy * 2), camera);
            let part = false;
            for (let node = raycaster.intersectObjects(scene.children, true)[0]?.object ?? null; node !== null; node = node.parent) part ||= node.userData.orbe !== undefined;
            if (!part) return { x, y };
          }
        }
        throw new Error("no open spot on the canvas to drag from");
      });
      await page.mouse.move(at.x, at.y);
      await page.mouse.down();
      for (let step = 1; step <= 4; step += 1) await page.mouse.move(at.x + step * 60, at.y + step * 15);
      await page.mouse.up();
      await page.keyboard.press("f");
      await rested(page);
      const after = await poseNow();
      const gap = (a: number[], b: number[]) => Math.max(...a.map((value, i) => Math.abs(value - b[i])));
      const drift = gap(after, framed);
      console.log(`after F at the end of an orbit, the camera rests ${drift.toFixed(4)} mm from the framed pose`);
      expect.soft(drift).toBeLessThan(1e-3);
      await viewSettled(page);
      expect((await boardCover(page)).share).toBeLessThan(0.02);
      await page.setViewportSize({ width: 700, height: 768 });
      await viewSettled(page);
      const live = await boardCover(page);
      const resized = await poseNow();
      await page.reload();
      await page.waitForFunction(() => window.orbeViewer?.get().scene.getObjectByName("@bb") !== undefined, null, { timeout: 120_000 });
      await waitState(page, "paused");
      await viewSettled(page);
      const fresh = await boardCover(page);
      const loaded = await poseNow();
      console.log(`after F, then a resize to 700 x 768, the camera stands ${gap(resized, loaded).toFixed(4)} mm from where a fresh load puts it`);
      console.log(`board covered after F, then a resize to 700 x 768: ${(live.share * 100).toFixed(2)} %, ${live.width.toFixed(1)} px wide; after a fresh load: ${(fresh.share * 100).toFixed(2)} %, ${fresh.width.toFixed(1)} px wide`);
      expect(live.share).toBeLessThan(0.02);
      expect(Math.abs(live.width - fresh.width)).toBeLessThan(fresh.width * 0.02);
      expect(gap(resized, loaded)).toBeLessThan(1e-3);
    } finally {
      await context.close();
    }
  });

  test("a paused page nobody touches comes to rest and draws nothing, and draws again for a press and a hover", async ({ browser, host }) => {
    const { context, page } = await open(browser, host.base);
    const drawn = () => page.evaluate(() => window.orbeViewer.get().gl.info.render.frame as number);
    const drawnIn = async (ms: number) => {
      const before = await drawn();
      await page.waitForTimeout(ms);
      return (await drawn()) - before;
    };
    try {
      await openInputs(page);
      // The first button pulses for 10 s. The first frame can take over a second, which is no rest.
      await page.waitForTimeout(10_000);
      await expect.poll(() => drawnIn(2000), { timeout: 60_000 }).toBe(0);
      let before = await drawn();
      await page.getByTestId("hold-to-press").focus();
      await page.keyboard.down("Space");
      await expect.poll(drawn).toBeGreaterThan(before);
      await page.keyboard.up("Space");
      await expect.poll(() => drawnIn(2000), { timeout: 30_000 }).toBe(0);
      before = await drawn();
      const at = await pointOn(page, "@btn1", "stem");
      await page.mouse.move(at.x, at.y);
      await expect.poll(drawn).toBeGreaterThan(before);
    } finally {
      await context.close();
    }
  });

  test("each background changes only what lies under the build, the page comes to rest on it, and the last one picked is there after a reload", async ({ browser, host }) => {
    const { context, page } = await open(browser, host.base);
    try {
      await page.emulateMedia({ reducedMotion: "reduce" });
      expect(await page.evaluate(() => window.orbeViewer.get().scene.background.getHexString())).toBe(BACKS.light.slice(1));
      await page.emulateMedia({ colorScheme: "dark" });
      await expect(page.getByTestId("viewer")).toHaveAttribute("data-theme", "dark");
      const now = () =>
        page.evaluate(() => {
          const { scene, camera, gl } = window.orbeViewer.get();
          const parts: string[] = [];
          for (const name of ["@bb", "@nano", "@led1", "stage-wires"])
            scene.getObjectByName(name).traverse(({ material, matrixWorld }) => parts.push(JSON.stringify([matrixWorld.elements, material?.color, material?.emissiveIntensity])));
          return { kept: JSON.stringify([camera.matrixWorld.elements, camera.projectionMatrix.elements, parts]), programs: gl.info.programs.length };
        });
      const time = await textOf(page, "time");
      const first = await now();
      const drawn = () => page.evaluate(() => window.orbeViewer.get().gl.info.render.frame as number);
      // The floor on the left, under no card.
      const floors = new Set<string>();
      await page.getByTestId("more").click();
      const choices = page.getByTestId("backgrounds").getByRole("button");
      for (let k = await choices.count(); k > 0; k -= 1) {
        await choices.nth(k - 1).click();
        await expect(choices.nth(k - 1)).toHaveAttribute("aria-pressed", "true");
        await expect
          .poll(
            async () => {
              const before = await drawn();
              await page.waitForTimeout(800);
              return (await drawn()) - before;
            },
            { timeout: 30_000 },
          )
          .toBe(0);
        const next = await now();
        expect(next.kept).toBe(first.kept);
        // Another background compiles nothing.
        expect(next.programs).toBe(first.programs);
        floors.add((await page.screenshot({ clip: { x: 0, y: 250, width: 160, height: 160 } })).toString("base64"));
        await shot(page, `background-${k}`);
      }
      expect(floors.size).toBe(await choices.count());
      expect(await textOf(page, "time")).toBe(time);
      await page.getByTestId("background-blueprint").click();
      await page.reload();
      await page.waitForFunction(() => window.orbeViewer?.get().scene.getObjectByName("@bb") !== undefined, null, { timeout: 120_000 });
      expect(await page.evaluate(() => window.orbeViewer.get().scene.background.getHexString())).toBe("0c1c30");
    } finally {
      await context.close();
    }
  });

  test("the last picture is drawn twice, and a change nothing asked a draw for shows at a person's next move", async ({ browser, host }) => {
    const { context, page } = await open(browser, host.base);
    const drawn = () => page.evaluate(() => (window as any).drawnFrames as number);
    const ask = () => page.evaluate(() => window.orbeViewer.get().invalidate());
    /** Waits until `least` frames are drawn since `before`, then until half a second passes with none. */
    const rest = async (before: number, least: number, what?: string) => {
      await expect.poll(async () => (await drawn()) - before, { message: what, timeout: 30_000 }).toBeGreaterThanOrEqual(least);
      for (let last = -1, now = await drawn(); last !== now; now = await drawn()) {
        last = now;
        await page.waitForTimeout(500);
      }
    };
    try {
      await page.emulateMedia({ reducedMotion: "reduce" });
      await page.evaluate(() => {
        const get = window.orbeViewer.get;
        (window as any).drawnFrames = 0;
        get().internal.subscribe({ current: () => ((window as any).drawnFrames += 1) }, 2, { getState: get });
      });
      await ask();
      await rest(0, 2);
      let before = await drawn();
      await ask();
      await rest(before, 2);
      expect((await drawn()) - before).toBe(2);
      before = await drawn();
      await page.evaluate(() => void (window.orbeViewer.get().scene.getObjectByName("@nano").visible = false));
      await page.waitForTimeout(1000);
      expect((await drawn()) - before).toBe(0);
      const moves: [string, () => Promise<unknown>][] = [
        ["a pointer move", () => page.mouse.move(4, 4)],
        ["a press", () => page.mouse.down()],
        ["a lift", () => page.mouse.up()],
        ["the wheel", () => page.mouse.wheel(0, 1)],
        ["a key", () => page.keyboard.press("Shift")],
        ["the window losing focus", () => page.evaluate(() => window.dispatchEvent(new Event("blur")))],
      ];
      for (const [what, move] of moves) {
        before = await drawn();
        await move();
        await rest(before, 2, what);
      }
    } finally {
      await context.close();
    }
  });

  /** A swing or a step takes some 40 frames, and each is drawn by the processor here. */
  const SMALL = { width: 640, height: 480 };
  const around = (pose: Pose) => Math.atan2(lookFrom(pose)[0], lookFrom(pose)[2]);
  const far = (pose: Pose) => Math.hypot(...lookFrom(pose));

  test("the arrows turn the build, + comes closer, Shift and an arrow move it, and the house brings the first view back", async ({ browser, host }) => {
    const { context, page } = await open(browser, host.base);
    const press = async (key: string) => {
      await page.keyboard.press(key);
      return rested(page);
    };
    try {
      await page.setViewportSize(SMALL);
      const home = await rested(page);
      const right = await press("ArrowRight");
      expect(around(right) - around(home)).toBeGreaterThan(0.1);
      const up = await press("ArrowUp");
      expect(above(up)).toBeGreaterThan(above(right) + 0.05);
      const closer = await press("+");
      expect(far(closer) / far(up)).toBeCloseTo(1 / 1.25, 2);
      const moved = await press("Shift+ArrowLeft");
      expect(Math.hypot(...moved.target.map((value, i) => value - closer.target[i]))).toBeGreaterThan(1);
      await page.getByTestId("turn-home").click();
      const back = await rested(page);
      expect(Math.hypot(...back.position.map((value, i) => value - home.position[i]))).toBeLessThan(1e-2);
    } finally {
      await context.close();
    }
  });

  test("More's View cube shows a cube that a press and a drag turn the build with, and the page keeps it", async ({ browser, host }) => {
    const { context, page, logs } = await open(browser, host.base);
    const cube = page.getByTestId("turn-cube");
    try {
      await page.setViewportSize(SMALL);
      await expect(cube).toHaveCount(0);
      await page.getByTestId("more").click();
      await page.getByTestId("view-cube").click();
      await expect(cube).toBeVisible();
      await page.getByTestId("turn-front").click();
      expect(Math.abs(around(await rested(page)))).toBeLessThan(1e-3);
      await expect(page.getByTestId("turn-front")).toHaveAttribute("aria-pressed", "true");
      await expect(page.getByTestId("turn-home")).toHaveCSS("opacity", "1");
      await shot(page, "cube-front");
      const box = await cube.boundingBox();
      if (box === null) throw new Error("the cube has no box");
      await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
      await page.mouse.down();
      await page.mouse.move(box.x + box.width / 2 - 40, box.y + box.height / 2 - 60, { steps: 8 });
      await page.mouse.up();
      const dragged = await rested(page);
      expect(around(dragged)).toBeGreaterThan(0.3);
      expect(above(dragged)).toBeLessThan(-0.05);
      await page.keyboard.press("u");
      expect(above(await rested(page))).toBeLessThan(-0.999);
      await shot(page, "cube-below");

      await page.reload();
      // The page that loads has a menu of its own, which goes with it.
      await page.waitForFunction(() => window.orbeViewer?.get().scene.getObjectByName("@bb") !== undefined, null, { timeout: 120_000 });
      await waitState(page, "paused");
      await expect(cube).toBeVisible();
      await page.getByTestId("more").click();
      await expect(page.getByTestId("view-cube")).toHaveAttribute("aria-pressed", "true");
      await page.getByTestId("view-cube").click();
      await expect(cube).toHaveCount(0);
      expect(logs.filter((line) => /error/i.test(line))).toEqual([]);
    } finally {
      await context.close();
    }
  });

  test("on a phone, the probe's note says tap and covers no control or card, and a probe's label takes its place, opens and goes", async ({ browser, host }) => {
    const context = await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true });
    await startCards(context, ["inputs", "serial"]);
    const page = await context.newPage();
    try {
      await page.goto(`${host.base}/`);
      await page.waitForFunction(() => window.orbeViewer?.get().scene.getObjectByName("@bb") !== undefined, null, { timeout: 120_000 });
      await waitState(page, "paused");
      await page.getByTestId("probe").tap();
      const note = page.getByTestId("probing");
      await expect(note).toContainText("Tap a pin, a hole or a part");
      await expect(note).not.toContainText("Esc");
      const overlaps = await page.evaluate(() => {
        const box = (node: Element) => node.getBoundingClientRect();
        const meets = (a: DOMRect, b: DOMRect) => a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;
        const at = box(document.querySelector('[data-testid="probing"]'));
        const others = [
          ...document.querySelectorAll('[data-testid="bar"], [data-testid="inputs"], [data-card] > header, [data-testid="turn-home"], [aria-label="Panels"]'),
          ...document.querySelectorAll("[data-card] button"),
        ];
        return others.filter((node) => meets(at, box(node))).map((node) => node.getAttribute("aria-label") ?? node.getAttribute("data-testid") ?? node.tagName);
      });
      expect(overlaps).toEqual([]);
      await shot(page, "probing-note");
      await page.getByTestId("probing-end").tap();
      await expect(note).toHaveCount(0);

      await page.getByTestId("probe").tap();
      await viewSettled(page);
      const view = () => page.evaluate(() => JSON.stringify(window.orbeViewer.get().camera.view));
      const before = await view();
      const at = await pointOn(page, "@btn1", "stem");
      await page.touchscreen.tap(at.x, at.y);
      await page.getByTestId("probe-pin").tap();
      await expect(note).toHaveCount(0);
      const label = page.getByTestId("probe-label");
      await expect(label).toContainText("@btn1");
      await label.locator("[aria-expanded]").tap();
      await expect(page.getByTestId("probe-trace")).toBeVisible();
      await label.locator("[aria-expanded]").tap();
      await expect(page.getByTestId("probe-trace")).toHaveCount(0);
      // Nothing moved: the board stands where it stood, and both cards are up.
      expect(await view()).toBe(before);
      expect(await steadyCards(page)).toEqual(["inputs", "serial"]);
      await page.getByRole("button", { name: "Unpin @btn1" }).tap();
      await expect(label).toHaveCount(0);
    } finally {
      await context.close();
    }
  });

  if (rendersDir() !== undefined) {
  }
});
