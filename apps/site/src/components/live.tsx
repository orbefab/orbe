// The 3D views, in a chunk of their own that a page loads once it shows one, so a page without
// one never loads three.js.
import { type BlockFiles, fetchBytes, type Get, loadBlock, type SceneMessage, type SessionSource, Viewer, type ViewerProps, workerSource } from "@orbe/viewer";
import type { RootState } from "@react-three/fiber";
import { useEffect, useRef, useState } from "react";
import { type Mistake, withMistake } from "../mistakes";
import { useUnseen } from "./use-hidden";

/** The canvas's live state, for the site's own browser checks, as the viewer page does. */
const expose: NonNullable<ViewerProps["onCreated"]> = (state) => Object.assign(window, { orbeViewer: { get: state.get } });

/** How high a part is lifted out, in the drawing's mm, and for how long, in ms. */
const LIFT = { mm: 22, ms: 420 };

/** Lifts the part named `ref` out of the drawn scene, or puts it down into it. */
function lift(ref: string, up: boolean): void {
  const { orbeViewer } = window as { orbeViewer?: { get(): RootState } };
  const part = orbeViewer?.get().scene.getObjectByName(`@${ref}`);
  if (part === undefined || window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
  const rest = part.position.z;
  const begun = performance.now();
  const move = () => {
    const t = Math.min(1, (performance.now() - begun) / LIFT.ms);
    const eased = 1 - (1 - t) ** 3;
    part.position.z = rest + LIFT.mm * (up ? eased : 1 - eased);
    part.visible = !up || t < 1;
    if (t < 1) requestAnimationFrame(move);
  };
  move();
}

/** A Block from the registry, live in orbe-wasm's Worker, playing as soon as it opens. The
 * Worker and its object URLs are freed when the view unmounts or shows another Block. */
export function BlockView({
  id,
  registry,
  wasm,
  mistake = null,
  focus,
  quiet = false,
  onSource,
  onArrived,
  onLive,
  onClosed,
}: {
  id: string;
  registry: string;
  wasm: string;
  /** Run the Block with this mistake in it. The circuit before it stays drawn until the new one opens. */
  mistake?: Mistake | null;
  /** The parts the camera frames. */
  focus?: readonly string[] | undefined;
  /** The page says what goes wrong itself. */
  quiet?: boolean;
  /** Called with each session once its circuit is in. */
  onSource?: (source: SessionSource) => void;
  /** Called each time a file, a piece of the simulator or a message of its session arrives. */
  onArrived?: () => void;
  /** Called once the Block is drawn and its first frame is in. */
  onLive?: () => void;
  /** Called when its session ends, as when its files do not load. */
  onClosed?: () => void;
}) {
  const [source, setSource] = useState<SessionSource | null>(null);
  const tell = useRef({ onArrived, onLive, onClosed, onSource });
  tell.current = { onArrived, onLive, onClosed, onSource };
  const [drawn, setDrawn] = useState(false);
  const [framed, setFramed] = useState(false);
  useEffect(() => {
    if (drawn && framed) tell.current.onLive?.();
  }, [drawn, framed]);
  const unseen = useUnseen();
  const rests = useRef(unseen);
  rests.current = unseen;
  // The page paused the Block, or did not start it, because nobody sees it.
  const waits = useRef(false);
  const loaded = useRef<{ readonly id: string; readonly files: Promise<BlockFiles> } | null>(null);
  // The session on show, which runs on until the next one opens.
  const shown = useRef<SessionSource | null>(null);
  useEffect(() => () => shown.current?.close(), []);
  // The part the last mistake took out, which comes down again when the Block runs without it.
  const gone = useRef<string | undefined>(undefined);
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
    if (loaded.current?.id !== id) loaded.current = { id, files: loadBlock(new URL("index.json", new URL(registry, document.baseURI)), id, get) };
    const { files } = loaded.current;
    const out = mistake?.edit.out;
    if (out !== undefined) lift(out, true);
    const opened = workerSource(
      () => new Worker(new URL("worker.js", base), { type: "module" }),
      () => files.then((good) => (mistake === null ? good : withMistake(good, mistake))),
      arrived
    );
    let started = false;
    const off = opened.subscribe((message) => {
      if (message.type === "scene") {
        if (!started) {
          started = true;
          setSource(opened);
          shown.current?.close();
          shown.current = opened;
          tell.current.onSource?.(opened);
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
    setSource((was) => was ?? opened);
    return () => {
      off();
      if (shown.current !== opened) opened.close();
    };
  }, [id, registry, wasm, mistake]);
  const built = () => {
    setDrawn(true);
    const back = gone.current;
    gone.current = mistake?.edit.out;
    if (back !== undefined && back !== gone.current) lift(back, false);
  };
  return source === null ? null : <Viewer onCreated={expose} {...(focus === undefined ? {} : { focus })} onSceneBuilt={built} pageScroll quiet={quiet} source={source} />;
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
