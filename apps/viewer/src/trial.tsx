// The trial page: the viewer with a small switch over it, for comparing how a milky body shows
// the light of the LEDs behind it, and buttons that tap the sketch's glass to pick a pattern.
import { type DiffuseLook, loadBlock, type PartView, type SceneMessage, type SessionSource, Viewer, workerSource } from "@orbe/viewer";
import { StrictMode, useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import "./index.css";
import "./trial.css";

const LOOKS: readonly (readonly [DiffuseLook, string])[] = [
  ["off", "Today"],
  ["body", "Band"],
  ["table", "Band + table"],
  ["halo", "Band + halo"],
];
/** Each pattern's name and where on the 360 x 360 glass a tap picks it. */
const PATTERNS: readonly (readonly [string, number, number])[] = [
  ["One", 70, 90],
  ["Half", 180, 90],
  ["All", 290, 90],
  ["Rainbow", 70, 270],
  ["Turn", 180, 270],
  ["Dim", 290, 270],
];

const params = new URLSearchParams(window.location.search);
const at = (name: string) => new URL(name, document.baseURI);

/** `source` with each part's view extended by `views.json`, which says what a part's own file
 * would. */
function viewed(source: SessionSource, views: Promise<Readonly<Record<string, PartView>>>): SessionSource {
  return {
    ...source,
    subscribe(listener) {
      let known: Readonly<Record<string, PartView>> | null = null;
      const held: Parameters<typeof listener>[0][] = [];
      const pass: typeof listener = (message) => {
        if (message.type !== "scene" || known === null) return listener(message);
        const parts = Object.entries(message.parts).map(([id, part]) => [id, { ...part, view: { ...part.view, ...known?.[id] } }]);
        listener({ ...message, parts: Object.fromEntries(parts) } as SceneMessage);
      };
      void views.then((read) => {
        known = read;
        for (const message of held.splice(0)) pass(message);
      });
      return source.subscribe((message) => (known === null ? held.push(message) : pass(message)));
    },
  };
}

const plain = workerSource(
  () => new Worker(new URL("worker.js", at("orbe-wasm/")), { type: "module" }),
  () => loadBlock(at("registry/index.json"), params.get("block") ?? "ring-light"),
);
let t = 0;
plain.subscribe((message) => {
  if (message.type === "frame") t = message.t_ps / 1e12;
});
const source = viewed(plain, fetch(at("views.json")).then((reply) => reply.json()));

async function tap(x: number, y: number) {
  await plain.send({ cmd: "press", ref: "@knob.tp", x, y });
  await new Promise((done) => setTimeout(done, 120));
  await plain.send({ cmd: "release", ref: "@knob.tp" });
}

function Page() {
  const [look, setLook] = useState<DiffuseLook>((params.get("look") as DiffuseLook | null) ?? "table");
  const [light, setLight] = useState(params.get("theme") === "light");
  useEffect(() => {
    document.documentElement.classList.toggle("trial-light", light);
  }, [light]);
  return (
    <>
      <Viewer
        diffuse={look}
        onCreated={(state) => {
          Object.assign(window, { orbeViewer: { get: state.get }, trial: { setLook, tap, now: () => t, pause: () => plain.send({ cmd: "pause" }), play: () => plain.send({ cmd: "play" }) } });
        }}
        source={source}
      />
      {params.has("bare") ? null : (
        <div className="trial">
          <div>
            {LOOKS.map(([name, text]) => (
              <button aria-pressed={look === name} key={name} onClick={() => setLook(name)} type="button">
                {text}
              </button>
            ))}
          </div>
          <div>
            {PATTERNS.map(([name, x, y]) => (
              <button key={name} onClick={() => void tap(x, y)} type="button">
                {name}
              </button>
            ))}
            <button aria-pressed={light} onClick={() => setLight(!light)} type="button">
              Light
            </button>
          </div>
        </div>
      )}
    </>
  );
}

createRoot(document.getElementById("root") as HTMLElement).render(
  <StrictMode>
    <Page />
  </StrictMode>,
);
