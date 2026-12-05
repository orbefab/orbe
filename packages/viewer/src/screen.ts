// A screen part's glass on its model: the node `view.screen` names shows the image each frame
// carries for it on `channels.screens`, as bright as the frame's `screen_light` says. A round
// panel's glass is transparent black off its circle, so its corners emit nothing.

import { Box3, BufferAttribute, DataTexture, Mesh, type MeshStandardMaterial, type Object3D, RGBAFormat, SRGBColorSpace } from "three";
import type { Ref, ScreenImage } from "./protocol";

/** A screen node's materials and the image they show. */
export interface ScreenBinding {
  readonly materials: readonly MeshStandardMaterial[];
  /** The screen's index on `channels.screens`. */
  readonly channel: number;
  /** The node whose top face shows the image. */
  readonly glass?: Object3D;
  /** The touch controller a finger on the glass presses, per `channels.touch`. */
  readonly touch?: Ref;
  /** The image the materials show, or undefined before the first. */
  shown: ScreenImage | undefined;
  texture: DataTexture | undefined;
}

/** Maps each mesh under `node` flat onto its top face: u runs with +x and v down from +y, both
 * across the mesh's bounds, so the first image row lands at the edge farthest along +y. A side
 * face takes the colour of an edge row. */
export function planarUv(node: Object3D): void {
  node.traverse((object) => {
    if (!(object instanceof Mesh)) return;
    const geometry = object.geometry;
    const position = geometry.getAttribute("position");
    if (position === undefined) return;
    const box = new Box3().setFromBufferAttribute(position as BufferAttribute);
    const width = Math.max(box.max.x - box.min.x, Number.EPSILON);
    const depth = Math.max(box.max.y - box.min.y, Number.EPSILON);
    const uv = new Float32Array(position.count * 2);
    for (let k = 0; k < position.count; k += 1) {
      uv[2 * k] = (position.getX(k) - box.min.x) / width;
      uv[2 * k + 1] = (box.max.y - position.getY(k)) / depth;
    }
    geometry.setAttribute("uv", new BufferAttribute(uv, 2));
  });
}

/** Readies `materials` to show a screen: dark until its first image, which then lights them. */
export function darkGlass(materials: readonly MeshStandardMaterial[]): void {
  for (const material of materials) {
    material.color.setRGB(0, 0, 0);
    material.emissive.setRGB(0, 0, 0);
    material.emissiveIntensity = 1;
    material.toneMapped = false;
  }
}

/** The bytes of base64 `text`. */
export function decodeBase64(text: string): Uint8Array {
  const binary = atob(text);
  const bytes = new Uint8Array(binary.length);
  for (let k = 0; k < binary.length; k += 1) bytes[k] = binary.charCodeAt(k);
  return bytes;
}

/** Shows `image` on the binding's materials. A lit pixel glows its own colour and a dark one
 * stays black. */
export function showScreen(binding: ScreenBinding, image: ScreenImage): void {
  const rgba = decodeBase64(image.rgba);
  if (rgba.length !== image.width * image.height * 4) {
    console.warn(`a screen image of ${rgba.length} bytes is not ${image.width} by ${image.height} pixels`);
    binding.shown = image;
    return;
  }
  let texture = binding.texture;
  if (texture === undefined || texture.image.width !== image.width || texture.image.height !== image.height) {
    texture?.dispose();
    texture = new DataTexture(rgba, image.width, image.height, RGBAFormat);
    texture.colorSpace = SRGBColorSpace;
    binding.texture = texture;
    for (const material of binding.materials) {
      material.emissive.setRGB(1, 1, 1);
      material.emissiveMap = texture;
      material.needsUpdate = true;
    }
  } else {
    (texture.image.data as Uint8Array).set(rgba);
  }
  texture.needsUpdate = true;
  binding.shown = image;
}

/** Gives the binding's glass `light` of its full light, from 0, dark, to 1, full, as a frame's
 * `screen_light` says, such as a backlight's PWM duty. The glass emits its image's colour times
 * the light in linear space, as an LED's light output scales with its duty. */
export function lightScreen(binding: ScreenBinding, light: number): void {
  const intensity = Math.min(Math.max(light, 0), 1);
  for (const material of binding.materials) material.emissiveIntensity = intensity;
}
