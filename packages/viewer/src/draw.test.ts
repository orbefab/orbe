import { BoxGeometry, type CylinderGeometry, Group, Mesh, MeshStandardMaterial, type Object3D, Raycaster, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { afterEach, describe, expect, test, vi } from "vitest";
import { disposeDrawn, drawnBoxes, drawScene, fromGltf, hitOn, isPickTarget, SEE_THROUGH_OPACITY, showPrinted, tagOf } from "./draw";
import { poseFrame, wrapAngle } from "./pose";
import type { Built, BuiltInstance, BuiltTurn, FrameMessage, PartData, SceneMessage } from "./protocol";

const GLB_COLOUR = "#123456";

function body(...names: string[]): Group {
  const group = new Group();
  for (const name of names) {
    const mesh = new Mesh(new BoxGeometry(1, 1, 1), new MeshStandardMaterial({ color: GLB_COLOUR }));
    mesh.name = name;
    group.add(mesh);
  }
  return group;
}

function partData(model: string, fields: Partial<PartData> = {}): PartData {
  return { model, anchors: [], leads: {}, labels: {}, view: {}, joints: {}, controls: {}, readings: {}, tints: {}, ...fields };
}

const parts: Record<string, PartData> = {
  resistor: partData("resistor.glb"),
  pixel: partData("pixel.glb"),
  oled: partData("oled.glb"),
  board: partData("board.glb"),
  servo: partData("servo.glb"),
};
const models = new Map<string, Group | Error>([
  ["resistor.glb", body("band1", "band2")],
  ["pixel.glb", body("body", "lens")],
  ["oled.glb", body("pcb", "glass")],
  ["board.glb", body("pcb")],
]);

/** A 4x4 matrix in column order that moves by `at`. */
function moved(x: number, y: number, z: number): number[] {
  return [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, x, y, z, 1];
}

function instance(path: string, part: string, fields: Partial<BuiltInstance> = {}): BuiltInstance {
  return { path, part, matrix: moved(0, 0, 0), pressable: false, ...fields };
}

function scene(instances: BuiltInstance[], built: Partial<Built> = {}, extra: Partial<SceneMessage> = {}): SceneMessage {
  return {
    type: "scene",
    session: "test",
    scene_hash: "test",
    circuit_hash: "test",
    instances: [],
    parts,
    wires: [],
    channels: { pins: [], leds: [], switches: [], pixels: [], horns: [] },
    built: { instances, slides: [], turns: [], wires: [], boxes: [], ...built },
    ...extra,
  };
}

function turn(fields: Partial<BuiltTurn>): BuiltTurn {
  return { owner: 0, instance: 0, node: "shaft", axis: [0, 0, -1], per: 1, zero: 0, channel: 0, horn: false, value: 0, ...fields };
}

function frame(params: readonly number[]): FrameMessage {
  return { type: "frame", seq: 1, t_ps: 0, state: "paused", pins: [], led_a: [], switches: [], pixel_rgb: [], params, diagnostics: 0 };
}

function colourOf(root: Group, ref: string, node: string): string | undefined {
  const mesh = root.getObjectByName(ref)?.getObjectByName(node);
  return mesh instanceof Mesh && mesh.material instanceof MeshStandardMaterial ? `#${mesh.material.color.getHexString()}` : undefined;
}

/** Where `point` of the instance `ref` lands in the scene's part frame, in mm. */
function inScene(root: Group, ref: string, point: readonly [number, number, number]): number[] {
  const group = root.getObjectByName(ref);
  if (group === undefined) throw new Error(`no ${ref}`);
  root.updateMatrixWorld(true);
  return root.worldToLocal(group.localToWorld(new Vector3(...point))).toArray();
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("drawScene", () => {
  test("places each group where the build put it, a child under its parent, all in the part frame", () => {
    const drawn = drawScene(
      scene([instance("nano", "board", { matrix: moved(10, 0, 0) }), instance("nano.r1", "resistor", { matrix: moved(1, 2, 3), on: { instance: 0 } })]),
      models
    );
    expect(drawn.errors).toEqual([]);
    expect(drawn.root.getObjectByName("@nano.r1")?.parent?.name).toBe("@nano");
    expect(inScene(drawn.root, "@nano.r1", [0, 0, 0])).toEqual([11, 2, 3]);
    // The part frame's +Z is the world's +Y.
    const up = drawn.root.getObjectByName("@nano")?.localToWorld(new Vector3(10, 0, 1));
    expect(up?.toArray().map((v) => Math.round(v * 1e9) / 1e9 + 0)).toEqual([20, 1, 0]);
  });

  test("colours the build's nodes on a material of the instance's own", () => {
    const drawn = drawScene(
      scene([
        instance("r1", "resistor", { colours: [{ node: "band1", colour: "#d12b2b" }] }),
        instance("r2", "resistor"),
      ]),
      models
    );
    expect(colourOf(drawn.root, "@r1", "band1")).toBe("#d12b2b");
    expect(colourOf(drawn.root, "@r1", "band2")).toBe(GLB_COLOUR);
    expect(colourOf(drawn.root, "@r2", "band1")).toBe(GLB_COLOUR);
  });

  test("warns each of the build's warnings", () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    drawScene(scene([instance("shunt", "resistor")], { warnings: ["@shunt: no 4-band code for 0.01 ohm"] }), models);
    expect(warn).toHaveBeenCalledTimes(1);
    expect(warn.mock.calls[0]?.[0]).toContain("@shunt");
  });

  test("an instance the build could not draw shows its GLB, with its error on hover", () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const drawn = drawScene(
      scene([instance("r1", "resistor", { error: 'param "resistance" is not a number', pressable: true })], {
        errors: ['@r1: param "resistance" is not a number'],
      }),
      models
    );
    expect(drawn.errors).toEqual(['@r1: param "resistance" is not a number']);
    const group = drawn.root.getObjectByName("@r1");
    expect(group !== undefined && tagOf(group)).toEqual({ ref: "@r1", instance: { pressable: false }, error: 'param "resistance" is not a number' });
    expect(colourOf(drawn.root, "@r1", "band1")).toBe(GLB_COLOUR);
  });

  test("a model the page could not load is an error on each instance that uses it, and the rest still draws", () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const refused = new Map<string, Group | Error>([...models, ["board.glb", new Error("board.glb: bad root")]]);
    const drawn = drawScene(
      scene([instance("nano", "board"), instance("r1", "resistor", { colours: [{ node: "band1", colour: "#d12b2b" }] })]),
      refused
    );
    expect(drawn.errors).toEqual(["@nano: board.glb: bad root"]);
    expect(colourOf(drawn.root, "@r1", "band1")).toBe("#d12b2b");
  });

  test("a node the page's model lacks is an error on that part, which draws as its GLB", () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const drawn = drawScene(
      scene([instance("r1", "resistor", { colours: [{ node: "band1", colour: "#d12b2b" }, { node: "band9", colour: "#d12b2b" }] })]),
      models
    );
    expect(drawn.errors).toEqual(['@r1: resistor: the GLB has no node "band9"']);
    expect(colourOf(drawn.root, "@r1", "band1")).toBe(GLB_COLOUR);
    expect(drawn.materials).toEqual([]);
  });

  test("hover names each lead's nodes, with why it is not simulated, and the instance's own reason", () => {
    const drawn = drawScene(
      scene([
        instance("led", "pixel", {
          why: "No fit yet.",
          leads: [{ nodes: ["body"], ref: "@led.a", why: "Its net reaches no simulated pin." }, { nodes: ["lens"], ref: "@led.b" }],
        }),
      ]),
      models
    );
    const led = drawn.root.getObjectByName("@led");
    expect(led !== undefined && tagOf(led)).toEqual({ ref: "@led", instance: { pressable: false }, why: "No fit yet." });
    const tagged = (name: string) => {
      const node = led?.getObjectByName(name);
      return node === undefined ? undefined : tagOf(node);
    };
    expect(tagged("body")).toEqual({ ref: "@led.a", why: "Its net reaches no simulated pin." });
    expect(tagged("lens")).toEqual({ ref: "@led.b" });
  });

  test("an addressable LED's lens glows by its channel on a material of its own", () => {
    const drawn = drawScene(scene([instance("pixel0", "pixel", { glows: [{ node: "lens", by: { kind: "pixel", channel: 1 } }] })]), models);
    expect(drawn.glows.map((glow) => glow.by)).toEqual([{ kind: "pixel", channel: 1 }]);
    const lens = drawn.root.getObjectByName("@pixel0")?.getObjectByName("lens");
    expect(lens instanceof Mesh && lens.material === drawn.glows[0]?.material).toBe(true);
    expect([drawn.glows[0]?.material.toneMapped, drawn.glows[0]?.material.emissiveIntensity]).toEqual([false, 0]);
  });

  test("a screen's glass maps its top face from the +y edge down and starts dark", () => {
    const drawn = drawScene(scene([instance("oled", "oled", { screens: [{ node: "glass", channel: 0 }] })]), models);
    expect(drawn.errors).toEqual([]);
    expect(drawn.screens.map(({ channel, shown }) => ({ channel, shown }))).toEqual([{ channel: 0, shown: undefined }]);
    const glass = drawn.root.getObjectByName("@oled")?.getObjectByName("glass");
    if (!(glass instanceof Mesh)) throw new Error("no glass mesh");
    expect(glass.material).toBe(drawn.screens[0]?.materials[0]);
    expect(`#${glass.material.color.getHexString()}`).toBe("#000000");
    expect(`#${glass.material.emissive.getHexString()}`).toBe("#000000");
    const position = glass.geometry.getAttribute("position");
    const uv = glass.geometry.getAttribute("uv");
    for (let k = 0; k < position.count; k += 1) {
      expect(uv.getX(k)).toBeCloseTo(position.getX(k) + 0.5);
      expect(uv.getY(k)).toBeCloseTo(0.5 - position.getY(k));
    }
    expect(drawn.screens[0]?.glass).toBe(glass);
    expect(drawn.screens[0]?.touch).toBeUndefined();
    const touched = drawScene(scene([instance("oled", "oled", { screens: [{ node: "glass", channel: 0, touch: "@tp" }] })]), models);
    expect(touched.screens[0]?.touch).toBe("@tp");
  });

  test("a frame's screen light dims the glass, and the image stays until a new one comes", () => {
    const drawn = drawScene(scene([instance("oled", "oled", { screens: [{ node: "glass", channel: 0 }] })]), models);
    const screen = drawn.screens[0];
    if (screen === undefined) throw new Error("no screen");
    const material = screen.materials[0];
    const image = { width: 1, height: 1, rgba: "////fw==", lit: true };
    const live = (light: number[] | undefined) => ({ ...frame([]), ...(light === undefined ? {} : { screen_light: light }) });
    poseFrame(drawn, live([1]), [], [image]);
    const texture = screen.texture;
    const version = texture?.version;
    expect(screen.shown).toBe(image);
    expect(material?.emissiveIntensity).toBe(1);
    poseFrame(drawn, live([0.3]), [], [image]);
    expect(material?.emissiveIntensity).toBe(0.3);
    expect(screen.texture).toBe(texture);
    expect(screen.texture?.version).toBe(version);
    poseFrame(drawn, live([0]), [], [image]);
    expect(material?.emissiveIntensity).toBe(0);
    poseFrame(drawn, live(undefined), [], [image]);
    expect(material?.emissiveIntensity).toBe(1);
    expect(screen.shown).toBe(image);
  });

  test("disposing a drawn scene frees its own materials and screen textures, not the model's", () => {
    const drawn = drawScene(
      scene([
        instance("oled", "oled", { screens: [{ node: "glass", channel: 0 }] }),
        instance("pixel0", "pixel", { glows: [{ node: "lens", by: { kind: "pixel", channel: 0 } }] }),
      ]),
      models
    );
    expect(drawn.errors).toEqual([]);
    poseFrame(drawn, frame([0]), [], [{ width: 1, height: 1, rgba: "////fw==", lit: true }]);
    const freed = new Set<unknown>();
    const watch = (item: { addEventListener(type: "dispose", listener: () => void): void }) => item.addEventListener("dispose", () => freed.add(item));
    const texture = drawn.screens[0]?.texture;
    if (texture === undefined) throw new Error("no screen texture");
    const own = [...(drawn.screens[0]?.materials ?? []), ...drawn.glows.map((glow) => glow.material)];
    expect(own).toHaveLength(2);
    const shared: (MeshStandardMaterial | BoxGeometry)[] = [];
    for (const model of models.values()) {
      if (!(model instanceof Group)) continue;
      model.traverse((object) => {
        if (object instanceof Mesh) shared.push(object.material, object.geometry);
      });
    }
    for (const item of [texture, ...own, ...shared]) watch(item);
    disposeDrawn(drawn);
    expect(freed.has(texture)).toBe(true);
    for (const material of own) expect(freed.has(material)).toBe(true);
    for (const item of shared) expect(freed.has(item)).toBe(false);
  });

  test("a press slides its node by the build's delta while its switch is closed", () => {
    const drawn = drawScene(scene([instance("btn", "board", { pressable: true })], { slides: [{ instance: 0, node: "pcb", delta: [0, 0, -0.5], channel: 0 }] }), models);
    const pcb = drawn.root.getObjectByName("@btn")?.getObjectByName("pcb");
    const btn = drawn.root.getObjectByName("@btn");
    expect(btn !== undefined && tagOf(btn)?.instance).toEqual({ pressable: true });
    poseFrame(drawn, { ...frame([]), switches: [1] }, [], []);
    expect(pcb?.position.toArray()).toEqual([0, 0, -0.5]);
    poseFrame(drawn, { ...frame([]), switches: [0] }, [], []);
    expect(pcb?.position.toArray()).toEqual([0, 0, 0]);
  });
});

/** A GLB with one triangle, whose one root carries `turn`, glTF's own unless given, and, with
 * `rootHasMesh`, the triangle too. */
function glb(rootHasMesh: boolean, turn = [-Math.SQRT1_2, 0, 0, Math.SQRT1_2]): ArrayBuffer {
  const positions = new Uint8Array(new Float32Array([0, 0, 0, 1, 0, 0, 0, 1, 0]).buffer);
  const root = rootHasMesh ? { rotation: turn, mesh: 0, children: [1] } : { rotation: turn, children: [1] };
  const json = JSON.stringify({
    asset: { version: "2.0" },
    scene: 0,
    scenes: [{ nodes: [0] }],
    nodes: [root, { name: "body", mesh: 0 }],
    meshes: [{ primitives: [{ attributes: { POSITION: 0 } }] }],
    accessors: [{ bufferView: 0, componentType: 5126, count: 3, type: "VEC3", min: [0, 0, 0], max: [1, 1, 0] }],
    bufferViews: [{ buffer: 0, byteLength: positions.length }],
    buffers: [{ byteLength: positions.length }],
  });
  const text = new TextEncoder().encode(json.padEnd(Math.ceil(json.length / 4) * 4, " "));
  const length = 12 + 8 + text.length + 8 + positions.length;
  const file = new Uint8Array(length);
  const view = new DataView(file.buffer);
  view.setUint32(0, 0x46546c67, true);
  view.setUint32(4, 2, true);
  view.setUint32(8, length, true);
  view.setUint32(12, text.length, true);
  view.setUint32(16, 0x4e4f534a, true);
  file.set(text, 20);
  view.setUint32(20 + text.length, positions.length, true);
  view.setUint32(24 + text.length, 0x004e4942, true);
  file.set(positions, 28 + text.length);
  return file.buffer;
}

describe("fromGltf", () => {
  test("takes a root that carries only the turn", async () => {
    const gltf = await new GLTFLoader().parseAsync(glb(false), "");
    expect(fromGltf(gltf, "ok.glb").getObjectByName("body")).toBeDefined();
  });

  test("takes the same turn with the other sign, and no other turn", async () => {
    const negated = await new GLTFLoader().parseAsync(glb(false, [Math.SQRT1_2, 0, 0, -Math.SQRT1_2]), "");
    expect(fromGltf(negated, "ok.glb").getObjectByName("body")).toBeDefined();
    const other = await new GLTFLoader().parseAsync(glb(false, [Math.SQRT1_2, 0, 0, Math.SQRT1_2]), "");
    expect(() => fromGltf(other, "up.glb")).toThrow("up.glb: the GLB's root must carry exactly glTF's -90 degree turn");
  });

  test("refuses a root that has a mesh of its own", async () => {
    const gltf = await new GLTFLoader().parseAsync(glb(true), "");
    expect(() => fromGltf(gltf, "root-mesh.glb")).toThrow("root-mesh.glb: the GLB's root node has a mesh");
  });
});

describe("poseFrame turns", () => {
  test("wrapAngle normalizes full revolutions into (-pi, pi]", () => {
    const deg = (rad: number) => (rad * 180) / Math.PI;
    expect(deg(wrapAngle(0))).toBeCloseTo(0);
    expect(deg(wrapAngle(Math.PI))).toBeCloseTo(180);
    expect(deg(wrapAngle(-Math.PI))).toBeCloseTo(180);
    expect(deg(wrapAngle(2 * Math.PI))).toBeCloseTo(0);
    expect(deg(wrapAngle(-2 * Math.PI))).toBeCloseTo(0);
    expect(deg(wrapAngle((198 * Math.PI) / 180))).toBeCloseTo(-162);
    expect(deg(wrapAngle((378 * Math.PI) / 180))).toBeCloseTo(18);
    expect(deg(wrapAngle((-378 * Math.PI) / 180))).toBeCloseTo(-18);
  });

  test("a node turns by the build's turn of the frame's param, from where the model draws it", () => {
    const pots = new Map([...models, ["pot.glb", body("shaft")]]);
    const drawn = drawScene(
      scene([instance("pot1", "pot")], { turns: [turn({ per: (300 * Math.PI) / 180, zero: (-150 * Math.PI) / 180, value: 0.5 })] }, { parts: { ...parts, pot: partData("pot.glb") } }),
      pots
    );
    const [binding] = drawn.turns;
    expect([binding?.channel, binding?.value, binding?.horn, binding?.node.name]).toEqual([0, 0.5, false, "shaft"]);
    const degrees = (value: number) => ((binding?.angle(value) ?? Number.NaN) * 180) / Math.PI;
    expect([degrees(0), degrees(0.5), degrees(1)].map((d) => Math.round(d) + 0)).toEqual([-150, 0, 150]);
    expect(drawn.dials).toEqual([]);
  });

  test("continuous turn joints turn across full revolutions without wrapping wrong or flipping w", () => {
    const drawn = drawScene(
      scene([instance("enc1", "encoder")], { turns: [turn({ per: (18 * Math.PI) / 180 })] }, { parts: { ...parts, encoder: partData("encoder.glb") } }),
      new Map([...models, ["encoder.glb", body("shaft")]])
    );
    const shaft = drawn.root.getObjectByName("@enc1")?.getObjectByName("shaft");
    if (shaft === undefined) throw new Error("no shaft");
    const poseAt = (detents: number) => {
      poseFrame(drawn, frame([detents]), [], []);
      const q = shaft.quaternion.clone();
      return { q, rotated: new Vector3(1, 0, 0).applyQuaternion(q) };
    };
    const [at0, at1, at11, at20, at21, atNeg1, atNeg20, at1000] = [0, 1, 11, 20, 21, -1, -20, 1000].map(poseAt);
    for (const full of [at0, at20, atNeg20, at1000]) {
      expect(full?.q.w).toBeCloseTo(1);
      expect(full?.rotated.x).toBeCloseTo(1);
      expect(full?.rotated.y).toBeCloseTo(0);
    }
    expect(at21?.q.w).toBeGreaterThan(0);
    for (const key of ["x", "y", "z", "w"] as const) expect(at21?.q[key]).toBeCloseTo(at1?.q[key] ?? Number.NaN);
    const rad198 = (198 * Math.PI) / 180;
    expect(at11?.q.w).toBeGreaterThan(0);
    expect(at11?.rotated.x).toBeCloseTo(Math.cos(rad198));
    expect(at11?.rotated.y).toBeCloseTo(-Math.sin(rad198));
    expect(atNeg1?.rotated.y).toBeCloseTo(-(at1?.rotated.y ?? Number.NaN));
  });

  test("a turn by a shown angle follows the frame's degrees", () => {
    const drawn = drawScene(
      scene([instance("enc1", "ec11")], { turns: [turn({ per: Math.PI / 180, horn: true })] }, { parts: { ...parts, ec11: partData("ec11.glb") } }),
      new Map([...models, ["ec11.glb", body("shaft")]])
    );
    const shaft = drawn.root.getObjectByName("@enc1")?.getObjectByName("shaft");
    if (shaft === undefined) throw new Error("no shaft");
    poseFrame(drawn, { ...frame([]), horn_deg: [-372] }, [], []);
    // -372 deg about -Z is +12 deg about +Z.
    const tip = new Vector3(1, 0, 0).applyQuaternion(shaft.quaternion);
    expect(tip.x).toBeCloseTo(Math.cos(Math.PI / 15));
    expect(tip.y).toBeCloseTo(Math.sin(Math.PI / 15));
  });

  test("multiple turn joints on one node compose both axes without clobbering", () => {
    const half = Math.PI / 3;
    const tilt = (axis: [number, number, number], channel: number) => turn({ node: "stick", axis, channel, per: half, zero: -half / 2, value: 0.5 });
    const drawn = drawScene(
      scene([instance("stick1", "gimbal")], { turns: [tilt([0, 1, 0], 0), tilt([1, 0, 0], 1)] }, { parts: { ...parts, gimbal: partData("gimbal.glb") } }),
      new Map([...models, ["gimbal.glb", body("stick")]])
    );
    const stick = drawn.root.getObjectByName("@stick1")?.getObjectByName("stick");
    if (stick === undefined) throw new Error("no stick");
    poseFrame(drawn, frame([1, 1]), [], []);
    const tip = new Vector3(0, 0, 1).applyQuaternion(stick.quaternion);
    expect(tip.x).toBeCloseTo(0.5);
    expect(tip.y).toBeCloseTo(-Math.cos(Math.PI / 6) * 0.5);
    expect(tip.z).toBeCloseTo(Math.cos(Math.PI / 6) * Math.cos(Math.PI / 6));
    poseFrame(drawn, frame([1, 0.5]), [], []);
    const xOnly = new Vector3(0, 0, 1).applyQuaternion(stick.quaternion);
    expect(xOnly.x).toBeCloseTo(0.5);
    expect(xOnly.y).toBeCloseTo(0);
    expect(xOnly.z).toBeCloseTo(Math.cos(Math.PI / 6));
  });

  test("a part hung on a node turns with it, and a node the page's model lacks is an error", () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const servo = new Group();
    const horn = new Mesh(new BoxGeometry(1, 1, 1), new MeshStandardMaterial({ color: GLB_COLOUR }));
    horn.name = "horn";
    horn.position.set(0, 0, 10);
    servo.add(horn);
    const drawn = drawScene(
      scene([instance("servo", "servo"), instance("arm", "board", { on: { instance: 0, node: "horn" }, matrix: moved(0, 0, 1) })], {
        turns: [turn({ node: "horn", per: Math.PI / 180, zero: -Math.PI / 2, horn: true, value: 90 })],
      }),
      new Map([...models, ["servo.glb", servo]])
    );
    expect(drawn.errors).toEqual([]);
    expect(drawn.root.getObjectByName("@arm")?.parent?.name).toBe("horn");
    poseFrame(drawn, null, [], []);
    expect(inScene(drawn.root, "@arm", [5, 0, 0]).map((v) => Math.round(v * 1e9) / 1e9 + 0)).toEqual([5, 0, 11]);
    // At 0 degrees the horn is -90 degrees about -Z from its rest, which takes the arm's +X to +Y.
    poseFrame(drawn, { ...frame([]), horn_deg: [0] }, [], []);
    expect(inScene(drawn.root, "@arm", [5, 0, 0]).map((v) => Math.round(v * 1e9) / 1e9 + 0)).toEqual([0, 5, 11]);

    const lacking = drawScene(
      scene([instance("servo", "board"), instance("arm", "board", { on: { instance: 0, node: "horn" } })]),
      models
    );
    expect(lacking.errors).toEqual(['@arm: the viewer found no node "horn" to hang it on']);
    expect(lacking.root.getObjectByName("@arm")?.parent).toBe(lacking.root);
  });

  /** A knob on a 6 x 6 x 4 mm base, its 4 x 4 x 2 mm ring a dial, with `others` beside it. */
  function knobScene(others: BuiltInstance[] = []) {
    const model = new Group();
    for (const [name, size, z] of [
      ["base", [6, 6, 4], 2],
      ["ring", [4, 4, 2], 5],
    ] as const) {
      const mesh = new Mesh(new BoxGeometry(...size), new MeshStandardMaterial({ color: GLB_COLOUR }));
      mesh.name = name;
      mesh.position.z = z;
      model.add(mesh);
    }
    return drawScene(
      scene([instance("knob", "knob"), ...others], { turns: [turn({ node: "ring", per: (18 * Math.PI) / 180, dial: (18 * Math.PI) / 180 })] }, {
        parts: { ...parts, knob: partData("knob.glb") },
        params: [{ ref: "@knob.detents", unit: "1", step: 1, start: 0 }],
      }),
      new Map([...models, ["knob.glb", model]])
    );
  }

  test("a turn the build makes a dial takes a drag on its param, and hover names the param", () => {
    const drawn = knobScene();
    expect(drawn.errors).toEqual([]);
    expect(drawn.dials.map((dial) => [dial.node.name, dial.param.ref, dial.channel, dial.perStep, dial.axis.toArray()])).toEqual([
      ["ring", "@knob.detents", 0, (18 * Math.PI) / 180, [0, 0, -1]],
    ]);
    expect(tagOf(drawn.dials[0]?.node as Object3D)).toEqual({ ref: "@knob.detents" });
  });

  test("a dial's pick target is an unseen band a little wider than it, reaching down the part", () => {
    const drawn = knobScene();
    const [dial] = drawn.dials;
    const pick = dial?.pick;
    if (dial === undefined || pick === undefined) throw new Error("no pick target");
    expect([pick.parent, isPickTarget(pick), pick.visible]).toEqual([dial.node, true, false]);
    // 2 mm past the ring's corners, and from 6 mm below the ring's bottom, at z = 4, to its top.
    const { radiusTop, height } = (pick.geometry as CylinderGeometry).parameters;
    expect(radiusTop).toBeCloseTo(Math.hypot(2, 2) + 2, 5);
    expect(height).toBeCloseTo(8, 5);
    const group = drawn.root.getObjectByName("@knob");
    if (group === undefined) throw new Error("no @knob");
    expect(group.worldToLocal(pick.getWorldPosition(new Vector3())).toArray().map((v) => Number(v.toFixed(5)) + 0)).toEqual([0, 0, 2]);
  });

  // apps/site/scripts/picture-page.tsx frames a part's card on the meshes that are visible.
  test("a walk over the meshes that draw, as a card's framing takes, leaves a dial's pick target out", () => {
    const drawn = knobScene();
    const names: string[] = [];
    drawn.root.traverse((object) => {
      if (object instanceof Mesh && object.visible) names.push(object.name);
    });
    expect(names.sort()).toEqual(["base", "ring"]);
    const spans = drawnBoxes(drawn).map((box) => box.max.map((max, axis) => Number((max - (box.min[axis] as number)).toFixed(5))));
    // In the viewer's world, where the part's +Z is up, +Y.
    expect(spans.sort()).toEqual([
      [4, 2, 4],
      [6, 4, 6],
    ]);
  });

  /** Where a ray from `from` along `along`, both in the scene's frame, lands first, as part ref and
   * mesh name. */
  function landed(drawn: ReturnType<typeof knobScene>, from: [number, number, number], along: [number, number, number]): string[] {
    const knob = drawn.root.getObjectByName("@knob");
    if (knob === undefined) throw new Error("no @knob");
    const origin = knob.localToWorld(new Vector3(...from));
    const direction = new Vector3(...along).transformDirection(knob.matrixWorld);
    const hit = hitOn(new Raycaster(origin, direction).intersectObject(drawn.root, true));
    let part: Object3D | null | undefined = hit?.object;
    while (part !== undefined && part !== null && !part.name.startsWith("@")) part = part.parent;
    return [part?.name ?? "", hit?.object.name ?? ""];
  }

  test("a press on another part that sits inside a dial's pick target is on that part, not the dial", () => {
    // A 1 mm board 4.3 mm from the knob's axis, inside the target's 4.83 mm, and one at y = 4.5, past it.
    const drawn = knobScene([instance("near", "board", { matrix: moved(4.3, 0, 3) }), instance("far", "board", { matrix: moved(-10, 4.5, 3) })]);
    expect(drawn.errors).toEqual([]);
    expect(landed(drawn, [20, 0, 3], [-1, 0, 0])).toEqual(["@near", "pcb"]);
    expect(landed(drawn, [20, 2.5, 3], [-1, 0, 0])).toEqual(["@knob", "pick"]);
    expect(landed(drawn, [20, 4.5, 3], [-1, 0, 0])).toEqual(["@knob", "pick"]);
    expect(landed(drawn, [4.3, 0, 20], [0, 0, -1])).toEqual(["@near", "pcb"]);
  });
});

describe("a printed part checked by its mesh", () => {
  function cased(printed: boolean) {
    const shell = new Group();
    const mesh = new Mesh(new BoxGeometry(100, 60, 50), new MeshStandardMaterial({ color: GLB_COLOUR }));
    mesh.name = "shell";
    shell.add(mesh);
    return drawScene(
      scene([instance("case", "case", printed ? { printed } : {})], {}, { parts: { ...parts, case: partData("case.glb") } }),
      new Map([...models, ["case.glb", shell]])
    );
  }

  test("it draws see-through, and the view bar's toggle draws it solid and see-through again", () => {
    const printed = cased(true);
    const shell = printed.root.getObjectByName("@case")?.getObjectByName("shell");
    if (!(shell instanceof Mesh) || !(shell.material instanceof MeshStandardMaterial)) throw new Error("no shell");
    const material = shell.material;
    expect(printed.printed).toEqual([material]);
    const look = () => [material.transparent, material.opacity, material.depthWrite];
    const version = material.version;
    expect(look()).toEqual([true, SEE_THROUGH_OPACITY, false]);
    showPrinted(printed.printed, false);
    expect(look()).toEqual([false, 1, true]);
    expect(material.version).toBeGreaterThan(version);
    showPrinted(printed.printed, true);
    expect(look()).toEqual([true, SEE_THROUGH_OPACITY, false]);
    const solid = cased(false);
    const drawn = solid.root.getObjectByName("@case")?.getObjectByName("shell") as Mesh<BoxGeometry, MeshStandardMaterial>;
    expect([drawn.material.transparent, drawn.material.opacity]).toEqual([false, 1]);
    expect(solid.printed).toEqual([]);
  });
});
