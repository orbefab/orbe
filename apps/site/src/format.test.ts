import { describe, expect, it } from "vitest";
import { BELOW_REAL_TIME, blockLicenseSummary, quantity, ratingName, realTimeText, si } from "./format";

describe("si", () => {
  it("prints zero in the unit itself", () => {
    expect(si(0, "ohm")).toBe("0 Ω");
    expect(si(0, "V")).toBe("0 V");
    expect(si(0, "A")).toBe("0 A");
    expect(si(220, "ohm")).toBe("220 Ω");
    expect(si(0.03, "A")).toBe("30 mA");
  });
});

describe("quantity", () => {
  it("sets a prefix on an SI unit and writes any other unit as it is", () => {
    expect(quantity(0.001, "V")).toBe("1 mV");
    expect(quantity(0.6060606060606061, "ohm")).toBe("606.060606 mΩ");
    expect(quantity(0.00165, "1")).toBe("0.00165");
    expect(quantity(0.5, "degC")).toBe("0.5 degC");
    expect(quantity(1.8e-7, "kg*m^2")).toBe("1.8e-7 kg*m^2");
    expect(quantity(0.007722772277, "V*s/rad")).toBe("0.00772277 V*s/rad");
  });

  it("keeps the exponent of a value below 1 p of its unit", () => {
    expect(quantity(1.234e-18, "A")).toBe("1.234e-18 A");
    expect(quantity(1e-12, "A")).toBe("1 pA");
  });
});

describe("ratingName", () => {
  it("reads a snake_case name as words", () => {
    expect(ratingName("pin_current")).toBe("Pin current");
    expect(ratingName("current")).toBe("Current");
  });
});

describe("blockLicenseSummary", () => {
  it("keeps a single license unchanged", () => {
    expect(blockLicenseSummary("MIT OR Apache-2.0")).toBe("MIT OR Apache-2.0");
  });

  it("summarizes a Block's sketch license and third-party license count", () => {
    expect(blockLicenseSummary("(MIT OR Apache-2.0) AND LGPL-2.1-or-later")).toBe(
      "MIT OR Apache-2.0, plus 1 third-party license",
    );
    expect(blockLicenseSummary("(MIT OR Apache-2.0) AND LGPL-2.1-or-later AND BSD-3-Clause")).toBe(
      "MIT OR Apache-2.0, plus 2 third-party licenses",
    );
    expect(
      blockLicenseSummary(
        "(MIT OR Apache-2.0) AND LGPL-2.1-or-later AND BSD-3-Clause AND GPL-3.0-or-later WITH GCC-exception-3.1",
      ),
    ).toBe("MIT OR Apache-2.0, plus 3 third-party licenses");
    expect(
      blockLicenseSummary(
        "(MIT OR Apache-2.0) AND LGPL-2.1-or-later AND Apache-2.0 AND MIT AND BSD-3-Clause AND BSD-2-Clause AND LicenseRef-newlib AND GPL-3.0-or-later WITH GCC-exception-3.1",
      ),
    ).toBe("MIT OR Apache-2.0, plus 7 third-party licenses");
  });
});

describe("realTimeText", () => {
  it("says a speed to two significant digits", () => {
    expect(realTimeText(0.84)).toBe("plays at 0.84x real time");
    expect(realTimeText(0.0512)).toBe("plays at 0.051x real time");
    expect(realTimeText(0.139)).toBe("plays at 0.14x real time");
    expect(realTimeText(0.4)).toBe("plays at 0.40x real time");
    expect(realTimeText(0.00123)).toBe("plays at 0.0012x real time");
  });

  it("rounds an exact tie to the even digit, as orbe does", () => {
    expect(realTimeText(0.125)).toBe("plays at 0.12x real time");
    expect(realTimeText(0.625)).toBe("plays at 0.62x real time");
    expect(realTimeText(0.375)).toBe("plays at 0.38x real time");
    expect(realTimeText(0.0625)).toBe("plays at 0.062x real time");
    expect(realTimeText(0.0078125)).toBe("plays at 0.0078x real time");
    expect(realTimeText(0.001953125)).toBe("plays at 0.0020x real time");
  });

  it("never reads 1x for a speed below real time", () => {
    expect(realTimeText(0.994)).toBe("plays at 0.99x real time");
    expect(BELOW_REAL_TIME).toBe(0.995);
  });
});
