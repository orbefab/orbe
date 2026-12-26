// An addressable LED's bloom. It blurs the light each lit LED gives, its colour times its duty,
// so a halo grows and fades with the LED's brightness and never jumps.
import { BlendFunction, SelectiveBloomEffect } from "postprocessing";
import {
  type Camera,
  Color,
  type Material,
  type Mesh,
  MeshBasicMaterial,
  type MeshStandardMaterial,
  type Scene,
  Uniform,
  type WebGLRenderer,
  WebGLRenderTarget,
} from "three";
import { pixelDuty } from "./glow";

/** A lit addressable LED's mesh on the bloom's layer, with its glow material. */
export interface Shining {
  readonly mesh: Mesh;
  readonly material: MeshStandardMaterial;
  /** A milky body's light, already mixed, in place of the material's own. */
  readonly light?: MeshBasicMaterial;
}

/** The frame plus the bloom, except on the lit faces the bloom reads. `faces` holds each lit
 * face's light where the nearest surface is that face, and black elsewhere. A face keeps the
 * colour it was drawn in, which an added halo would push toward white. */
const FACE_KEEPING_BLOOM = `
#ifdef FRAMEBUFFER_PRECISION_HIGH
uniform mediump sampler2D map;
#else
uniform lowp sampler2D map;
#endif
uniform sampler2D faces;
uniform float intensity;
void mainImage(const in vec4 inputColor, const in vec2 uv, out vec4 outputColor) {
  vec3 face = texture2D(faces, uv).rgb;
  float halo = 1.0 - step(1e-4, max(face.r, max(face.g, face.b)));
  outputColor = vec4(inputColor.rgb + texture2D(map, uv).rgb * intensity * halo, inputColor.a);
}
`;

/** What a part of a lit mesh that is not its glow gives the light pass: nothing. */
const DARK = new MeshBasicMaterial({ color: 0x000000, fog: false, toneMapped: false });

/** Bloom over the addressable LEDs in `shining`, which adds a halo around each and leaves each
 * LED itself in the colour it latched. The bloom reads each LED's own light, its colour times its
 * duty, not the frame, so the halo is in proportion to how bright the LED is. The lit surface
 * under a dim LED and a highlight on it give the halo nothing. */
export class PixelBloomEffect extends SelectiveBloomEffect {
  /** Each lit LED's light, drawn with the LEDs alone on the layer. */
  private readonly light = new WebGLRenderTarget(1, 1, { depthBuffer: true });
  /** Each mesh's materials for the light pass: its glow's light, the rest dark. A basic material
   * holds nothing on the GPU, so a mesh's swap goes with the mesh. */
  private readonly swaps = new WeakMap<Mesh, { light: MeshBasicMaterial; materials: Material | Material[] }>();
  private readonly clearColour = new Color();

  constructor(
    private readonly scene: Scene,
    camera: Camera,
    private readonly shining: readonly Shining[],
    options: ConstructorParameters<typeof SelectiveBloomEffect>[2]
  ) {
    super(scene, camera, { ...options, blendFunction: BlendFunction.SET });
    this.setFragmentShader(FACE_KEEPING_BLOOM);
    this.light.texture.name = "PixelBloom.Light";
    // The light is already only what glows, so no threshold cuts it.
    this.luminancePass.enabled = false;
    // The masked light the bloom reads. Its type leaves it out, though every instance has it.
    const masked = (this as unknown as { renderTargetMasked: WebGLRenderTarget }).renderTargetMasked;
    this.uniforms.set("faces", new Uniform(masked.texture));
  }

  override update(renderer: WebGLRenderer, _frame: WebGLRenderTarget, deltaTime: number): void {
    this.drawLight(renderer);
    // The depth mask keeps the light only where the frame's nearest surface is a lit LED.
    super.update(renderer, this.light, deltaTime);
  }

  private drawLight(renderer: WebGLRenderer): void {
    // The camera the effect pass gives it. Its type leaves it out, though every instance has it.
    const camera = (this as unknown as { camera: Camera }).camera;
    const drawn: (Material | Material[])[] = [];
    for (const [index, { mesh, material, light }] of this.shining.entries()) {
      if (light !== undefined) {
        drawn[index] = mesh.material;
        mesh.material = light;
        continue;
      }
      const swap = this.swapOf(mesh, material);
      swap.light.color.copy(material.emissive).multiplyScalar(pixelDuty(material.emissiveIntensity));
      drawn[index] = mesh.material;
      mesh.material = swap.materials;
    }
    const background = this.scene.background;
    const mask = camera.layers.mask;
    const alpha = renderer.getClearAlpha();
    renderer.getClearColor(this.clearColour);
    this.scene.background = null;
    camera.layers.set(this.selection.layer);
    renderer.setClearColor(0x000000, 0);
    renderer.setRenderTarget(this.light);
    renderer.clear(true, true, false);
    renderer.render(this.scene, camera);
    renderer.setClearColor(this.clearColour, alpha);
    camera.layers.mask = mask;
    this.scene.background = background;
    for (const [index, { mesh }] of this.shining.entries()) mesh.material = drawn[index] as Material | Material[];
  }

  private swapOf(mesh: Mesh, glow: MeshStandardMaterial): { light: MeshBasicMaterial; materials: Material | Material[] } {
    const known = this.swaps.get(mesh);
    if (known !== undefined) return known;
    const light = new MeshBasicMaterial({ fog: false, side: glow.side, toneMapped: false });
    const materials = Array.isArray(mesh.material) ? mesh.material.map((each) => (each === glow ? light : DARK)) : light;
    const swap = { light, materials };
    this.swaps.set(mesh, swap);
    return swap;
  }

  override setSize(width: number, height: number): void {
    super.setSize(width, height);
    this.light.setSize(width, height);
  }

  override initialize(renderer: WebGLRenderer, alpha: boolean, frameBufferType: number): void {
    super.initialize(renderer, alpha, frameBufferType);
    if (frameBufferType !== undefined) this.light.texture.type = frameBufferType as typeof this.light.texture.type;
  }

  override dispose(): void {
    super.dispose();
    this.light.dispose();
  }
}
