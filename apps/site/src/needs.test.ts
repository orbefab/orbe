import { describe, expect, it } from "vitest";
import { checkedLine, needs } from "./needs.ts";
import type { Sheet, SheetPart } from "./records.ts";

const link = (seller: string, checked = "2026-12-17", shows?: string) => ({ seller, url: "https://example.com", checked, ...(shows === undefined ? {} : { shows }) });
const part = (id: string, title: string, more: Partial<SheetPart> = {}): SheetPart => ({ part: id, title, refs: ["a"], buy: [link("Adafruit")], ...more });
const ohms = (amount: number) => [{ name: "resistance", amount, unit: "ohm" }];
const sheet = (parts: readonly SheetPart[], jumpers: Sheet["jumpers"] = []): Sheet => ({ parts, jumpers });

describe("what a Block needs", () => {
  it("lists the board, then the parts, then what holds them, then the wires", () => {
    const list = needs(
      sheet([part("breadboard-400", "Breadboard, 400 points"), part("led-5mm", "5 mm LED, red"), part("nano-board", "Nano (CH340 clone)")], [{ qty: 6, ends: ["pin", "pin"] }]),
      "nano-board",
    );
    expect(list.map(({ name, detail }) => [name, detail])).toEqual([
      ["Nano", "CH340 clone"],
      ["5 mm LED", "Red"],
      ["Breadboard", "400 points"],
      ["jumper wires", "Pin to pin (male to male), any color"],
    ]);
  });

  it("names a resistor by its value and its bands, and says which to pick when the link opens at another", () => {
    const [need] = needs(
      sheet([part("resistor-axial", "Resistor, 1/4 W axial", { refs: ["r1", "r2"], values: ohms(10_000), bands: { four: "brown black orange gold" }, buy: [link("DigiKey", "2026-12-17", "220 ohm")] })]),
      "nano-board",
    );
    expect(need).toMatchObject({ count: 2, name: "10 k\u03a9 resistor", detail: "1/4 W axial, bands brown, black, orange, gold", value: "10 k\u03a9", shops: [{ seller: "DigiKey", opens: "220 \u03a9" }] });
  });

  it("takes any resistor: one whose value needs five bands, or none, and one with no more to its title", () => {
    const need = (bands: SheetPart["bands"], title: string | null = "Resistor, 1/4 W axial") => {
      const [first] = needs(sheet([{ ...part("resistor-axial", ""), title, values: ohms(49_900), bands }]), "");
      return [first?.name, first?.detail, first?.bands];
    };
    const five = "yellow white white red brown";
    expect(need({ four: null, five })).toEqual(["49.9 kΩ resistor", "1/4 W axial, bands yellow, white, white, red, brown", five.split(" ")]);
    expect(need({ four: null, five: null })).toEqual(["49.9 kΩ resistor", "1/4 W axial", []]);
    expect(need({ five }, "Resistor")).toEqual(["49.9 kΩ resistor", "Bands yellow, white, white, red, brown", five.split(" ")]);
    expect(need(undefined, null)).toEqual(["49.9 kΩ resistor-axial", "", undefined]);
  });

  it("splits a title at its first comma, unless the comma is inside its brackets", () => {
    const name = (title: string) => {
      const [need] = needs(sheet([part("x", title)]), "");
      return [need?.name, need?.detail];
    };
    expect(name("9 V alkaline battery, PP3 (Energizer 522)")).toEqual(["9 V alkaline battery", "PP3 (Energizer 522)"]);
    expect(name("A sensor (small, round)")).toEqual(["A sensor", "Small, round"]);
    expect(name("SG90 micro servo")).toEqual(["SG90 micro servo", ""]);
  });

  it("keeps what a shop's entry adds, and the words to search for", () => {
    const [cells, transistor] = needs(sheet([part("battery-aa-4x", "Pack", { buy: [link("Pololu (holder only, no cells)")] }), part("npn", "NPN transistor", { buy: [], search: "onsemi P2N2222A" })]), "");
    expect(cells?.shops).toEqual([{ seller: "Pololu", url: "https://example.com", note: "holder only, no cells" }]);
    expect(transistor).toMatchObject({ shops: [], search: "onsemi P2N2222A" });
  });

  it("counts the wires by their ends, and says which may need no jumper", () => {
    const names = (jumpers: Sheet["jumpers"]) => needs(sheet([], jumpers), "").map(({ count, name }) => `${count} ${name}`);
    expect(names([{ qty: 1, ends: ["pin", "socket"] }, { qty: 2 }])).toEqual(["1 jumper wire", "2 more wires"]);
    expect(names([{ qty: 2 }])).toEqual(["2 wires"]);
  });

  it("says when the links were last looked at", () => {
    const line = (...dates: string[]) => checkedLine(sheet([part("a", "A", { buy: dates.map((date) => link("S", date)) })]));
    expect(line("2026-12-17", "2026-12-17")).toBe("Shop links checked on 17 December 2026.");
    expect(line("2026-12-17", "2026-11-08")).toBe("Shop links checked between 8 November and 17 December 2026.");
    expect(line("2027-01-02", "2026-11-08")).toBe("Shop links checked between 8 November 2026 and 2 January 2027.");
    expect(line()).toBeNull();
  });
});
