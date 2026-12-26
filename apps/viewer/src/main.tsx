import { type Guide, loadBlock, type SessionSource, sessionUrl, Viewer, websocketSource, workerSource } from "@orbe/viewer";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { save, saved, savedSource } from "./saved";
import "./index.css";
import { Trial } from "./trial";

/** The live session when `orbe show` served the page, which puts a token in the URL's
 * fragment. Otherwise a Block from a registry, run in orbe-wasm's Worker, the same path
 * `?block=<id>` uses. With no `block`, the page runs `nano-button-led`. `registry` names the
 * registry's folder and `wasm` the package's, by default `registry/` and `orbe-wasm/` beside
 * the page. */
function pickSource(): SessionSource {
  const url = sessionUrl(window.location);
  if (url !== null) return websocketSource(() => new WebSocket(url));
  const params = new URLSearchParams(window.location.search);
  const block = params.get("block") ?? "level";
  const registry = new URL(params.get("registry") ?? (params.get("parts") === "middle" ? "registry-mid/" : "registry/"), document.baseURI);
  const wasm = new URL(params.get("wasm") ?? "orbe-wasm/", document.baseURI);
  return workerSource(
    () => new Worker(new URL("worker.js", wasm), { type: "module" }),
    () => loadBlock(new URL("index.json", registry), block)
  );
}

/** The build guide. orbe would send it with the scene. Until then the page asks for the file its
 * folder holds, which `scripts/try-guide.mjs` writes, and a folder with none has no guide. */
const wanted = new URLSearchParams(window.location.search);
const held = saved();
const guide =
  held?.guide ??
  (await fetch("guide.json").then(
    (response) => (response.ok ? (response.json() as Promise<Guide>) : undefined),
    () => undefined,
  ));
const way = wanted.get("way");

const source = held === null ? pickSource() : savedSource(held);
const root = document.getElementById("root");
if (root === null) throw new Error("index.html has no #root");
createRoot(root).render(
  <StrictMode>
    <Viewer
      guide={guide}
      guideIn={held !== null ? "only" : way === "card" ? "card" : way === "page" ? { page: "guide.html" } : "whole"}
      guideOpen={wanted.has("guide")}
      onCreated={(state) => {
        // `get` returns the live state. The state passed here keeps the startup camera.
        Object.assign(window, { orbeViewer: { get: state.get } });
      }}
      {...(guide === undefined || held !== null ? {} : { onSaveGuide: (...now) => void save(guide, ...now) })}
      source={source}
    />
    <Trial />
  </StrictMode>
);
