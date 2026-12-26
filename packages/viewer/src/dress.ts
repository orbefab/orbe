// Gives each material of a scene the finish of what it is made of, and the light a look reads:
// rounded edges, the shade of what stands around, and the glow of lit LEDs.
import { BackSide, Color, type IUniform, Mesh, MeshStandardMaterial, type Object3D, type Texture, Vector3 } from "three";
import { withCreases } from "./creases";
import { tagOf } from "./draw";
import { type Look, stageOf } from "./look";
import { type Relief, RELIEF_GLSL, RELIEF_LAYER } from "./relief";

/** How a surface takes light. A model gives every plastic one roughness and every metal another,
 * so an LED, a chip and a cable all shine alike without this. */
interface Finish {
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

/** The finish of a material, from the part it is on and the colour and metal its model gives. */
export function finishOf(part: string, name: string, colour: Color, metal: boolean): Finish {
  const light = 0.2126 * colour.r + 0.7152 * colour.g + 0.0722 * colour.b;
  const dark = light < 0.035;
  if (metal) {
    if (name === "copper") return { rough: 0.42, colour: "#cf8a67", metal: 0.8 };
    if (name === "pads") return { rough: 0.24, colour: "#d9d6cd", metal: 1 };
    if (colour.r > colour.b * 3) return { rough: 0.24, metal: 1 };
    if (/crystal|motor|usb/.test(part)) return { rough: 0.3, colour: "#cfd1d4" };
    return { rough: 0.2, colour: "#d6d5d2" };
  }
  if (/^(led|rgb)/.test(part)) return { rough: 0.08, lens: true, room: 1.2 };
  if (name === "holes") return { rough: 0.9, room: 0.4 };
  if (name === "silk") return { rough: 0.7 };
  if (name === "board" && /strip|perf/.test(part)) return { rough: 0.6, fibre: 0.12 };
  if (name === "board") return { rough: 0.26, colour: "#1c5a38" };
  if (name === "copper") return { rough: 0.26, colour: "#3a8a58" };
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
  readonly uShadeTint: IUniform<Color>;
}

export const shared: Shared = {
  uEdgeMm: { value: 0.22 },
  uInk: { value: new Color("#1b1e26") },
  uKeyFrom: { value: new Vector3(0, 1, 0) },
  uShadeTint: { value: new Color("#8c93ad") },
};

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
      return mix(wall * mix(0.95, 0.25, clamp(depth / 1.6, 0.0, 1.0)), deep, step(1.6, depth));
    }
  #endif
  vec3 lookWorldNormal(vec3 n) { return normalize((vec4(n, 0.0) * viewMatrix).xyz); }
  float lookHash(vec2 p) { return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453); }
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
        normal = normalize(normal - normalize(away + 1e-6) * lookEdge * 0.85);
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
    return;
  }
`;

const patched = new WeakSet<MeshStandardMaterial>();

/** Dresses every mesh under `root` for `look`. */
export function dress(root: Object3D, look: Look, room: Texture, relief: Relief, glowing: ReadonlySet<MeshStandardMaterial>, millimetre: number): void {
  const has = (trait: Parameters<Look["traits"]["has"]>[0]) => look.traits.has(trait);
  const drawn = look.id === "drawn" && has("light");
  const visit = (object: Object3D, part: string) => {
    const tag = tagOf(object);
    const own = tag?.instance === undefined ? part : ((object.userData.orbePart as string | undefined) ?? part);
    if (object instanceof Mesh) {
      object.castShadow = true;
      object.receiveShadow = true;
      if (object.visible) object.layers.enable(RELIEF_LAYER);
      const edged = has("edges") && object.userData.lookSmooth !== true;
      object.userData.orbeSharp ??= object.geometry;
      object.geometry = edged ? withCreases(object.userData.orbeSharp, millimetre) : object.userData.orbeSharp;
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
    material.envMap = room;
    material.roughness = kept.rough;
    material.metalness = kept.metal;
    if (!isGlow) material.color.copy(kept.colour);
    const metal = kept.metal >= 0.5;
    const finish: Finish = has("finish") ? (isScreen ? { rough: 0.07, room: 0.7 } : finishOf(part, material.name, kept.colour, metal)) : { rough: kept.rough };
    material.roughness = finish.rough;
    if (finish.metal !== undefined) material.metalness = finish.metal;
    if (finish.colour !== undefined && !isGlow) material.color.set(finish.colour);
    material.envMapIntensity = (has("light") ? stageOf(look).room : metal ? 0.42 : 0.18) * (finish.room ?? 1);
    const defines: Record<string, string> = {};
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

/** Adds the look's light to `material`'s shader. Its defines choose which parts run. */
function patch(material: MeshStandardMaterial, relief: Relief): void {
  if (patched.has(material)) return;
  patched.add(material);
  material.customProgramCacheKey = () => `look:${Object.entries(material.defines ?? {}).join(";")}`;
  material.onBeforeCompile = (shader) => {
    Object.assign(shader.uniforms, relief.uniforms, shared);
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
      .replace("#include <common>", `#include <common>\n${COMMON_GLSL}\n${RELIEF_GLSL}\nuniform vec3 uInk; uniform vec3 uKeyFrom; uniform vec3 uShadeTint;`)
      .replace("#include <shadowmap_pars_fragment>", "#include <shadowmap_pars_fragment>\n#ifdef LOOK_DRAWN\n#include <shadowmask_pars_fragment>\n#endif")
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
              totalEmissiveRadiance = peak * mix(deep * mix(0.5, 1.15, facing), mix(deep, hue + 0.35, 0.55) * 1.5, core); }
            diffuseColor.rgb *= mix(2.3, 0.85, facing); }
        #endif`
      )
      .replace(
        "#include <emissivemap_fragment>",
        `#include <emissivemap_fragment>
        #ifdef LOOK_DRAWN
          ${DRAWN_GLSL}
        #endif`
      )
      .replace(
        "#include <aomap_fragment>",
        `#include <aomap_fragment>
        #ifdef LOOK_RELIEF
          { vec3 world = lookWorldNormal(geometryNormal);
            float sky = lookShade(vLookWorld, world);
            reflectedLight.indirectDiffuse *= sky;
            reflectedLight.indirectSpecular *= mix(sky, 1.0, 0.25);
            reflectedLight.directDiffuse *= mix(sky, 1.0, 0.6);
            reflectedLight.indirectDiffuse += lookGlow(vLookWorld) * diffuseColor.rgb * (0.6 + 0.4 * world.y) * mix(sky, 1.0, 0.5); }
        #endif`
      );
  };
}
