// The 3D views, in a chunk of their own that a page loads once it shows one, so a page without
// one never loads three.js.
import { fetchBytes, type Get, type Guide, loadBlock, type SceneMessage, type SessionSource, type Story, useWays, Viewer, type ViewerProps, workerSource } from "@orbe/viewer";
import { useEffect, useRef, useState } from "react";
import type { Shown } from "./circuit-stage";
import { useHidden } from "./use-hidden";

/** The canvas's live state, for the site's own browser checks, as the viewer page does. */
const expose: NonNullable<ViewerProps["onCreated"]> = (state) => Object.assign(window, { orbeViewer: { get: state.get } });

/** A Block from the registry, live in orbe-wasm's Worker, playing as soon as it opens. The
 * Worker and its object URLs are freed when the view unmounts or shows another Block. */
export function BlockView({
  id,
  registry,
  wasm,
  onArrived,
  onLive,
  onClosed,
  shown,
  buildPage,
  folded = false,
}: {
  id: string;
  registry: string;
  wasm: string;
  /** Called each time a file, a piece of the simulator or a message of its session arrives. */
  onArrived?: () => void;
  /** Called once the Block is drawn and its first frame is in. */
  onLive?: () => void;
  /** Called when its session ends, as when its files do not load. */
  onClosed?: () => void;
  /** The page's own row of views. Without it the view draws one. */
  shown?: Shown | undefined;
  /** Where Build opens from a frame on another page that is too small for it. */
  buildPage?: string | undefined;
  /** The controls start folded into one button. */
  folded?: boolean;
}) {
  const [source, setSource] = useState<SessionSource | null>(null);
  const tell = useRef({ onArrived, onLive, onClosed });
  tell.current = { onArrived, onLive, onClosed };
  const [guide, setGuide] = useState<Guide>();
  const [story, setStory] = useState<Story>();
  const { level } = useWays();
  const [drawn, setDrawn] = useState(false);
  const [framed, setFramed] = useState(false);
  useEffect(() => {
    if (drawn && framed) tell.current.onLive?.();
  }, [drawn, framed]);
  const unseen = useHidden();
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
    const get: Get = async (url, init) => {
      const bytes = await fetchBytes(url, init);
      arrived();
      return bytes;
    };
    const opened = workerSource(
      () => new Worker(new URL("worker.js", base), { type: "module" }),
      () => loadBlock(new URL("index.json", new URL(registry, document.baseURI)), id, get).then((block) => {
        // A Block has no place for its steps yet, so the trial has them beside the registry.
        void fetch(new URL(`stories/${id}.json`, document.baseURI)).then(async (response) => response.ok && setStory((await response.json()) as Story));
        return fetch(new URL(`guides/${id}.json`, document.baseURI)).then(async (response) => {
          if (response.ok) setGuide((await response.json()) as Guide);
          return block;
        });
      }),
      arrived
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
  }, [id, registry, wasm]);
  return source === null ? null : (
    <Viewer
      folded={folded}
      guide={guide}
      story={level === "2" ? story : undefined}
      onCreated={expose}
      onSceneBuilt={() => setDrawn(true)}
      pageScroll
      source={source}
      {...(buildPage === undefined ? {} : { buildPage })}
      {...shown}
    />
  );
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
