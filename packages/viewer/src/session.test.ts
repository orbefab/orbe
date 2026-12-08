import { describe, expect, test } from "vitest";
import { commandLine } from "./session";

describe("commandLine", () => {
  test("a press on a button names the button", () => {
    expect(commandLine({ cmd: "press", ref: "@btn1" })).toBe("press @btn1");
  });

  test("a press on a touch controller keeps its point", () => {
    expect(commandLine({ cmd: "press", ref: "@tp", x: 180, y: 90 })).toBe("press @tp 180 90");
  });

  test("a read names what it reads, as the CLI writes it", () => {
    expect(commandLine({ cmd: "get", ref: "@ldr.b" })).toBe("get @ldr.b");
    expect(commandLine({ cmd: "snapshot" })).toBe("snapshot");
  });
});
