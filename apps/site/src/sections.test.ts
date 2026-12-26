import { describe, expect, it } from "vitest";
import { groupParts, PART_SECTION_BY_ID, sectionOfPart, validatePartSections } from "./sections";
import { repoItems } from "./test-repo";

describe("part sections", () => {
  it("maps every listed repo part and names no missing part", () => {
    const { existing, listed } = repoItems("parts");
    expect(listed.length).toBeGreaterThan(0);
    expect(() => validatePartSections(listed, existing, PART_SECTION_BY_ID)).not.toThrow();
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
      "Lights",
      "Boards",
      "Small parts",
    ]);
    expect(groups[0]?.parts.map((part) => part.name)).toEqual(["led-5mm", "led-3mm"]);
  });

  it("throws naming the part when looking up an unmapped part", () => {
    expect(() => sectionOfPart("unknown-widget")).toThrow(/unknown-widget/);
  });
});
