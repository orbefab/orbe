import { MeshStandardMaterial, ShaderLib, type WebGLProgramParametersWithUniforms, type WebGLRenderer } from "three";
import { expect, test } from "vitest";
import { Shade, shaded } from "./shade";

test("a material keeps its own change to its shader, and takes the shade once however often it is asked to", () => {
  const compiled = (material: MeshStandardMaterial) => {
    const { vertexShader, fragmentShader } = ShaderLib.standard;
    const shader = { uniforms: {}, vertexShader, fragmentShader } as WebGLProgramParametersWithUniforms;
    material.onBeforeCompile(shader, {} as WebGLRenderer);
    return shader.fragmentShader;
  };
  const [plain, glowing] = [new MeshStandardMaterial(), new MeshStandardMaterial()];
  glowing.onBeforeCompile = (shader) => {
    shader.fragmentShader = shader.fragmentShader.replace("#include <color_fragment>", "#include <color_fragment>\nGLOW");
  };
  const shade = new Shade(4);
  for (const material of [plain, glowing, glowing]) shaded(material, shade);
  expect(compiled(glowing)).toContain("GLOW");
  for (const material of [plain, glowing]) expect(compiled(material).split("float hidden(")).toHaveLength(2);
  expect(glowing.customProgramCacheKey()).not.toBe(plain.customProgramCacheKey());
});
