import { describe, expect, it } from "vitest";
import { parseJsonc } from "./jsonc.ts";

describe("parseJsonc", () => {
  it("reads comments and trailing commas, and leaves them inside strings", () => {
    expect(parseJsonc('// x\n{ "a": "b // c, }", /* d */ "e": [1, 2,], }')).toEqual({ a: "b // c, }", e: [1, 2] });
    expect(parseJsonc('{ "a": "say \\"hi\\" /* no */" }')).toEqual({ a: 'say "hi" /* no */' });
  });
});
