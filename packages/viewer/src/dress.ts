// Gives each material of a scene the finish of what it is made of, and the light a look reads:
// rounded edges, the shade of what stands around, and the glow of lit LEDs.
import { BackSide, Color, Euler, type IUniform, Mesh, MeshStandardMaterial, type Object3D, type Texture, Vector3, Vector4 } from "three";
import { withCreases } from "./creases";
import { tagOf } from "./draw";
import type { Look } from "./look";
import { type Relief, RELIEF_GLSL, RELIEF_LAYER } from "./relief";

/** How a surface takes light. A model gives every plastic one roughness and every metal another,
 * so an LED, a chip and a cable all shine alike without this. */
export interface Finish {
  readonly rough: number;
  /** A tint over the model's colour, or undefined to keep it. */
  readonly colour?: string;
  readonly room?: number;
  /** A lens is lighter toward its rim, as light passes through less plastic there. */
  readonly lens?: boolean;
  /** Fibres in the board. */
  readonly fibre?: number;
  readonly metal?: number;
}

/** Gives `material` a finish of its own, for a thing that is no part. */
export function finished<M extends MeshStandardMaterial>(material: M, finish: Finish): M {
  material.userData.orbeFinish = finish;
  return material;
}

/** The finish of a material, from the part it is on and the colour and metal its model gives. */
export function finishOf(part: string, name: string, colour: Color, metal: boolean): Finish {
  const light = 0.2126 * colour.r + 0.7152 * colour.g + 0.0722 * colour.b;
  const dark = light < 0.035;
  if (metal) {
    if (name === "copper") return { rough: 0.42, colour: "#cf8a67", metal: 0.8 };
    if (name === "pads") return { rough: 0.24, colour: "#d9d6cd", metal: 1 };
    if (colour.r > colour.b * 3) return { rough: 0.24, metal: 1 };
    if (/crystal|motor|usb/.test(part)) return { rough: 0.3, colour: "#d4d6d9", room: 1.25 };
    return { rough: 0.24, colour: "#dcdcda", room: 1.35 };
  }
  if (/^(led|rgb)/.test(part)) return { rough: 0.08, lens: true, room: 1.2 };
  if (name === "holes") return { rough: 0.9, room: 0.4 };
  if (name === "silk") return { rough: 0.7 };
  if (name === "board" && /strip|perf/.test(part)) return { rough: 0.6, fibre: 0.12 };
  if (name === "board") return { rough: 0.26, colour: "#1c5a38" };
  if (name === "copper") return { rough: 0.26, colour: "#4fa870" };
  if (name === "edge") return { rough: 0.8, fibre: 0.2 };
  if (/breadboard/.test(part)) return { rough: 0.44 };
  if (/board|devkit|oled|gy-|hc-|module/.test(part) && !dark && light < 0.25) return { rough: 0.24 };
  if (dark && /mega|qfp|dip|sot|soic|hc\d|esp32|ch340|cp21/.test(part)) return { rough: 0.62, colour: "#1f2023" };
  if (dark && /cable/.test(part)) return { rough: 0.58, colour: "#202124" };
  if (dark && /header/.test(part)) return { rough: 0.42, colour: "#1a1b1d" };
  if (/resistor/.test(part)) return { rough: 0.3 };
  if (/capacitor|thermistor/.test(part)) return { rough: 0.34 };
  if (/servo/.test(part)) return { rough: 0.22 };
  return { rough: 0.45 };
}

interface Kept {
  readonly colour: Color;
  readonly rough: number;
  readonly metal: number;
  readonly room: number;
}

/** What every dressed material shares, so a change of theme sets one value. */
export interface Shared {
  readonly uEdgeMm: IUniform<number>;
  readonly uInk: IUniform<Color>;
  readonly uKeyFrom: IUniform<Vector3>;
  readonly uKeyLight: IUniform<Color>;
  readonly uShadeTint: IUniform<Color>;
  readonly uRoomSide: IUniform<Color>;
  readonly uRoomUp: IUniform<Color>;
  readonly uRoomDown: IUniform<Color>;
  /** Which way is up in the room, as it turns with the camera. */
  readonly uRoomAxis: IUniform<Vector3>;
  /** How high the camera stands over the table: 0 in its plane, less than 0 below it. */
  readonly uHeight: IUniform<number>;
  /** How much of its usual light the bench has now. */
  readonly uDay: IUniform<number>;
  /** Each lamp's direction, and the share of the sky it fills. */
  readonly uLampAt: IUniform<Vector4[]>;
  readonly uLampLight: IUniform<Color[]>;
}

export const shared: Shared = {
  uEdgeMm: { value: 0.22 },
  uInk: { value: new Color("#1b1e26") },
  uKeyFrom: { value: new Vector3(0, 1, 0) },
  uKeyLight: { value: new Color() },
  uShadeTint: { value: new Color("#8c93ad") },
  uRoomSide: { value: new Color() },
  uRoomUp: { value: new Color() },
  uRoomDown: { value: new Color() },
  uRoomAxis: { value: new Vector3(0, 1, 0) },
  uHeight: { value: 1 },
  uDay: { value: 1 },
  uLampAt: { value: [new Vector4(), new Vector4(), new Vector4()] },
  uLampLight: { value: [new Color(), new Color(), new Color()] },
};

/** How the room every material mirrors is turned. */
export const roomEuler = new Euler();

const COMMON_GLSL = `
  varying vec3 vLookWorld;
  #ifdef LOOK_EDGES
    varying vec3 vCrease;
    uniform float uEdgeMm;
  #endif
  #ifdef LOOK_DRILL
    varying vec2 vDrill; varying vec3 vDrillEye;
    /** What shows inside a drilled hole: its wall, to the board's depth, then the dark below. */
    vec3 lookDrill(vec3 wall, vec3 deep) {
      vec3 dir = normalize(vDrillEye); float mm = length(vec2(length(dFdx(vLookWorld)), length(dFdy(vLookWorld)))) / max(length(vec2(length(dFdx(vDrill)), length(dFdy(vDrill)))), 1e-5);
      vec2 run = dir.xy / max(abs(dir.z), 0.05); float a = dot(run, run), b = dot(vDrill, run), c = dot(vDrill, vDrill) - 1.0;
      float depth = a < 1e-6 ? 99.0 : (-b + sqrt(max(b * b - a * c, 0.0))) / a * mm;
      return mix(wall * mix(0.6, 0.1, clamp(depth / 1.3, 0.0, 1.0)), deep, step(1.6, depth));
    }
  #endif
  vec3 lookWorldNormal(vec3 n) { return normalize((vec4(n, 0.0) * viewMatrix).xyz); }
  float lookHash(vec2 p) { return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453); }
`;

/** The room as a formula, for a computer without a graphics chip: each surface asks for its light
 * without reading an image. `spread` is how wide a surface looks around, as a share of the sky. */
const ROOM_GLSL = `
  #ifdef LOOK_ROOM
    uniform vec3 uRoomSide; uniform vec3 uRoomUp; uniform vec3 uRoomDown; uniform vec3 uRoomAxis; uniform vec4 uLampAt[3]; uniform vec3 uLampLight[3]; uniform float uRoom;
    vec3 lookWalls(float y) { return y > 0.0 ? mix(uRoomSide, uRoomUp, y) : mix(uRoomSide, uRoomDown, min(1.0, -2.5 * y)); }
    vec3 lookDiffuse(vec3 n) {
      vec3 sum = lookWalls(dot(n, uRoomAxis) * 0.6);
      for (int k = 0; k < 3; k++) sum += uLampLight[k] * uLampAt[k].w * 2.0 * max(0.12 + 0.88 * dot(n, uLampAt[k].xyz), 0.0);
      return sum * uRoom;
    }
    vec3 lookMirror(vec3 r, float rough) {
      vec3 sum = lookWalls(dot(r, uRoomAxis));
      float lobe = rough * rough * 0.5 + 0.004;
      for (int k = 0; k < 3; k++) {
        float wide = uLampAt[k].w + lobe; float off = (1.0 - dot(r, uLampAt[k].xyz)) / wide;
        sum += uLampLight[k] * (uLampAt[k].w / wide) * (1.0 - smoothstep(0.55, 1.6, off));
      }
      return sum * uRoom;
    }
  #endif
`;

/** Rounds the normal toward each sharp outer edge, over a fifth of a millimetre or a pixel. */
const EDGE_GLSL = `
  float lookEdge = 0.0;
  #ifdef LOOK_EDGES
    float crease = min(vCrease.x, min(vCrease.y, vCrease.z));
    if (crease < 50.0) {
      vec3 across = dFdx(vViewPosition), down = dFdy(vViewPosition);
      vec3 r1 = cross(down, normal), r2 = cross(normal, across);
      float det = dot(across, r1);
      vec3 away = (r1 * dFdx(crease) + r2 * dFdy(crease)) * sign(det) / max(abs(det), 1e-9);
      float px = max(length(across), length(down));
      float round = max(uEdgeMm, px * 0.9);
      lookEdge = 1.0 - smoothstep(0.0, round, crease);
      #ifndef LOOK_DRAWN
        // An edge thinner than a pixel catches only its share of the light, or it sparkles.
        normal = normalize(normal - normalize(away + 1e-6) * lookEdge * 0.85 * clamp(1.6 * uEdgeMm / px, 0.0, 1.0));
      #endif
    }
  #endif
`;

const DRAWN_GLSL = `
  {
    vec3 world = lookWorldNormal(normal);
    float lit = smoothstep(0.02, 0.16, dot(world, uKeyFrom)) * getShadowMask();
    float sky = lookShade(vLookWorld, world);
    vec3 flat_ = diffuseColor.rgb * mix(uShadeTint, vec3(1.06), min(lit, smoothstep(0.25, 0.62, sky)));
    float facing = abs(dot(normal, normalize(vViewPosition)));
    vec2 slope = fwidth(vViewPosition.xy);
    float px = max(slope.x, slope.y);
    float rim = 1.0 - smoothstep(0.16, 0.3, facing);
    float shine = metalness * smoothstep(0.55, 0.9, dot(world, normalize(uKeyFrom + vec3(0.0, 0.4, 0.5))));
    flat_ = mix(flat_, vec3(1.0), shine * 0.55);
    float inked = max(lookEdge, rim * 0.8) * clamp(0.28 / px, 0.25, 0.9);
    float level = dot(diffuseColor.rgb, vec3(0.3, 0.6, 0.1));
    vec3 line = level < 0.05 ? mix(uInk, vec3(0.32), 0.75) : uInk;
    flat_ = mix(flat_, line, inked) + totalEmissiveRadiance + lookGlow(vLookWorld) * diffuseColor.rgb * 0.8;
    gl_FragColor = vec4(flat_, diffuseColor.a);
  }
`;

/** All of a surface's light in one step, for a computer without a graphics chip: the lamp, the room
 * and their gloss, with the usual short fits in place of the full sums. */
const SHORT_GLSL = `
  {
    vec3 n = lookWorldNormal(normal);
    vec3 v = lookWorldNormal(normalize(vViewPosition));
    float sky = lookShade(vLookWorld, n);
    float toLamp = max(dot(n, uKeyFrom), 0.0);
    vec3 lamp = toLamp > 0.0 ? uKeyLight * toLamp * RECIPROCAL_PI * getShadowMask() : vec3(0.0);
    float rough = clamp(roughnessFactor, 0.05, 1.0);
    vec3 base = mix(vec3(0.04), diffuseColor.rgb, metalnessFactor);
    vec3 body = diffuseColor.rgb * (1.0 - metalnessFactor);
    vec3 sum = body * (lookDiffuse(n) * sky + lamp * mix(sky, 1.0, 0.6)) + lookGlow(vLookWorld) * diffuseColor.rgb * (1.0 - 0.75 * metalnessFactor) * (0.6 + 0.4 * n.y) * mix(sky, 1.0, 0.5);
    vec4 r = rough * vec4(-1.0, -0.0275, -0.572, 0.022) + vec4(1.0, 0.0425, 1.04, -0.04);
    float a004 = min(r.x * r.x, exp2(-9.28 * max(dot(n, v), 0.0))) * r.x + r.y;
    vec2 share = vec2(-1.04, 1.04) * a004 + r.zw;
    sum += (base * share.x + share.y) * lookMirror(reflect(-v, n), rough) * mix(sky, 1.0, 0.25);
    vec3 h = normalize(v + uKeyFrom); float nh = max(dot(n, h), 0.0); float lh = max(dot(uKeyFrom, h), 0.0); float a2 = rough * rough * rough * rough;
    float d = nh * nh * (a2 - 1.0) + 1.00001;
    sum += lamp * base * min(a2 / (d * d * max(0.1, lh * lh) * (rough * 4.0 + 2.0)), 60.0);
    gl_FragColor = vec4(sum + totalEmissiveRadiance, diffuseColor.a);
  }
`;

const patched = new WeakSet<MeshStandardMaterial>();

/** Dresses every mesh under `root` for `look`. */
export function dress(root: Object3D, look: Look, room: Texture | null, relief: Relief, glowing: ReadonlySet<MeshStandardMaterial>, millimetre: number): void {
  const has = (trait: Parameters<Look["traits"]["has"]>[0]) => look.traits.has(trait);
  const drawn = look.id === "drawn" && has("light");
  const visit = (object: Object3D, part: string) => {
    const tag = tagOf(object);
    const own = tag?.instance === undefined ? part : ((object.userData.orbePart as string | undefined) ?? part);
    if (object instanceof Mesh) {
      object.castShadow = true;
      object.receiveShadow = true;
      if (object.visible && object.userData.lookHeld !== true) object.layers.enable(RELIEF_LAYER);
      const edged = has("edges") && object.userData.lookSmooth !== true;
      // A wire that is drawn anew brings a geometry this has not seen.
      if (object.userData.orbeWorn !== object.geometry) object.userData.orbeSharp = object.geometry;
      object.geometry = edged ? withCreases(object.userData.orbeSharp, millimetre) : object.userData.orbeSharp;
      object.userData.orbeWorn = object.geometry;
      const materials = Array.isArray(object.material) ? object.material : [object.material];
      for (const material of materials) if (material instanceof MeshStandardMaterial) paint(material, own, edged, object.geometry.getAttribute("uv") !== undefined);
    }
    for (const child of object.children) visit(child, own);
  };
  const paint = (material: MeshStandardMaterial, part: string, edged: boolean, drilled: boolean) => {
    const kept: Kept = (material.userData.orbeKept ??= { colour: material.color.clone(), rough: material.roughness, metal: material.metalness, room: 1 });
    const isGlow = glowing.has(material);
    const isScreen = material.emissiveMap !== null || (kept.colour.r === 0 && kept.colour.g === 0 && kept.colour.b === 0);
    material.shadowSide = BackSide;
    const chip = look.tier === "full";
    material.envMap = chip || !has("light") ? room : null;
    material.envMapRotation = roomEuler;
    material.roughness = kept.rough;
    material.metalness = kept.metal;
    if (!isGlow) material.color.copy(kept.colour);
    const metal = kept.metal >= 0.5;
    const finish: Finish = has("finish") ? ((material.userData.orbeFinish as Finish | undefined) ?? (isScreen ? { rough: 0.07, room: 0.7 } : finishOf(part, material.name, kept.colour, metal))) : { rough: kept.rough };
    material.roughness = finish.rough;
    if (finish.metal !== undefined) material.metalness = finish.metal;
    if (finish.colour !== undefined && !isGlow) material.color.set(finish.colour);
    const share = finish.room ?? 1;
    material.userData.orbeShine = share;
    material.envMapIntensity = has("light") ? share : (metal ? 0.42 : 0.18) * share;
    roomOf(material).value = material.envMapIntensity;
    const defines: Record<string, string> = {};
    if (!chip && has("light") && !drawn) defines.LOOK_ROOM = "";
    if (material.name === "holes" && has("boards") && drilled) defines.LOOK_DRILL = kept.colour.r > 0 && /strip|perf/.test(part) ? "vec3(0.42, 0.24, 0.09)" : "vec3(0.62, 0.6, 0.55)";
    if (edged) defines.LOOK_EDGES = "";
    if (has("contact") || drawn) defines.LOOK_RELIEF = "";
    if (finish.lens === true || (isGlow && has("finish"))) defines.LOOK_LENS = "";
    if (finish.fibre !== undefined) defines.LOOK_FIBRE = finish.fibre.toFixed(2);
    if (drawn) defines.LOOK_DRAWN = "";
    material.defines = { STANDARD: "", ...defines };
    patch(material, relief);
    material.needsUpdate = true;
  };
  visit(root, "");
}

/** Puts the light of another room on what {@link dress} dressed, which compiles nothing. */
export function relight(root: Object3D, room: Texture | null, strength: number): void {
  root.traverse((object) => {
    if (!(object instanceof Mesh)) return;
    for (const material of Array.isArray(object.material) ? object.material : [object.material]) {
      if (!(material instanceof MeshStandardMaterial) || material.userData.orbeShine === undefined) continue;
      material.envMap = room;
      material.envMapIntensity = (material.userData.orbeShine as number) * strength;
      roomOf(material).value = material.envMapIntensity;
    }
  });
}

const roomOf = (material: MeshStandardMaterial): IUniform<number> => (material.userData.orbeRoom ??= { value: 0 });

/** Adds the look's light to `material`'s shader. Its defines choose which parts run. */
function patch(material: MeshStandardMaterial, relief: Relief): void {
  if (patched.has(material)) return;
  patched.add(material);
  material.customProgramCacheKey = () => `look:${Object.entries(material.defines ?? {}).join(";")}`;
  material.onBeforeCompile = (shader) => {
    Object.assign(shader.uniforms, relief.uniforms, shared, { uRoom: roomOf(material) });
    shader.vertexShader = shader.vertexShader
      .replace("#include <common>", `#include <common>\nvarying vec3 vLookWorld;\n#ifdef LOOK_EDGES\nattribute vec3 crease; varying vec3 vCrease;\n#endif\n#ifdef LOOK_DRILL\nvarying vec2 vDrill; varying vec3 vDrillEye;\n#endif`)
      .replace(
        "#include <project_vertex>",
        `#include <project_vertex>
        vec4 lookAt = vec4(transformed, 1.0);
        #ifdef USE_INSTANCING
          lookAt = instanceMatrix * lookAt;
        #endif
        vLookWorld = (modelMatrix * lookAt).xyz;
        #ifdef LOOK_DRILL
          vDrill = uv; vDrillEye = position - (inverse(modelViewMatrix) * vec4(0.0, 0.0, 0.0, 1.0)).xyz;
          if (projectionMatrix[2][3] == 0.0) vDrillEye = (inverse(modelViewMatrix) * vec4(0.0, 0.0, -1.0, 0.0)).xyz;
        #endif
        #ifdef LOOK_EDGES
          vCrease = crease;
        #endif`
      );
    shader.fragmentShader = shader.fragmentShader
      .replace("#include <common>", `#include <common>\n${COMMON_GLSL}\n${ROOM_GLSL}\n${RELIEF_GLSL}\nuniform vec3 uInk; uniform vec3 uKeyFrom; uniform vec3 uKeyLight; uniform vec3 uShadeTint;`)
      .replace("#include <shadowmap_pars_fragment>", "#include <shadowmap_pars_fragment>\n#if defined(LOOK_DRAWN) || defined(LOOK_ROOM)\n#include <shadowmask_pars_fragment>\n#endif")
      .replace(
        "#include <color_fragment>",
        `#include <color_fragment>
        #ifdef LOOK_DRILL
          diffuseColor.rgb = lookDrill(LOOK_DRILL, vec3(0.006));
        #endif
        #ifdef LOOK_FIBRE
          { vec2 at = vLookWorld.xz; float weave = lookHash(floor(at * vec2(1.3, 9.0))) * 0.5 + lookHash(floor(at * vec2(7.0, 0.9)) + 7.0) * 0.5;
            diffuseColor.rgb *= 1.0 + LOOK_FIBRE * (weave - 0.5) * 2.0 * clamp(0.12 / max(fwidth(at.x), 1e-4), 0.0, 1.0); }
        #endif`
      )
      .replace(
        "#include <normal_fragment_maps>",
        `#include <normal_fragment_maps>
        ${EDGE_GLSL}
        #ifdef LOOK_LENS
          { float facing = abs(dot(normal, normalize(vViewPosition)));
            float peak = max(emissive.r, max(emissive.g, emissive.b));
            if (peak > 0.0) { vec3 hue = emissive / peak; vec3 deep = hue * hue; float core = pow(facing, 5.0);
              totalEmissiveRadiance = peak * mix(deep * mix(0.5, 1.15, facing), mix(deep, hue + 0.2, 0.5) * 1.5, core); }
            diffuseColor.rgb *= mix(2.3, 0.85, facing); }
        #endif`
      )
      .replace(
        "#include <emissivemap_fragment>",
        `#include <emissivemap_fragment>
        #if defined(LOOK_DRAWN)
          ${DRAWN_GLSL}
        #elif defined(LOOK_ROOM)
          ${SHORT_GLSL}
        #else`
      )
      .replace("#include <dithering_fragment>", "#include <dithering_fragment>\n#endif")
      .replace(
        "#include <aomap_fragment>",
        `#include <aomap_fragment>
        #ifdef LOOK_RELIEF
          { vec3 world = lookWorldNormal(geometryNormal);
            float sky = lookShade(vLookWorld, world);
            reflectedLight.indirectDiffuse *= sky;
            reflectedLight.indirectSpecular *= mix(sky, 1.0, 0.25);
            reflectedLight.directDiffuse *= mix(sky, 1.0, 0.6);
            reflectedLight.indirectDiffuse += lookGlow(vLookWorld) * diffuseColor.rgb * (1.0 - 0.75 * metalness) * (0.6 + 0.4 * world.y) * mix(sky, 1.0, 0.5); }
        #endif`
      );
  };
}
