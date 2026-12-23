// The 3D views, in a chunk of their own that a page loads once it shows one, so a page without
// one never loads three.js.
import { fetchBytes, type Get, loadBlock, type Ref, type SceneMessage, type SessionSource, Viewer, type ViewerProps, workerSource } from "@orbe/viewer";
import { useEffect, useRef, useState } from "react";
import { useHidden } from "./use-hidden";

/** The canvas's live state, for the site's own browser checks, as the viewer page does. */
const expose: NonNullable<ViewerProps["onCreated"]> = (state) => Object.assign(window, { orbeViewer: { get: state.get } });

/** Press and release of the part the page named. */
export interface ButtonHold {
  press: () => void;
  release: () => void;
}

/** A Block from the registry, live in orbe-wasm's Worker, playing as soon as it opens. The
 * Worker and its object URLs are freed when the view unmounts or shows another Block. */
export function BlockView({
  id,
  registry,
  wasm,
  hold,
  press,
  onArrived,
  onLive,
  onClosed,
  away = false,
}: {
  id: string;
  registry: string;
  wasm: string;
  hold: { current: ButtonHold | null };
  /** The part the page named. The press waits until the scene is open. */
  press: Ref | null;
  /** Called each time a file, a piece of the simulator or a message of its session arrives. */
  onArrived?: () => void;
  /** Called once the Block is drawn and its first frame is in. */
  onLive?: () => void;
  /** Called when its session ends, as when its files do not load. */
  onClosed?: () => void;
  /** The page shows the view off screen. A Block that plays waits then, as it does in a hidden
   * tab, and goes on when it is back. One the person paused stays paused. */
  away?: boolean;
}) {
  const [source, setSource] = useState<SessionSource | null>(null);
  const [pressedAt, setPressedAt] = useState<number | null>(null);
  const tell = useRef({ onArrived, onLive, onClosed });
  tell.current = { onArrived, onLive, onClosed };
  const [drawn, setDrawn] = useState(false);
  const [framed, setFramed] = useState(false);
  useEffect(() => {
    if (drawn && framed) tell.current.onLive?.();
  }, [drawn, framed]);
  const hidden = useHidden();
  const unseen = away || hidden;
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
      () => loadBlock(new URL("index.json", new URL(registry, document.baseURI)), id, get),
      arrived
    );
    let started = false;
    let button: Ref | null = null;
    let held = false;
    let want = false;
    // The session's time while it is paused, so the viewer can say a press waits for Play.
    let pausedAt: number | null = null;
    const pressButton = () => {
      if (button === null || held) return;
      held = true;
      if (pausedAt !== null) setPressedAt(pausedAt);
      opened.send({ cmd: "press", ref: button }).catch(() => {
        held = false;
      });
    };
    const api: ButtonHold = {
      press() {
        want = true;
        pressButton();
      },
      release() {
        want = false;
        if (!held || button === null) return;
        const ref = button;
        held = false;
        opened.send({ cmd: "release", ref }).catch(() => {});
      },
    };
    const off = opened.subscribe((message) => {
      if (message.type === "scene") {
        // A new scene follows an open, which restarts the session and drops a held press.
        button = press;
        held = false;
        pausedAt = null;
        setPressedAt(null);
        if (!started) {
          started = true;
          if (rests.current) waits.current = true;
          else opened.send({ cmd: "play" }).catch(() => {});
        }
        if (want) pressButton();
      }
      if (message.type === "closed") tell.current.onClosed?.();
      if (message.type === "frame") {
        setFramed(true);
        pausedAt = message.state === "paused" ? message.t_ps : null;
        if (message.state === "playing" && rests.current && !waits.current) {
          waits.current = true;
          opened.send({ cmd: "pause" }).catch(() => {});
        }
      }
      if (message.type === "frame" && performance.getEntriesByName(`orbe:first-frame:${id}`).length === 0) {
        performance.mark(`orbe:first-frame:${id}`);
      }
    });
    hold.current = api;
    setSource(opened);
    return () => {
      api.release();
      if (hold.current === api) hold.current = null;
      off();
      opened.close();
    };
  }, [hold, id, press, registry, wasm]);
  return source === null ? null : <Viewer onCreated={expose} onSceneBuilt={() => setDrawn(true)} pageScroll pressedAt={pressedAt} source={source} />;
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
