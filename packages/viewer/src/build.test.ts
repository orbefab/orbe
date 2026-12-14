import { Box3, BoxGeometry, type CylinderGeometry, Group, Mesh, MeshStandardMaterial, type Object3D, Raycaster, Vector3 } from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { afterEach, describe, expect, test, vi } from "vitest";
import { buildScene, disposeBuilt, drawnBoxes, fromGltf, hitOn, isPickTarget, SEE_THROUGH_OPACITY, SHORTCUT_NOTE, showPrinted, tagOf } from "./build";
import { poseFrame, wrapAngle } from "./pose";
import type { FrameMessage, Instance, PartData, SceneMessage } from "./protocol";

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
  return {
    model,
    anchors: [],
    leads: {},
    labels: {},
    view: {},
    joints: {},
    controls: {},
    readings: {},
    tints: {},
    ...fields,
  };
}

const BANDS = ["band1", "band2", "band3", "band4"];
const parts: Record<string, PartData> = {
  resistor: partData("resistor.glb", {
    view: { recolour: [{ nodes: BANDS, by: "resistance", rule: "iec60062-4-band" }] },
  }),
  lamp: partData("lamp.glb", { view: { glow: [{ node: "lens", by: "brightness" }] }, readings: { brightness: { full: 0.01 } } }),
  pixel: partData("pixel.glb", { view: { glow: [{ node: "lens", by: "color" }] } }),
  oled: partData("oled.glb", { view: { screen: [{ node: "glass", by: "screen" }] } }),
  board: partData("board.glb"),
  pot: partData("pot.glb", {
    joints: { knob: { node: "shaft", turn: [0, 0, -1], range: 300, by: { param: "position", min: 0, max: 1 } } },
  }),
};
const models = new Map([
  ["resistor.glb", body(...BANDS)],
  ["lamp.glb", body("body")],
  ["pixel.glb", body("body", "lens")],
  ["oled.glb", body("pcb", "glass")],
  ["board.glb", body("pcb")],
  ["pot.glb", body("shaft")],
]);

function scene(instances: Instance[], extra: Partial<SceneMessage> = {}): SceneMessage {
  return {
    type: "scene",
    session: "test",
    scene_hash: "test",
    circuit_hash: "test",
    instances,
    parts,
    wires: [],
    channels: { pins: [], leds: [], switches: [], pixels: [], horns: [] },
    ...extra,
  };
}

const at = { at: [0, 0, 0], rotate: [0, 0, 0] } as const;

function colourOf(root: Group, ref: string, node: string): string | undefined {
  const mesh = root.getObjectByName(ref)?.getObjectByName(node);
  return mesh instanceof Mesh && mesh.material instanceof MeshStandardMaterial
    ? `#${mesh.material.color.getHexString()}`
    : undefined;
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("buildScene", () => {
  test("a resistor drawn with no resistance is an error on that part", () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const built = buildScene(scene([{ name: "r1", part: "resistor", params: {}, placement: at, children: [] }]), models);
    expect(built.errors).toEqual(['@r1: param "resistance" is not a number']);
  });

  test("a resistance that is present and not a number is an error on that part", () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const built = buildScene(
      scene([{ name: "r1", part: "resistor", params: { resistance: "220" }, placement: at, children: [] }]),
      models
    );
    expect(built.errors).toEqual(['@r1: param "resistance" is not a number']);
  });

  test("a resistance with no 4-band code keeps the model's band colours and warns once", () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const built = buildScene(
      scene([
        { name: "shunt", part: "resistor", params: { resistance: 0.01 }, placement: at, children: [] },
        { name: "r1", part: "resistor", params: { resistance: 220 }, placement: at, children: [] },
      ]),
      models
    );
    expect(built.errors).toEqual([]);
    expect(BANDS.map((band) => colourOf(built.root, "@shunt", band))).toEqual(BANDS.map(() => GLB_COLOUR));
    expect(colourOf(built.root, "@r1", "band1")).toBe("#d12b2b");
    expect(warn).toHaveBeenCalledTimes(1);
    expect(warn.mock.calls[0]?.[0]).toContain("@shunt");
  });

  test("one part the viewer cannot draw is an error on that part, and the rest still draws", () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const built = buildScene(
      scene(
        [
          { name: "led1", part: "lamp", params: {}, placement: at, children: [] },
          { name: "nano", part: "board", params: {}, placement: at, children: [] },
        ],
        { channels: { pins: [], leds: ["@led1"], switches: [], pixels: [], horns: [] } }
      ),
      models
    );
    expect(built.errors).toEqual(['@led1: lamp: the GLB has no node "lens"']);
    const led = built.root.getObjectByName("@led1");
    expect(led !== undefined && tagOf(led)?.error).toBe('lamp: the GLB has no node "lens"');
    expect(led?.getObjectByName("body")).toBeDefined();
    expect(built.root.getObjectByName("@nano")?.getObjectByName("pcb")).toBeDefined();
  });

  test("a model the viewer refused is an error on each instance that uses it", () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const refused = new Map<string, Group | Error>([...models, ["board.glb", new Error("board.glb: bad root")]]);
    const built = buildScene(
      scene([
        { name: "nano", part: "board", params: {}, placement: at, children: [] },
        { name: "r1", part: "resistor", params: { resistance: 220 }, placement: at, children: [] },
      ]),
      refused
    );
    expect(built.errors).toEqual(["@nano: board.glb: bad root"]);
    expect(colourOf(built.root, "@r1", "band1")).toBe("#d12b2b");
  });

  test("a child with no placement is an error that names its ref", () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const loose = { name: "r_l", part: "resistor", params: { resistance: 1000 }, placement: null, children: [] };
    const nano = { name: "nano", part: "board", params: {}, placement: at, children: [loose] } as unknown as Instance;
    const built = buildScene(scene([nano]), models);
    expect(built.errors).toEqual(["@nano.r_l: the scene message gives this child no placement"]);
    expect(built.root.getObjectByName("@nano.r_l")).toBeUndefined();
    expect(built.root.getObjectByName("@nano")?.getObjectByName("pcb")).toBeDefined();
  });

  test("an addressable LED's lens glows by its channel on the scene's pixels", () => {
    const built = buildScene(
      scene(
        [0, 1].map((k) => ({ name: `pixel${k}`, part: "pixel", params: {}, placement: at, children: [] })),
        { channels: { pins: [], leds: [], switches: [], pixels: ["@pixel1", "@pixel0"], horns: [] } }
      ),
      models
    );
    expect(built.errors).toEqual([]);
    expect(built.glows.map((glow) => glow.by)).toEqual([
      { kind: "pixel", channel: 1 },
      { kind: "pixel", channel: 0 },
    ]);
    const lens = built.root.getObjectByName("@pixel0")?.getObjectByName("lens");
    expect(lens instanceof Mesh && lens.material === built.glows[0]?.material).toBe(true);
    expect(built.glows[0]?.material.toneMapped).toBe(false);
  });

  test("a screen's glass maps its top face from the +y edge down and starts dark", () => {
    const oled = { name: "oled", part: "oled", params: {}, placement: at, children: [] };
    const built = buildScene(
      scene([oled], { channels: { pins: [], leds: [], switches: [], pixels: [], horns: [], screens: ["@oled"] } }),
      models
    );
    expect(built.errors).toEqual([]);
    expect(built.screens.map(({ channel, shown }) => ({ channel, shown }))).toEqual([{ channel: 0, shown: undefined }]);
    const glass = built.root.getObjectByName("@oled")?.getObjectByName("glass");
    if (!(glass instanceof Mesh)) throw new Error("no glass mesh");
    expect(glass.material).toBe(built.screens[0]?.materials[0]);
    expect(`#${glass.material.color.getHexString()}`).toBe("#000000");
    expect(`#${glass.material.emissive.getHexString()}`).toBe("#000000");
    const position = glass.geometry.getAttribute("position");
    const uv = glass.geometry.getAttribute("uv");
    for (let k = 0; k < position.count; k += 1) {
      expect(uv.getX(k)).toBeCloseTo(position.getX(k) + 0.5);
      expect(uv.getY(k)).toBeCloseTo(0.5 - position.getY(k));
    }
    const plain = buildScene(scene([oled]), models);
    expect(plain.screens).toEqual([]);
    expect(built.screens[0]?.glass).toBe(glass);
    expect(built.screens[0]?.touch).toBeUndefined();
  });

  test("a screen whose channel names a touch controller takes touches on its glass", () => {
    const oled = { name: "oled", part: "oled", params: {}, placement: at, children: [] };
    const channels = { pins: [], leds: [], switches: [], pixels: [], horns: [] };
    const touched = buildScene(scene([oled], { channels: { ...channels, screens: ["@oled"], touch: ["@tp"] } }), models);
    expect(touched.screens[0]?.touch).toBe("@tp");
    expect(touched.screens[0]?.glass).toBe(touched.root.getObjectByName("@oled")?.getObjectByName("glass"));
    const untouched = buildScene(scene([oled], { channels: { ...channels, screens: ["@oled"], touch: [null] } }), models);
    expect(untouched.screens[0]?.touch).toBeUndefined();
  });

  test("a frame's screen light dims the glass, and the image stays until a new one comes", () => {
    const oled = { name: "oled", part: "oled", params: {}, placement: at, children: [] };
    const built = buildScene(
      scene([oled], { channels: { pins: [], leds: [], switches: [], pixels: [], horns: [], screens: ["@oled"] } }),
      models
    );
    const screen = built.screens[0];
    if (screen === undefined) throw new Error("no screen");
    const material = screen.materials[0];
    const image = { width: 1, height: 1, rgba: "////fw==", lit: true };
    const live = (light: number[] | undefined) => ({ ...frame([]), ...(light === undefined ? {} : { screen_light: light }) });
    poseFrame(built, live([1]), [], [image]);
    const texture = screen.texture;
    const version = texture?.version;
    expect(screen.shown).toBe(image);
    expect(material?.emissiveIntensity).toBe(1);
    poseFrame(built, live([0.3]), [], [image]);
    expect(material?.emissiveIntensity).toBe(0.3);
    expect(screen.texture).toBe(texture);
    expect(screen.texture?.version).toBe(version);
    poseFrame(built, live([0]), [], [image]);
    expect(material?.emissiveIntensity).toBe(0);
    poseFrame(built, live(undefined), [], [image]);
    expect(material?.emissiveIntensity).toBe(1);
    expect(screen.shown).toBe(image);
  });

  test("disposing a built scene frees its own materials and screen textures, not the model's", () => {
    const oled = { name: "oled", part: "oled", params: {}, placement: at, children: [] };
    const pixel = { name: "pixel0", part: "pixel", params: {}, placement: at, children: [] };
    const channels = { pins: [], leds: [], switches: [], pixels: ["@pixel0" as const], horns: [], screens: ["@oled" as const] };
    const built = buildScene(scene([oled, pixel], { channels }), models);
    expect(built.errors).toEqual([]);
    poseFrame(built, frame([0]), [], [{ width: 1, height: 1, rgba: "////fw==", lit: true }]);
    const freed = new Set<unknown>();
    const watch = (item: { addEventListener(type: "dispose", listener: () => void): void }) =>
      item.addEventListener("dispose", () => freed.add(item));
    const texture = built.screens[0]?.texture;
    if (texture === undefined) throw new Error("no screen texture");
    const own = [...(built.screens[0]?.materials ?? []), ...built.glows.map((glow) => glow.material)];
    expect(own).toHaveLength(2);
    const shared: (MeshStandardMaterial | BoxGeometry)[] = [];
    for (const model of models.values()) {
      model.traverse((object) => {
        if (object instanceof Mesh) shared.push(object.material, object.geometry);
      });
    }
    for (const item of [texture, ...own, ...shared]) watch(item);
    disposeBuilt(built);
    expect(freed.has(texture)).toBe(true);
    for (const material of own) expect(freed.has(material)).toBe(true);
    for (const item of shared) expect(freed.has(item)).toBe(false);
  });

  test("an addressable LED the scene sends no colour for does not glow", () => {
    const built = buildScene(scene([{ name: "pixel0", part: "pixel", params: {}, placement: at, children: [] }]), models);
    expect(built.errors).toEqual([]);
    expect(built.glows).toEqual([]);
  });

  test("an instance carries its not_simulated reason for hover", () => {
    const built = buildScene(
      scene([
        {
          name: "nano",
          part: "board",
          params: {},
          placement: at,
          children: [{ name: "r_tx", part: "resistor", params: { resistance: 1000 }, placement: at, children: [], not_simulated: "It feeds the TX LED." }],
        },
      ]),
      models
    );
    const group = built.root.getObjectByName("@nano.r_tx");
    expect(group !== undefined && tagOf(group)?.why).toBe("It feeds the TX LED.");
  });

  test("a transistor carries its card's switch shortcut note for hover, and other notes stay off it", () => {
    const why = "With no coil or other transistor on its circuit, it switches at once.";
    const transistor = partData("board.glb", {
      not_simulated: [
        { what: "temperature", why: "It keeps its 25 C fit." },
        { what: SHORTCUT_NOTE, why },
      ],
    });
    const lamp = partData("lamp.glb", { not_simulated: [{ what: "temperature", why: "It keeps its 25 C fit." }] });
    const built = buildScene(
      scene(
        [
          { name: "q1", part: "transistor", params: {}, placement: at, children: [] },
          { name: "led1", part: "lamp", params: {}, placement: at, children: [] },
        ],
        { parts: { ...parts, transistor, lamp } }
      ),
      models
    );
    const tagged = (ref: string) => {
      const group = built.root.getObjectByName(ref);
      return group === undefined ? undefined : tagOf(group);
    };
    expect(tagged("@q1")?.note).toBe(`${SHORTCUT_NOTE}: ${why}`);
    expect(tagged("@q1")?.why).toBeUndefined();
    expect(tagged("@led1")?.note).toBeUndefined();
  });

  test("a lead of a part that is not simulated takes a reason only from the scene's pin list", () => {
    const anchor = { lead: 1, node: "body", also: [], at: [0, 0, 0], axis: [0, 0, -1], kind: "pad" } as const;
    const withLead = { ...parts, led: partData("lamp.glb", { anchors: [anchor], leads: { a: [1] } }) };
    const led = { name: "led", part: "led", params: {}, placement: at, children: [], not_simulated: "No fit yet." };
    const reason = (extra: Partial<SceneMessage>) => {
      const lead = buildScene(scene([led], { parts: withLead, ...extra }), models).root.getObjectByName("@led")?.getObjectByName("body");
      return lead === undefined ? "no lead" : tagOf(lead);
    };
    expect(reason({})).toEqual({ ref: "@led.a" });
    expect(reason({ not_simulated: [{ ref: "@led.a", why: "Its net reaches no simulated pin." }] })).toEqual({
      ref: "@led.a",
      why: "Its net reaches no simulated pin.",
    });
  });
});

/** A GLB with one triangle, whose one root carries the glTF turn and, with `rootHasMesh`,
 * the triangle too. */
function glb(rootHasMesh: boolean): ArrayBuffer {
  const positions = new Uint8Array(new Float32Array([0, 0, 0, 1, 0, 0, 0, 1, 0]).buffer);
  const turn = [-Math.SQRT1_2, 0, 0, Math.SQRT1_2];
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

  test("refuses a root that has a mesh of its own", async () => {
    const gltf = await new GLTFLoader().parseAsync(glb(true), "");
    expect(() => fromGltf(gltf, "root-mesh.glb")).toThrow("root-mesh.glb: the GLB's root node has a mesh");
  });

  test("a joint by a param turns its node half its range each way from the middle, from the live channel", () => {
    const pots = [
      { name: "pot1", part: "pot", params: { position: 0.5 }, placement: at, children: [] },
      { name: "pot2", part: "pot", params: { position: 0.75 }, placement: at, children: [] },
    ];
    const live = { ref: "@pot2.position", unit: "1", above: 0, below: 1, start: 0.75 } as const;
    const built = buildScene(scene(pots, { params: [live] }), models);
    expect(built.errors).toEqual([]);
    const [first, second] = built.turns;
    expect([first?.channel, first?.value, second?.channel, second?.value]).toEqual([-1, 0.5, 0, 0.75]);
    const degrees = (value: number) => ((second?.angle(value) ?? Number.NaN) * 180) / Math.PI;
    expect([degrees(0), degrees(0.5), degrees(1)].map((d) => Math.round(d))).toEqual([-150, 0, 150]);
    expect(second?.axis.toArray().map((v) => Math.round(v))).toEqual([0, 0, -1]);
    expect(second?.node.name).toBe("shaft");
  });
});

function frame(params: readonly number[]): FrameMessage {
  return {
    type: "frame",
    seq: 1,
    t_ps: 0,
    state: "paused",
    pins: [],
    led_a: [],
    switches: [],
    pixel_rgb: [],
    params,
    diagnostics: 0,
  };
}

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

  test("continuous turn joints turn across full revolutions without wrapping wrong or flipping w", () => {
    const encoderPart = partData("encoder.glb", {
      joints: {
        knob: { node: "shaft", turn: [0, 0, -1], range: 18, continuous: true, by: { param: "detents", min: -1000, max: 1000 } },
      },
    });
    const built = buildScene(
      scene([{ name: "enc1", part: "encoder", params: { detents: 0 }, placement: at, children: [] }], {
        parts: { ...parts, encoder: encoderPart },
        params: [{ ref: "@enc1.detents", unit: "1", min: -1000, max: 1000, step: 1, start: 0 }],
      }),
      new Map([...models, ["encoder.glb", body("shaft")]])
    );
    expect(built.errors).toEqual([]);
    const shaft = built.root.getObjectByName("@enc1")?.getObjectByName("shaft");
    if (shaft === undefined) throw new Error("no shaft");

    const poseAt = (detents: number) => {
      poseFrame(built, frame([detents]), [], []);
      const q = shaft.quaternion.clone();
      const rotated = new Vector3(1, 0, 0).applyQuaternion(q);
      return { q, rotated };
    };

    const at0 = poseAt(0);
    const at1 = poseAt(1);
    const at11 = poseAt(11);
    const at20 = poseAt(20);
    const at21 = poseAt(21);
    const atNeg1 = poseAt(-1);
    const atNeg20 = poseAt(-20);
    const at1000 = poseAt(1000);

    // Every full revolution (0, 20, -20, 1000 detents) returns to canonical identity (w = +1).
    for (const full of [at0, at20, atNeg20, at1000]) {
      expect(full.q.w).toBeCloseTo(1);
      expect(full.rotated.x).toBeCloseTo(1);
      expect(full.rotated.y).toBeCloseTo(0);
    }
    // 21 detents matches 1 detent (+18 deg about -Z), with w > 0.
    expect(at21.q.w).toBeGreaterThan(0);
    expect(at21.q.x).toBeCloseTo(at1.q.x);
    expect(at21.q.y).toBeCloseTo(at1.q.y);
    expect(at21.q.z).toBeCloseTo(at1.q.z);
    expect(at21.q.w).toBeCloseTo(at1.q.w);

    // Crossing 180 deg (11 detents = 198 deg about -Z) lands at cos(198), -sin(198) with w > 0.
    const rad198 = (198 * Math.PI) / 180;
    expect(at11.q.w).toBeGreaterThan(0);
    expect(at11.rotated.x).toBeCloseTo(Math.cos(rad198));
    expect(at11.rotated.y).toBeCloseTo(-Math.sin(rad198));

    // Negative direction (-1 detent = -18 deg about -Z) rotates opposite to +1 detent.
    expect(atNeg1.rotated.y).toBeCloseTo(-at1.rotated.y);
  });

  test("a continuous joint on a live param counted in steps is a dial, and a bounded or shown one is not", () => {
    const knobPart = partData("knob.glb", {
      joints: {
        ring: { node: "ring", turn: [0, 0, -1], range: 18, continuous: true, by: { param: "detents", min: 0, max: 0 } },
        shaft: { node: "shaft", turn: [0, 0, -1], range: 300, by: { param: "position", min: 0, max: 1 } },
      },
    });
    const built = buildScene(
      scene([{ name: "knob", part: "knob", params: { position: 0.5 }, placement: at, children: [] }], {
        parts: { ...parts, knob: knobPart },
        params: [
          { ref: "@knob.position", unit: "1", above: 0, below: 1, start: 0.5 },
          { ref: "@knob.detents", unit: "1", step: 1, start: 0 },
        ],
      }),
      new Map([...models, ["knob.glb", body("ring", "shaft")]])
    );
    expect(built.errors).toEqual([]);
    expect(built.dials.map((dial) => [dial.node.name, dial.param.ref, dial.channel, dial.perStep, dial.axis.toArray()])).toEqual([
      ["ring", "@knob.detents", 1, (18 * Math.PI) / 180, [0, 0, -1]],
    ]);
    expect(tagOf(built.dials[0]?.node as Object3D)).toEqual({ ref: "@knob.detents" });
  });

  /** A knob on a 6 x 6 x 4 mm base, its 4 x 4 x 2 mm ring a dial, with `others` beside it. */
  function knobScene(others: Instance[] = []) {
    const model = new Group();
    for (const [name, size, z] of [["base", [6, 6, 4], 2], ["ring", [4, 4, 2], 5]] as const) {
      const mesh = new Mesh(new BoxGeometry(...size), new MeshStandardMaterial({ color: GLB_COLOUR }));
      mesh.name = name;
      mesh.position.z = z;
      model.add(mesh);
    }
    const knobPart = partData("knob.glb", {
      joints: { ring: { node: "ring", turn: [0, 0, -1], range: 18, continuous: true, by: { param: "detents", min: 0, max: 0 } } },
    });
    return buildScene(
      scene([{ name: "knob", part: "knob", params: {}, placement: at, children: [] }, ...others], {
        parts: { ...parts, knob: knobPart },
        params: [{ ref: "@knob.detents", unit: "1", step: 1, start: 0 }],
      }),
      new Map([...models, ["knob.glb", model]])
    );
  }

  test("a dial's pick target is an unseen band a little wider than it, reaching down the part, that leaves the part's box alone", () => {
    const built = knobScene();
    expect(built.errors).toEqual([]);
    const [dial] = built.dials;
    const pick = dial?.pick;
    if (dial === undefined || pick === undefined) throw new Error("no pick target");
    expect([pick.parent, isPickTarget(pick), pick.visible]).toEqual([dial.node, true, false]);
    // 2 mm past the ring's corners, and from 6 mm below the ring's bottom, at z = 4, to its top.
    const { radiusTop, height } = (pick.geometry as CylinderGeometry).parameters;
    expect(radiusTop).toBeCloseTo(Math.hypot(2, 2) + 2, 5);
    expect(height).toBeCloseTo(8, 5);
    const group = built.root.getObjectByName("@knob");
    if (group === undefined) throw new Error("no @knob");
    expect(group.worldToLocal(pick.getWorldPosition(new Vector3())).toArray().map((v) => Number(v.toFixed(5)) + 0)).toEqual([0, 0, 2]);
    const [box] = built.boxes;
    expect(box && [box.max[0] - box.min[0], box.max[2] - box.min[2]].map((v) => Number(v.toFixed(5)))).toEqual([6, 6]);
  });

  // apps/site/scripts/picture-page.tsx frames a part's card on the meshes that are visible.
  test("a walk over the meshes that draw, as a card's framing takes, leaves a dial's pick target out", () => {
    const built = knobScene();
    const drawn: string[] = [];
    built.root.traverse((object) => {
      if (object instanceof Mesh && object.visible) drawn.push(object.name);
    });
    expect(drawn.sort()).toEqual(["base", "ring"]);
    const spans = drawnBoxes(built).map((box) => box.max.map((max, axis) => Number((max - (box.min[axis] as number)).toFixed(5))));
    // In the viewer's world, where the part's +Z is up, +Y.
    expect(spans.sort()).toEqual([
      [4, 2, 4],
      [6, 4, 6],
    ]);
  });

  /** Where a ray from `from` along `along`, both in the scene's frame, lands first, as part ref and
   * mesh name. */
  function landed(built: ReturnType<typeof knobScene>, from: [number, number, number], along: [number, number, number]): string[] {
    const knob = built.root.getObjectByName("@knob");
    if (knob === undefined) throw new Error("no @knob");
    const origin = knob.localToWorld(new Vector3(...from));
    const direction = new Vector3(...along).transformDirection(knob.matrixWorld);
    const hits = new Raycaster(origin, direction).intersectObject(built.root, true);
    const hit = hitOn(hits);
    let part: Object3D | null | undefined = hit?.object;
    while (part !== undefined && part !== null && !part.name.startsWith("@")) part = part.parent;
    return [part?.name ?? "", hit?.object.name ?? ""];
  }

  test("a press on another part that sits inside a dial's pick target is on that part, not the dial", () => {
    // A 1 mm board 4.3 mm from the knob's axis, inside the target's 4.83 mm, and one at y = 4.5, past it.
    const built = knobScene([
      { name: "near", part: "board", params: {}, placement: { at: [4.3, 0, 3], rotate: [0, 0, 0] }, children: [] },
      { name: "far", part: "board", params: {}, placement: { at: [-10, 4.5, 3], rotate: [0, 0, 0] }, children: [] },
    ]);
    expect(built.errors).toEqual([]);
    // The ray meets the target's wall, then the near board inside it.
    expect(landed(built, [20, 0, 3], [-1, 0, 0])).toEqual(["@near", "pcb"]);
    // Past the near board, it meets the knob's own base behind the wall: the dial keeps it.
    expect(landed(built, [20, 2.5, 3], [-1, 0, 0])).toEqual(["@knob", "pick"]);
    // A part well behind the target, outside it, does not take a press aimed at the dial.
    expect(landed(built, [20, 4.5, 3], [-1, 0, 0])).toEqual(["@knob", "pick"]);
    // Straight at the near board, clear of the target, the board is first anyway.
    expect(landed(built, [4.3, 0, 20], [0, 0, -1])).toEqual(["@near", "pcb"]);
  });

  test("a continuous joint by a shown angle starts at 0 and turns by the frame's degrees", () => {
    const encoderPart = partData("ec11.glb", {
      joints: { shaft: { node: "shaft", turn: [0, 0, -1], range: 1, continuous: true, by: { param: "angle", min: 0, max: 180 } } },
    });
    const built = buildScene(
      scene([{ name: "enc1", part: "ec11", params: {}, placement: at, children: [] }], {
        parts: { ...parts, ec11: encoderPart },
        channels: { pins: [], leds: [], switches: [], pixels: [], horns: ["@enc1"] },
      }),
      new Map([...models, ["ec11.glb", body("shaft")]])
    );
    expect(built.errors).toEqual([]);
    const [turn] = built.turns;
    expect([turn?.horn, turn?.channel, turn?.value]).toEqual([true, 0, 0]);
    expect(built.dials).toEqual([]);
    const shaft = built.root.getObjectByName("@enc1")?.getObjectByName("shaft");
    if (shaft === undefined) throw new Error("no shaft");
    poseFrame(built, { ...frame([]), horn_deg: [-372] }, [], []);
    // -372 deg about -Z is +12 deg about +Z, one turn and a 30-detent encoder's detent.
    const tip = new Vector3(1, 0, 0).applyQuaternion(shaft.quaternion);
    expect(tip.x).toBeCloseTo(Math.cos(Math.PI / 15));
    expect(tip.y).toBeCloseTo(Math.sin(Math.PI / 15));
  });

  test("multiple turn joints on one node compose both axes without clobbering", () => {
    const gimbalPart = partData("gimbal.glb", {
      joints: {
        tilt_x: { node: "stick", turn: [0, 1, 0], range: 60, by: { param: "x", min: 0, max: 1 } },
        tilt_y: { node: "stick", turn: [1, 0, 0], range: 60, by: { param: "y", min: 0, max: 1 } },
      },
    });
    const built = buildScene(
      scene([{ name: "stick1", part: "gimbal", params: { x: 0.5, y: 0.5 }, placement: at, children: [] }], {
        parts: { ...parts, gimbal: gimbalPart },
        params: [
          { ref: "@stick1.x", unit: "1", above: 0, below: 1, start: 0.5 },
          { ref: "@stick1.y", unit: "1", above: 0, below: 1, start: 0.5 },
        ],
      }),
      new Map([...models, ["gimbal.glb", body("stick")]])
    );
    expect(built.errors).toEqual([]);
    const stick = built.root.getObjectByName("@stick1")?.getObjectByName("stick");
    if (stick === undefined) throw new Error("no stick");

    poseFrame(built, frame([1, 1]), [], []);
    const tip = new Vector3(0, 0, 1).applyQuaternion(stick.quaternion);
    // Turning +30 deg about +Y moves +Z tip toward +X (sin 30 = 0.5), then +30 deg about +X moves
    // it toward -Y (cos 30 * -sin 30 = -sqrt(3)/4), proving both axes composed.
    expect(tip.x).toBeCloseTo(0.5);
    expect(tip.y).toBeCloseTo(-Math.cos(Math.PI / 6) * 0.5);
    expect(tip.z).toBeCloseTo(Math.cos(Math.PI / 6) * Math.cos(Math.PI / 6));

    // Returning Y to center keeps X tilted at +30 deg.
    poseFrame(built, frame([1, 0.5]), [], []);
    const xOnly = new Vector3(0, 0, 1).applyQuaternion(stick.quaternion);
    expect(xOnly.x).toBeCloseTo(0.5);
    expect(xOnly.y).toBeCloseTo(0);
    expect(xOnly.z).toBeCloseTo(Math.cos(Math.PI / 6));
  });

  test("a composite part's joints turn a child's node by its children's params", () => {
    const stickPart = partData("module.glb", {
      joints: {
        tilt_x: { node: "sw/cap", turn: [0, 1, 0], range: 60, by: { param: "x.position", min: 0, max: 1 } },
        tilt_y: { node: "sw/cap", turn: [-1, 0, 0], range: 60, by: { param: "y.position", min: 0, max: 1 } },
      },
    });
    const child = (name: string, part: string, params: Record<string, number> = {}) => ({ name, part, params, placement: at, children: [] });
    const built = buildScene(
      scene(
        [
          {
            name: "joy",
            part: "stick",
            params: {},
            placement: at,
            children: [child("x", "pot", { position: 0.9 }), child("y", "pot", { position: 0.5 }), child("sw", "switch")],
          },
        ],
        {
          parts: { ...parts, stick: stickPart, switch: partData("switch.glb") },
          params: [
            { ref: "@joy.x.position", unit: "1", above: 0, below: 1, start: 0.9 },
            { ref: "@joy.y.position", unit: "1", above: 0, below: 1, start: 0.5 },
          ],
        }
      ),
      new Map([...models, ["module.glb", body("pcb")], ["switch.glb", body("cap")]])
    );
    expect(built.errors).toEqual([]);
    const cap = built.root.getObjectByName("@joy.sw")?.getObjectByName("cap");
    if (cap === undefined) throw new Error("no cap");
    const capTurns = built.turns.filter((turn) => turn.node === cap);
    // The children's own values pose the cap when no frame says more, on the children's channels.
    expect(capTurns.map((turn) => [turn.channel, turn.value])).toEqual([
      [0, 0.9],
      [1, 0.5],
    ]);

    poseFrame(built, null, [], []);
    const still = new Vector3(0, 0, 1).applyQuaternion(cap.quaternion);
    expect(still.x).toBeCloseTo(Math.sin((24 * Math.PI) / 180));

    // A frame turns the cap about both axes: x at 1 is +30 deg about +Y, toward +X, and y at 0
    // is -30 deg about -X, toward -Y.
    poseFrame(built, frame([1, 0]), [], []);
    const tip = new Vector3(0, 0, 1).applyQuaternion(cap.quaternion);
    expect(tip.x).toBeCloseTo(0.5);
    expect(tip.y).toBeCloseTo(-Math.cos(Math.PI / 6) * 0.5);
  });

  test("a composite part's joint on a child's node the child lacks is an error on the part", () => {
    const stickPart = partData("module.glb", {
      joints: { tilt_x: { node: "sw/cap", turn: [0, 1, 0], range: 60, by: { param: "x.position", min: 0, max: 1 } } },
    });
    const built = buildScene(
      scene(
        [
          {
            name: "joy",
            part: "stick",
            params: {},
            placement: at,
            children: [{ name: "sw", part: "switch", params: {}, placement: at, children: [] }],
          },
        ],
        { parts: { ...parts, stick: stickPart, switch: partData("switch.glb") } }
      ),
      new Map([...models, ["module.glb", body("pcb")], ["switch.glb", body("lid")]])
    );
    expect(built.errors).toEqual(['@joy: the child joy.sw drew no node "cap" to turn']);
  });
});

/** A file of this repo, by its path from the repo root. Node runs the tests, and the viewer's
 * types leave Node's out. */
function repoFile(path: string): ArrayBuffer {
  const node = globalThis as unknown as {
    process: { getBuiltinModule(id: "node:fs"): { readFileSync(path: URL): Uint8Array } };
  };
  const bytes = node.process.getBuiltinModule("node:fs").readFileSync(new URL(`../../../${path}`, import.meta.url));
  return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer;
}

const MECHANICS = "packages/scene/tests/fixtures/mechanics/parts";

/** A flat link, 8 mm wide and 3 mm thick, from its pivot along +Y, as the scene's test arm and
 * link are drawn. */
function link(length: number): Group {
  const group = new Group();
  const mesh = new Mesh(new BoxGeometry(8, length + 8, 3), new MeshStandardMaterial({ color: GLB_COLOUR }));
  mesh.position.set(0, length / 2, 1.5);
  group.add(mesh);
  return group;
}

/** Where `point` of the instance `ref` lands in the scene's frame, in mm. */
function inScene(root: Group, ref: string, point: readonly [number, number, number]): number[] {
  const group = root.getObjectByName(ref);
  if (group === undefined) throw new Error(`no ${ref}`);
  root.updateMatrixWorld(true);
  return root.worldToLocal(group.localToWorld(new Vector3(...point))).toArray();
}

describe("mounted parts", () => {
  test("an arm on a servo's horn and a link on the arm's tip follow the horn to orbe's tip", async () => {
    const gltf = await new GLTFLoader().parseAsync(repoFile(`${MECHANICS}/test-servo/test-servo.glb`), "");
    const chain = new Map<string, Group | Error>([
      ["servo.glb", fromGltf(gltf, "servo.glb")],
      ["arm.glb", link(60)],
      ["link.glb", link(40)],
    ]);
    const horn = { node: "horn", turn: [0, 0, -1], range: 180, by: { param: "angle", min: 0, max: 180 } } as const;
    // The scene of packages/scene/tests/fixtures/mechanics/chain.jsonc as orbe sends it: each
    // `mount` is what mount.rs's `the_view_hangs_each_mounted_part_on_what_it_sits_on` reads.
    const built = buildScene(
      scene(
        [
          { name: "servo", part: "test-servo", params: {}, children: [], placement: { at: [-26.67, 86, 0], rotate: [0, 0, 30] } },
          {
            name: "arm",
            part: "test-arm",
            params: {},
            children: [],
            placement: { at: [-26.67, 86, 31], rotate: [0, 0, 30] },
            mount: { on: "servo", joint: "horn", frame: { at: [0, 0, 31], rotate: [0, 0, 0] } },
          },
          {
            name: "link",
            part: "test-link",
            params: {},
            children: [],
            placement: { at: [-56.67, 137.961524, 34], rotate: [0, 0, -15] },
            mount: { on: "arm", frame: { at: [0, 60, 3], rotate: [0, 0, -45] } },
          },
        ],
        {
          parts: {
            "test-servo": partData("servo.glb", { joints: { horn } }),
            "test-arm": partData("arm.glb"),
            "test-link": partData("link.glb"),
          },
          channels: { pins: [], leds: [], switches: [], pixels: [], horns: ["@servo"] },
        }
      ),
      chain
    );
    expect(built.errors).toEqual([]);
    expect(built.root.getObjectByName("@arm")?.parent?.name).toBe("horn");
    expect(built.root.getObjectByName("@link")?.parent?.name).toBe("@arm");
    // The link's tip, 1.5 mm into its 3 mm thickness, as mount.rs's chain tests place it.
    const rust: [number, [number, number, number]][] = [
      [0, [-117.26855727862905, 66.35276180410084, 35.5]],
      [6.157, [-118.85319056470155, 76.18307955582046, 35.5]],
      [62.715, [-85.66314267318712, 157.51168902519655, 35.5]],
      [90, [-46.31723819589917, 176.59855727862904, 35.5]],
      [173.178, [60.95331514346139, 116.269905731024, 35.5]],
      [180, [63.92855727862905, 105.64723819589918, 35.5]],
    ];
    for (const [deg, want] of rust) {
      poseFrame(built, { ...frame([]), horn_deg: [deg] }, [], []);
      const tip = inScene(built.root, "@link", [0, 40, 1.5]);
      for (const [k, value] of tip.entries()) expect(Math.abs(value - (want[k] ?? Number.NaN))).toBeLessThan(1e-9);
    }
    // With no frame the horn rests at 90 degrees, where the session placed each part.
    poseFrame(built, null, [], []);
    const rest = inScene(built.root, "@link", [0, 0, 0]);
    for (const [k, value] of rest.entries()) expect(value).toBeCloseTo([-56.67, 137.961524, 34][k] ?? Number.NaN, 5);
  });

  test("a part on a mount hangs under the part it sits on, and moves with it", () => {
    const built = buildScene(
      scene([
        { name: "base", part: "board", params: {}, children: [], placement: { at: [10, 0, 0], rotate: [0, 0, 0] } },
        {
          name: "top",
          part: "board",
          params: {},
          children: [],
          placement: { at: [11, 2, 3], rotate: [0, 0, 90] },
          mount: { on: "base", frame: { at: [1, 2, 3], rotate: [0, 0, 90] } },
        },
      ]),
      models
    );
    expect(built.errors).toEqual([]);
    const base = built.root.getObjectByName("@base");
    expect(built.root.getObjectByName("@top")?.parent).toBe(base);
    expect(inScene(built.root, "@top", [1, 0, 0]).map((v) => Math.round(v * 1e9) / 1e9)).toEqual([11, 3, 3]);
    base?.position.set(20, 0, 0);
    expect(inScene(built.root, "@top", [0, 0, 0]).map((v) => Math.round(v * 1e9) / 1e9)).toEqual([21, 2, 3]);
  });

  test("a mount the viewer cannot hang is an error on that part, which stays where it was placed", () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const placed = { at: [5, 0, 0], rotate: [0, 0, 0] } as const;
    const frameAt = { at: [0, 0, 0], rotate: [0, 0, 0] } as const;
    const built = buildScene(
      scene([
        { name: "a", part: "board", params: {}, children: [], placement: at, mount: { on: "b", frame: frameAt } },
        { name: "b", part: "board", params: {}, children: [], placement: at, mount: { on: "a", frame: frameAt } },
        { name: "c", part: "board", params: {}, children: [], placement: placed, mount: { on: "nope", frame: frameAt } },
        { name: "d", part: "pot", params: {}, children: [], placement: placed, mount: { on: "a", joint: "knob", frame: frameAt } },
        { name: "e", part: "pot", params: {}, children: [], placement: placed, mount: { on: "d", joint: "shaft", frame: frameAt } },
      ]),
      models
    );
    expect(built.errors).toEqual([
      "@b: it sits on @a, which sits on it",
      "@c: the scene has no part @nope to mount it on",
      '@d: @a has no joint "knob"',
      '@e: @d has no joint "shaft"',
    ]);
    expect(built.root.getObjectByName("@c")?.parent).toBe(built.root);
    expect(inScene(built.root, "@c", [0, 0, 0])).toEqual([5, 0, 0]);
  });
});

describe("a printed part checked by its mesh", () => {
  test("build123d's export of a box in one compound reads at its true size and turn", async () => {
    const gltf = await new GLTFLoader().parseAsync(repoFile(`${MECHANICS}/test-case/test-case.glb`), "");
    const box = new Box3().setFromObject(fromGltf(gltf, "test-case.glb"));
    // model.py's block, 40 x 30 x 20 mm from (5, -10, 0) in the part frame.
    const got = [...box.min.toArray(), ...box.max.toArray()];
    for (const [k, want] of [5, -10, 0, 45, 20, 20].entries()) expect(Math.abs((got[k] ?? Number.NaN) - want)).toBeLessThan(1e-3);
  });

  /** Two pins 40 mm apart joined by a jumper, inside a 100 x 60 x 50 mm case drawn as `fit`
   * says, or with no case. */
  function cased(fit: "mesh" | undefined | null) {
    const shell = new Group();
    const mesh = new Mesh(new BoxGeometry(100, 60, 50), new MeshStandardMaterial({ color: GLB_COLOUR }));
    mesh.name = "shell";
    mesh.position.set(20, 0, 25);
    shell.add(mesh);
    const lead = { lead: 1, node: "pin", also: [], at: [0, 0, 1], axis: [0, 0, 1], kind: "leg" } as const;
    const pin = partData("pin.glb", { anchors: [lead], leads: { a: [1] } });
    const instances: Instance[] = [
      { name: "p1", part: "pin", params: {}, children: [], placement: { at: [0, 0, 5], rotate: [0, 0, 0] } },
      { name: "p2", part: "pin", params: {}, children: [], placement: { at: [40, 0, 5], rotate: [0, 0, 0] } },
    ];
    if (fit !== null) instances.push({ name: "case", part: "case", params: {}, children: [], placement: at });
    return buildScene(
      scene(instances, {
        parts: { ...parts, pin, case: partData("case.glb", fit === undefined || fit === null ? {} : { fit }) },
        wires: [{ ends: ["p1.a", "p2.a"], kind: "jumper" }],
      }),
      new Map([...models, ["pin.glb", body("pin")], ["case.glb", shell]])
    );
  }

  test("it draws see-through, and a jumper inside it routes as if it were not there", () => {
    const top = (built: ReturnType<typeof cased>) => Math.max(...(built.wires[0]?.path.points ?? []).map((point) => point[1]));
    const open = cased(null);
    const solid = cased(undefined);
    const printed = cased("mesh");
    expect([open.errors, solid.errors, printed.errors]).toEqual([[], [], []]);
    expect(top(solid)).toBeGreaterThan(50);
    expect(top(printed)).toBe(top(open));
    const shell = printed.root.getObjectByName("@case")?.getObjectByName("shell");
    if (!(shell instanceof Mesh) || !(shell.material instanceof MeshStandardMaterial)) throw new Error("no shell");
    expect([shell.material.transparent, shell.material.opacity, shell.material.depthWrite]).toEqual([true, SEE_THROUGH_OPACITY, false]);
    const drawn = solid.root.getObjectByName("@case")?.getObjectByName("shell") as Mesh<BoxGeometry, MeshStandardMaterial>;
    expect([drawn.material.transparent, drawn.material.opacity]).toEqual([false, 1]);
    // The case still frames the camera.
    expect(printed.boxes.length).toBe(open.boxes.length + 1);
  });

  test("the view bar's toggle draws it solid and see-through again, and nothing else", () => {
    const printed = cased("mesh");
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
    // A scene with no printed part has nothing for the toggle to change.
    expect(cased(undefined).printed).toEqual([]);
    expect(cased(null).printed).toEqual([]);
  });
});

