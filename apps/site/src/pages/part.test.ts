import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { PartRecord } from "../records";
import { type PartView, PartPage } from "./part";

vi.stubGlobal("__ORBE_SITE_INSTALL__", false);

const DOC = "Torex XC6206 ETR0305_004b";

const record = {
  format: 1,
  type: "part",
  name: "xc6206-sot23",
  version: "0.2.0",
  title: "XC6206 3.3 V regulator",
  license: "MIT",
  registryDependencies: [],
  files: [],
  hash: "sha256:part",
  real: { maker: "Torex", number: "XC6206P332MR" },
  pins: [],
  params: [],
  ratings: [
    { name: "power", value: 0.25, unit: "W", source: { datasheet: { doc: DOC, at: "p3", basis: "absolute_max" } } },
    { name: "current", value: 0.2, unit: "A", source: { estimate: { note: "the sheet gives no limit" } } },
  ],
  notSimulated: [{ what: "Thermal shutdown", why: "The model has no die temperature." }],
  docs: [{ name: DOC, url: "https://example.com/xc6206.pdf" }],
} as PartRecord;

function page(over: Partial<PartView> = {}): string {
  const part: PartView = {
    item: { record },
    links: {},
    use: { blocks: [], boards: [], parts: [] },
    where: "",
    picture: null,
    described: { params: [], ratings: ["", ""] },
    card: {
      values: [
        { path: "output_voltage", value: 3.3, unit: "V", source: { datasheet: { doc: DOC, at: "p5 3.3 V row", basis: "nominal" } } },
        { path: "rail.dropout_voltage", value: 0.001, unit: "V", source: { estimate: { note: "the line through two typical dropouts" } } },
        { path: "line_regulation", value: 0.00165, unit: "1", source: { closed_form: { note: "0.05 %/V times 3.3 V" } } },
        { path: "ratings.power", value: 0.25, unit: "W", source: { datasheet: { doc: DOC, at: "p3", basis: "absolute_max" } }, rated: true },
      ],
      inner: [],
    },
    ...over,
  };
  return renderToStaticMarkup(createElement(PartPage, { part }));
}

/** The text between `start` and the next `</section>`. */
function section(html: string, title: string): string {
  const start = html.indexOf(`>${title}</h2>`);
  expect(start).toBeGreaterThan(-1);
  return html.slice(start, html.indexOf("</section>", start));
}

describe("the part page", () => {
  it("shows each value outside the ratings, with an est. mark on each estimate", () => {
    const values = section(page(), "Values");
    expect(values).toContain("output_voltage");
    expect(values).toContain("3.3 V");
    expect(values).toContain("rail.dropout_voltage");
    expect(values).toMatch(/1 mV <abbr[^>]*title="estimate: the sheet does not give this value"[^>]*>est\.<\/abbr>/);
    expect(values.match(/>est\.</g)).toHaveLength(1);
    expect(values).not.toContain("ratings.power");
  });

  it("marks a rating whose source is an estimate", () => {
    const ratings = section(page(), "Ratings");
    expect(ratings).toMatch(/200 mA <abbr[^>]*>est\.<\/abbr>/);
    expect(ratings).not.toMatch(/250 mW <abbr/);
  });

  it("lists every value's source in a closed section", () => {
    const sources = section(page(), "Sources");
    expect(sources).toMatch(/<details[^>]* data-testid="sources"[^>]*><summary/);
    expect(sources).not.toMatch(/<details[^>]* open/);
    expect(sources).toContain("Where each of 4 values comes from, one of them an estimate");
    expect(sources).toContain(`href="https://example.com/xc6206.pdf"`);
    expect(sources).toContain("p5 3.3 V row");
    expect(sources).toContain("absolute max");
    expect(sources).toContain(">Estimate<");
    expect(sources).toContain("the line through two typical dropouts");
    expect(sources).toContain(">Closed form<");
    expect(sources).toContain("ratings.power");
  });

  it("says a value the scene sets is set by the scene", () => {
    const html = page({ card: { values: [{ path: "resistance", value: 220, unit: "ohm", source: "user" }], inner: [] } });
    expect(section(html, "Sources")).toContain("Set by the scene");
  });

  it("lists the ratings a board takes from its parts when its own file has none", () => {
    const sources = section(page({ card: { values: [], inner: [] } }), "Sources");
    expect(sources).toContain("ratings.current");
    expect(sources).toContain("the sheet gives no limit");
  });

  it("lists the title of each note of the parts inside, under each part, in a closed section", () => {
    const html = page({
      card: {
        values: [],
        inner: [
          { id: "atmega328p-tqfp32", title: "ATmega328P, TQFP-32", notes: ["The analog comparator", "Brown-out detection"] },
          { id: "ch340g", title: "CH340G USB serial", notes: ["USB enumeration"] },
        ],
      },
    });
    const notes = section(html, "Not simulated");
    expect(notes).toContain("Thermal shutdown");
    expect(notes).toMatch(/<details[^>]* data-testid="inner-notes"[^>]*><summary[^>]*><span[^>]*>3 notes on the parts inside<\/span>/);
    expect(notes).toContain(`href="/orbe/parts/atmega328p-tqfp32/"`);
    expect(notes).toContain("<li>The analog comparator</li><li>Brown-out detection</li>");
    expect(notes).toContain("<li>USB enumeration</li>");
    expect(notes).not.toContain("The model has no die temperature.</li><li>USB");
  });

  it("shows no Values section when the model holds only ratings", () => {
    const html = page({ card: { values: [], inner: [] } });
    expect(html).not.toContain(">Values</h2>");
  });
});
