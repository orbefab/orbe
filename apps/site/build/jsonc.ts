// JSONC as the build reads registry.jsonc and part files.
/** JSONC as orbe reads it: JSON with `//` and block comments and trailing commas. */
export function parseJsonc(text: string): unknown {
  let out = "";
  let comma = false;
  for (let i = 0; i < text.length; i++) {
    const ch = text[i] as string;
    if (ch === "/" && text[i + 1] === "/") {
      while (i < text.length && text[i] !== "\n") i++;
      continue;
    }
    if (ch === "/" && text[i + 1] === "*") {
      const end = text.indexOf("*/", i + 2);
      if (end < 0) throw new Error("a block comment does not end");
      i = end + 1;
      continue;
    }
    if (/\s/.test(ch)) continue;
    if (comma && ch !== "}" && ch !== "]") out += ",";
    comma = false;
    if (ch === ",") {
      comma = true;
      continue;
    }
    if (ch !== '"') {
      out += ch;
      continue;
    }
    const start = i;
    for (i += 1; i < text.length && text[i] !== '"'; i++) if (text[i] === "\\") i++;
    out += text.slice(start, i + 1);
  }
  return JSON.parse(out) as unknown;
}
