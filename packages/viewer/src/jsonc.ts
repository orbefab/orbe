// Reads JSON with comments and commas at the end of a list, and says at which line it stops.

/** `text` with its comments and trailing commas blanked, so every character keeps its place. */
function plain(text: string): string {
  const out = text.split("");
  const blank = (from: number, to: number) => {
    for (let k = from; k < to; k += 1) if (out[k] !== "\n") out[k] = " ";
  };
  let comma = -1;
  for (let k = 0; k < text.length; k += 1) {
    const at = text[k] as string;
    if (at === '"') {
      comma = -1;
      for (k += 1; k < text.length && text[k] !== '"' && text[k] !== "\n"; k += 1) if (text[k] === "\\") k += 1;
    } else if (at === "/" && (text[k + 1] === "/" || text[k + 1] === "*")) {
      const line = text[k + 1] === "/";
      const found = text.indexOf(line ? "\n" : "*/", k + 2);
      const end = found < 0 ? text.length : line ? found : found + 2;
      blank(k, end);
      k = end - 1;
    } else if (at === ",") comma = k;
    else if (at === "}" || at === "]") {
      if (comma >= 0) blank(comma, comma + 1);
      comma = -1;
    } else if (at.trim() !== "") comma = -1;
  }
  return out.join("");
}

/** The value `text` holds. The Error of one it cannot read names the line, where it is known. */
export function readJsonc(text: string): unknown {
  const bare = plain(text);
  try {
    return JSON.parse(bare);
  } catch (error) {
    const why = error instanceof Error ? error.message : String(error);
    const place = /position (\d+)/.exec(why)?.[1];
    const line = place !== undefined ? bare.slice(0, Number(place)).split("\n").length : /end of|unterminated/i.test(why) ? bare.trimEnd().split("\n").length : undefined;
    const said = why.replace(/ in JSON.*| at position.*|JSON\.parse: |, *"[\s\S]*is not valid JSON/g, "");
    throw new Error(`${line === undefined ? "" : `line ${line}: `}${said}`);
  }
}
