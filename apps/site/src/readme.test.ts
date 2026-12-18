import { describe, expect, it } from "vitest";
import { readmeParagraphs } from "./readme";

const README = `# Title

A paragraph with \`code\` and [a link](https://example.com).

\`\`\`sh
# Rebuild build/ after you change the sketch.
arduino-cli compile --fqbn esp32:esp32:esp32s3:CDCOnBoot=cdc --output-dir build firmware/dial
\`\`\`

Install it with \`orbe add x\`.
`;

describe("readmeParagraphs", () => {
  it("keeps a fenced block whole, as its lines, apart from the paragraphs", () => {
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
          text: "# Rebuild build/ after you change the sketch.\narduino-cli compile --fqbn esp32:esp32:esp32s3:CDCOnBoot=cdc --output-dir build firmware/dial",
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
