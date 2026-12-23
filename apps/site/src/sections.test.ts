import { describe, expect, it } from "vitest";
import { groupParts, PART_SECTION_BY_ID, PART_SECTIONS, sectionOfPart, validatePartSections } from "./sections";
import { repoItems } from "./test-repo";

describe("part sections", () => {
  it("maps every listed repo part and names no missing part", () => {
    const { existing, listed } = repoItems("parts");
    expect(listed.length).toBeGreaterThan(0);
    expect(() => validatePartSections(listed, existing, PART_SECTION_BY_ID)).not.toThrow();
  });

  it("fails with the part name when a listed part has no section", () => {
    expect(() =>
      validatePartSections(["led-5mm", "new-unmapped-sensor"], ["led-5mm", "new-unmapped-sensor"], {
        "led-5mm": "LEDs and lights",
      }),
    ).toThrow(/new-unmapped-sensor/);
  });

  it("fails with the part name when the table names a part that does not exist", () => {
    expect(() =>
      validatePartSections(["led-5mm"], ["led-5mm"], {
        "led-5mm": "LEDs and lights",
        "ghost-part-99": "Sensors",
      }),
    ).toThrow(/ghost-part-99/);
  });

  it("groups parts in fixed section order and omits empty sections", () => {
    const groups = groupParts(
      [
        { name: "usb-b-socket" },
        { name: "led-5mm" },
        { name: "nano-board" },
        { name: "led-3mm" },
      ],
      PART_SECTION_BY_ID,
    );
    expect(groups.map((group) => group.section)).toEqual([
      "Boards and microcontrollers",
      "LEDs and lights",
      "Connectors and sockets",
    ]);
    expect(groups[1]?.parts.map((part) => part.name)).toEqual(["led-5mm", "led-3mm"]);
  });

  it("throws naming the part when looking up an unmapped part", () => {
    expect(() => sectionOfPart("unknown-widget")).toThrow(/unknown-widget/);
  });

  it("has non-empty sections covering every entry in PART_SECTIONS", () => {
    const { listed } = repoItems("parts");
    const groups = groupParts(listed.map((name) => ({ name })));
    expect(groups.map((group) => group.section)).toEqual([...PART_SECTIONS]);
    expect(groups.reduce((sum, group) => sum + group.parts.length, 0)).toBe(listed.length);
  });
});
