// The 3D views, in a chunk of their own that a page loads once it shows one, so a page without
// one never loads three.js.
import { fetchBytes, type Get, loadBlock, type SceneMessage, type SessionSource, Viewer, type ViewerProps, workerSource } from "@orbe/viewer";
import { useEffect, useRef, useState } from "react";
import { at } from "../paths";
import { readPack } from "../pack";
import { useUnseen } from "./use-hidden";

/** The canvas's live state, for the site's own browser checks, as the viewer page does. */
const expose: NonNullable<ViewerProps["onCreated"]> = (state) => Object.assign(window, { orbeViewer: { get: state.get } });

/** The files of a pack, by their path in the registry. `arrived` is called for each piece of it. */
async function fetchPack(url: string, arrived: () => void) {
  const response = await fetch(url);
  if (!response.ok || response.body === null) throw new Error(`${url} answered ${response.status}`);
  const pieces = new TransformStream<Uint8Array<ArrayBuffer>, Uint8Array<ArrayBuffer>>({
    transform(piece, out) {
      arrived();
      out.enqueue(piece);
    },
  });
  return readPack(new Uint8Array(await new Response(response.body.pipeThrough(pieces)).arrayBuffer()));
}

/** A Block from the registry, live in orbe-wasm's Worker, playing as soon as it opens. The
 * Worker and its object URLs are freed when the view unmounts or shows another Block. */
export function BlockView({
  id,
  registry,
  pack,
  wasm,
  covered,
  onArrived,
  onLive,
  onClosed,
}: {
  id: string;
  registry: string;
  /** The address of the Block's pack. */
  pack: string;
  wasm: string;
  /** The page's picture still covers the view. */
  covered: boolean;
  /** Called each time a file, a piece of the simulator or a message of its session arrives. */
  onArrived?: () => void;
  /** Called once the Block is drawn and its first frame is in. */
  onLive?: () => void;
  /** Called when its session ends, as when its files do not load. */
  onClosed?: () => void;
}) {
  const [source, setSource] = useState<SessionSource | null>(null);
  const tell = useRef({ onArrived, onLive, onClosed });
  tell.current = { onArrived, onLive, onClosed };
  const [drawn, setDrawn] = useState(false);
  const [framed, setFramed] = useState(false);
  useEffect(() => {
    if (drawn) tell.current.onLive?.();
  }, [drawn, framed]);
  const unseen = useUnseen();
  const rests = useRef(unseen);
  rests.current = unseen;
  // The page paused the Block, or did not start it, because nobody sees it.
  const waits = useRef(false);
  useEffect(() => {
    if (unseen || !waits.current || source === null) return;
    waits.current = false;
    source.send({ cmd: "play" }).catch(() => {});
  }, [unseen, source]);
  useEffect(() => {
    const base = new URL(wasm, document.baseURI);
    const arrived = () => tell.current.onArrived?.();
    const from = new URL(registry, document.baseURI);
    // A page kept open since before a deploy names a pack that is gone, and then the registry has the files.
    const packed = fetchPack(pack, arrived).catch(() => null);
    const get: Get = async (url, init) => {
      const bytes = init === undefined ? (await packed)?.get(url.href.slice(from.href.length)) : undefined;
      if (bytes !== undefined) return bytes;
      const fetched = await fetchBytes(url, init);
      arrived();
      return fetched;
    };
    const opened = workerSource(
      () => new Worker(new URL("worker.js", base), { type: "module" }),
      () => loadBlock(new URL("index.json", from), id, get),
      arrived,
      async () => {
        const scene = (await packed)?.get("scene.json");
        return scene === undefined ? undefined : new TextDecoder().decode(scene);
      }
    );
    let started = false;
    const off = opened.subscribe((message) => {
      if (message.type === "scene") {
        if (!started) {
          started = true;
          if (rests.current) waits.current = true;
          else opened.send({ cmd: "play" }).catch(() => {});
        }
      }
      if (message.type === "closed") tell.current.onClosed?.();
      if (message.type === "frame") {
        setFramed(true);
        if (message.state === "playing" && rests.current && !waits.current) {
          waits.current = true;
          opened.send({ cmd: "pause" }).catch(() => {});
        }
      }
      if (message.type === "frame" && performance.getEntriesByName(`orbe:first-frame:${id}`).length === 0) {
        performance.mark(`orbe:first-frame:${id}`);
      }
    });
    setSource(opened);
    return () => {
      off();
      opened.close();
    };
  }, [id, pack, registry, wasm]);
  return source === null ? null : <Viewer covered={covered} onCreated={expose} onSceneBuilt={() => setDrawn(true)} page={at.block(id)} pageScroll source={source} />;
}

/** A source that shows one scene and runs nothing. */
function stillSource(scene: SceneMessage): SessionSource {
  return {
    subscribe(listener) {
      listener(scene);
      return () => {};
    },
    send: () => Promise.reject(new Error("this page shows the part with no circuit; a Block's page runs one")),
    close() {},
  };
}

/** One part on its own, from the scene message the build wrote with orbe-wasm's `partScene`. */
export function PartView({ url }: { url: string }) {
  const [source, setSource] = useState<SessionSource | null>(null);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    let current = true;
    fetch(url)
      .then((response) => (response.ok ? response.json() : Promise.reject(new Error("load"))))
      .then((scene: SceneMessage) => current && setSource(stillSource(scene)))
      .catch(() => current && setFailed(true));
    return () => {
      current = false;
    };
  }, [url]);
  if (failed) return <p className="absolute inset-x-0 bottom-0 bg-screen px-6 pt-2 pb-4 text-center text-[15px]">The 3D model could not load.</p>;
  return source === null ? null : <Viewer onCreated={expose} pageScroll source={source} />;
}
