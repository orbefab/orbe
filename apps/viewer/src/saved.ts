// The build guide as one HTML file, which holds this page, the scene and its models. It opens
// from a folder, a mail or a phone, with no session and no network.

import type { FrameMessage, Guide, SceneMessage, ScreenImage, SessionSource } from "@orbe/viewer";

const HOLDS = "orbe-saved";

export interface Saved {
  readonly guide: Guide;
  readonly scene: SceneMessage;
  /** The last frame, with every screen as it was. */
  readonly frame: FrameMessage | null;
}

/** What this page holds when it is a saved one. */
export function saved(): Saved | null {
  const text = document.getElementById(HOLDS)?.textContent;
  return text == null ? null : (JSON.parse(text) as Saved);
}

/** A source that shows one frame of one scene and runs nothing. */
export const savedSource = ({ scene, frame }: Saved): SessionSource => ({
  subscribe(listener) {
    listener(scene);
    if (frame !== null) listener(frame);
    return () => {};
  },
  send: () => Promise.reject(new Error("a saved guide runs no circuit")),
  close() {},
});

async function asData(url: string | URL): Promise<string> {
  const response = await fetch(url);
  if (!response.ok) throw new Error(`${url} answered ${response.status}`);
  const blob = await response.blob();
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result as string);
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(blob);
  });
}

const escaped = (text: string) => text.replace(/&/g, "&amp;").replace(/</g, "&lt;");

const PLAIN =
  ".plain{height:100dvh;overflow:auto;padding:1.25rem;font:1.1rem/1.45 sans-serif;color:#f1f1ee;background:#111216}.plain>*{max-width:36rem;margin-inline:auto}.plain :is(h1,h2){font-weight:700;margin-top:1.2rem}.plain h1{font-size:1.7rem}.plain h2{font-size:1.2rem}.plain ol{list-style:decimal;padding-left:1.5rem}";

/** The steps in plain words, which the guide replaces. A phone's file preview runs no script. */
function plain({ title, needs, steps, end }: Guide): string {
  const say = (text: string | undefined) => (text === undefined ? "" : `<p>${escaped(text)}</p>`);
  return [
    `<main class="plain"><h1>${escaped(title)}</h1>`,
    `<ul>${needs.map(({ count, name }) => `<li>${count} ${escaped(name)}</li>`).join("")}</ul><ol>`,
    ...steps.map(({ title, text, look, wires }) => {
      const ends = wires.map(({ called, ends }) => say(`${called}: ${ends.map(({ on, say }) => (on === undefined ? say : `${on} ${say}`)).join(" to ")}`));
      return `<li><h2>${escaped(title)}</h2>${say(text)}${ends.join("")}${say(look)}</li>`;
    }),
    `</ol><h2>${escaped(end.title)}</h2>${say(end.text)}${say(end.look)}</main>`,
  ].join("");
}

/** Saves the guide with what the viewer shows now. */
export async function save(guide: Guide, scene: SceneMessage, last: FrameMessage | null, screens: readonly (ScreenImage | undefined)[]): Promise<void> {
  const script = document.querySelector<HTMLScriptElement>("script[type=module][src]");
  const sheet = document.querySelector<HTMLLinkElement>("link[rel=stylesheet]");
  if (script === null || sheet === null) throw new Error("this page has no built script and styles to save");
  const [code, styles] = await Promise.all([script.src, sheet.href].map(async (url) => (await fetch(url)).text())) as [string, string];
  const fonts = new Map<string, string>();
  await Promise.all([...styles.matchAll(/url\(([^)"']+\.woff2)\)/g)].map(async ([, url = ""]) => fonts.set(url, await asData(new URL(url, sheet.href)))));
  const css = styles.replace(/url\(([^)"']+\.woff2)\)/g, (all, url: string) => (fonts.has(url) ? `url(${fonts.get(url)})` : all));
  const parts = Object.fromEntries(
    await Promise.all(Object.entries(scene.parts).map(async ([id, part]) => [id, part.model === null ? part : { ...part, model: await asData(part.model) }] as const)),
  );
  const holds: Saved = { guide, scene: { ...scene, parts }, frame: last === null ? null : { ...last, state: "paused", screens: Array.from(screens, (image) => image ?? null) } };
  const html = [
    '<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">',
    `<title>${escaped(guide.title)}</title><style>${css.replace(/<\/style/gi, "<\\/style")}</style><style>${PLAIN}</style></head><body><div id="root">${plain(guide)}</div>`,
    `<script type="application/json" id="${HOLDS}">${JSON.stringify(holds).replace(/</g, "\\u003c")}</script>`,
    // A script ends at the first closing tag inside it, and its strings hold some.
    `<script type="module">${code.replace(/<\/script/gi, "<\\/script").replace(/<!--/g, "<\\!--")}</script></body></html>`,
  ];
  const link = document.createElement("a");
  link.href = URL.createObjectURL(new Blob(html, { type: "text/html" }));
  link.download = `${guide.title.toLowerCase().replace(/[^a-z0-9]+/g, "-")}.html`;
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 60_000);
}
