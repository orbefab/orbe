import { BoxGeometry, Mesh, MeshStandardMaterial } from "three";
import { describe, expect, test } from "vitest";
import { darkGlass, decodeBase64, lightScreen, type ScreenBinding, showScreen } from "./screen";

function binding(): ScreenBinding {
  const material = new MeshStandardMaterial();
  new Mesh(new BoxGeometry(1, 1, 1), material);
  darkGlass([material]);
  return { materials: [material], channel: 0, shown: undefined, texture: undefined };
}

describe("showScreen", () => {
  test("decodes base64 to its bytes", () => {
    expect([...decodeBase64("Zm9vYg==")]).toEqual([102, 111, 111, 98]);
  });

  test("lights the glass with the image and updates the same texture after", () => {
    const screen = binding();
    const first = { width: 2, height: 1, rgba: "////AAAAAP8=", lit: false };
    showScreen(screen, first);
    const material = screen.materials[0] as MeshStandardMaterial;
    const texture = screen.texture;
    expect(material.emissiveMap).toBe(texture);
    expect(`#${material.emissive.getHexString()}`).toBe("#ffffff");
    expect([...(texture?.image.data as Uint8Array)]).toEqual([255, 255, 255, 0, 0, 0, 0, 255]);
    const second = { width: 2, height: 1, rgba: "AAAA//////8=", lit: true };
    showScreen(screen, second);
    expect(screen.texture).toBe(texture);
    expect(screen.shown).toBe(second);
    expect([...(texture?.image.data as Uint8Array)]).toEqual([0, 0, 0, 255, 255, 255, 255, 255]);
  });

  test("keeps the glass as it was when an image is not its size", () => {
    const screen = binding();
    showScreen(screen, { width: 4, height: 4, rgba: "AAAA", lit: false });
    expect(screen.texture).toBeUndefined();
    expect((screen.materials[0] as MeshStandardMaterial).emissiveMap).toBeNull();
  });

  test("a round glass's corner emits nothing and its centre emits the frame's colour", () => {
    // 3 by 3 pixels as an st77916's glass draws a round panel: off the circle transparent black,
    // on it opaque. The centre is the frame's colour.
    const off = [0, 0, 0, 0];
    const on = [10, 20, 30, 255];
    const centre = [200, 100, 50, 255];
    const pixels = [off, on, off, on, centre, on, off, on, off].flat();
    const rgba = btoa(String.fromCharCode(...pixels));
    const screen = binding();
    showScreen(screen, { width: 3, height: 3, rgba, lit: true });
    const texel = (x: number, y: number) => [...(screen.texture?.image.data as Uint8Array).slice((y * 3 + x) * 4, (y * 3 + x) * 4 + 4)];
    const material = screen.materials[0] as MeshStandardMaterial;
    expect(`#${material.color.getHexString()}`).toBe("#000000");
    for (const [x, y] of [[0, 0], [2, 0], [0, 2], [2, 2]]) expect(texel(x ?? 0, y ?? 0)).toEqual(off);
    expect(texel(1, 1)).toEqual(centre);
  });
});

describe("lightScreen", () => {
  test("dims the glass by the light, dark at 0 and full at 1", () => {
    const screen = binding();
    showScreen(screen, { width: 1, height: 1, rgba: "////fw==", lit: true });
    const material = screen.materials[0] as MeshStandardMaterial;
    for (const [light, intensity] of [[1, 1], [1229 / 4096, 1229 / 4096], [0, 0], [1.5, 1], [-1, 0]]) {
      lightScreen(screen, light ?? 0);
      expect(material.emissiveIntensity).toBe(intensity);
    }
  });
});

