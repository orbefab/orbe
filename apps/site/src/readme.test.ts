import { describe, expect, it } from "vitest";
import { readmeParagraphs } from "./readme";

const README = `# Title

A paragraph with \`code\` and [a link](https://example.com).

\`\`\`sh
# Rebuild build/ after you change the sketch.
arduino-cli compile --fqbn esp32:esp32:esp32s3:CDCOnBoot=cdc --output-dir build firmware/dial
\`\`\`

\`\`\`sh
orbe run --for 2s
\`\`\`

Install it with \`orbe add x\`.
`;

describe("readmeParagraphs", () => {
  it("keeps a fenced block apart from the paragraphs, and leaves the line that rebuilds the sketch to the file", () => {
    expect(readmeParagraphs(README, false)).toEqual([
      [
        { kind: "text", text: "A paragraph with " },
        { kind: "code", text: "code" },
        { kind: "text", text: " and " },
        { kind: "link", text: "a link", href: "https://example.com" },
        { kind: "text", text: "." },
      ],
      [
        {
          kind: "fence",
          text: "orbe run --for 2s",
        },
      ],
    ]);
  });

  it("keeps the install paragraph only when install lines are on", () => {
    expect(readmeParagraphs(README, true).at(-1)).toEqual([
      { kind: "text", text: "Install it with " },
      { kind: "code", text: "orbe add x" },
      { kind: "text", text: "." },
    ]);
  });
});
