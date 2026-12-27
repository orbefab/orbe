// The shade where things touch. The build's heights, seen from straight above, say how much of the
// sky the things around a point hide, so a part sits on its board and a board on its desk. The
// picture of the heights is drawn once for a scene, without what moves in it, and each surface reads
// it twice, so it is cheap without a graphics card too, where shading the whole screen is not.
import {
  type Camera,
  Color,
  HalfFloatType,
  LinearMipmapNearestFilter,
  type Material,
  OrthographicCamera,
  RGFormat,
  type Scene,
  ShaderMaterial,
  Vector3,
  Vector4,
  type WebGLRenderer,
  WebGLRenderTarget,
} from "three";
import type { Box } from "./camera-frame";

/** The render layer of what casts shade. */
export const SHADE_LAYER = 14;
const MARGIN_MM = 30;

export class Shade {
  /** `uShadeAt` is the least x and z of the picture, one over its size, and how many times its
   * pixels halve to be 1 mm. `uShadeRise` is the height that reads 0 and one over the mm that read
   * 1. */
  readonly uniforms = { uHeights: { value: null as unknown }, uShadeAt: { value: new Vector4() }, uShadeRise: { value: new Vector3() } };
  private readonly camera = new OrthographicCamera();
  private readonly target: WebGLRenderTarget;
  /** Height and height squared, whose averages say how the heights spread around a point. */
  private readonly heights = new ShaderMaterial({
    uniforms: { uShadeRise: this.uniforms.uShadeRise },
    vertexShader: "varying float vY; void main() { vec4 at = modelMatrix * vec4(position, 1.0); vY = at.y; gl_Position = projectionMatrix * viewMatrix * at; }",
    fragmentShader: "uniform vec3 uShadeRise; varying float vY; void main() { float h = (vY - uShadeRise.x) * uShadeRise.y; gl_FragColor = vec4(h, h * h, 0.0, 1.0); }",
  });

  constructor(private readonly px: number) {
    this.target = new WebGLRenderTarget(px, px, { format: RGFormat, type: HalfFloatType, minFilter: LinearMipmapNearestFilter, generateMipmaps: true });
    this.uniforms.uHeights.value = this.target.texture;
    this.camera.layers.set(SHADE_LAYER);
  }

  /** Covers `box`, everything drawn, with the floor at `floor`. */
  cover({ min, max }: Box, floor: number): void {
    const wide = Math.max(max[0] - min[0], max[2] - min[2]) + 2 * MARGIN_MM;
    const [x, z] = [(min[0] + max[0]) / 2, (min[2] + max[2]) / 2];
    Object.assign(this.camera, { left: -wide / 2, right: wide / 2, top: -wide / 2, bottom: wide / 2, near: 1, far: 2000 });
    this.camera.position.set(x, 1000, z);
    this.camera.up.set(0, 0, -1);
    this.camera.lookAt(x, 0, z);
    this.camera.updateProjectionMatrix();
    this.uniforms.uShadeAt.value.set(x - wide / 2, z - wide / 2, 1 / wide, Math.log2(this.px / wide));
    this.uniforms.uShadeRise.value.set(floor, 1 / Math.max(max[1] - floor, 10), 0);
  }

  draw(gl: WebGLRenderer, scene: Scene): void {
    const kept = { background: scene.background, colour: gl.getClearColor(new Color()), alpha: gl.getClearAlpha(), target: gl.getRenderTarget() };
    scene.background = null;
    scene.overrideMaterial = this.heights;
    gl.setClearColor(0x000000, 1);
    gl.setRenderTarget(this.target);
    gl.clear();
    gl.render(scene, this.camera as Camera);
    gl.setRenderTarget(kept.target);
    gl.setClearColor(kept.colour, kept.alpha);
    scene.overrideMaterial = null;
    scene.background = kept.background;
  }

  dispose(): void {
    this.target.dispose();
    this.heights.dispose();
  }
}

const GLSL = `
uniform sampler2D uHeights; uniform vec4 uShadeAt; uniform vec3 uShadeRise; varying vec3 vShadeAt;
// How much of what lies within about mm of here stands above here, 0 to 1.
float hidden(vec3 n, float mm) {
  vec2 m = textureLod(uHeights, (vShadeAt.xz + n.xz * mm * 0.6 - uShadeAt.xy) * uShadeAt.z, uShadeAt.w + log2(mm)).rg;
  float y = (vShadeAt.y - uShadeRise.x) * uShadeRise.y;
  float s = sqrt(max(m.y - m.x * m.x, 1e-6)); float z = (m.x - y) / s;
  float over = s * 0.3989 * exp(-0.5 * z * z) + (m.x - y) / (1.0 + exp(-1.7 * z));
  return over / (over + mm * 0.9 * uShadeRise.y);
}`;

/** What a material did to its own shader before the shade came. */
const own = new WeakMap<Material, Material["onBeforeCompile"]>();

/** Lets `material`, a standard or a Lambert one, take the shade, on top of what it does to its shader
 * itself. `floor` is GLSL of a floor's own. */
export function shaded(material: Material, shade: Shade, floor = { pars: "", colour: "", last: "" }, uniforms: object = {}): void {
  const before = own.get(material) ?? material.onBeforeCompile;
  own.set(material, before);
  material.customProgramCacheKey = () => `shaded${floor.pars.length}${before}`;
  material.onBeforeCompile = (shader, gl) => {
    before.call(material, shader, gl);
    Object.assign(shader.uniforms, shade.uniforms, uniforms);
    shader.vertexShader = shader.vertexShader
      .replace("#include <common>", "#include <common>\nvarying vec3 vShadeAt;")
      .replace("#include <project_vertex>", "#include <project_vertex>\nvShadeAt = (modelMatrix * vec4(transformed, 1.0)).xyz;");
    shader.fragmentShader = shader.fragmentShader
      .replace("#include <common>", `#include <common>\n${GLSL}\n${floor.pars}`)
      .replace("#include <color_fragment>", `#include <color_fragment>\n${floor.colour}`)
      .replace(
        "#include <aomap_fragment>",
        `vec3 up = inverseTransformDirection(normal, viewMatrix);
        float open = (1.0 - 0.75 * hidden(up, 1.6)) * (1.0 - 0.7 * hidden(up, 9.0));
        reflectedLight.indirectDiffuse *= open; reflectedLight.directDiffuse *= mix(open, 1.0, 0.6);`,
      )
      .replace("#include <opaque_fragment>", `${floor.last}\n#include <opaque_fragment>`);
  };
  material.needsUpdate = true;
}
