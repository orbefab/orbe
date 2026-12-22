// Adapted from maker-sandbox (MIT, Copyright 2026 Alwurts).
// The viewer: the scene on the whole canvas, and the cards, chips and bars over it. The cards
// sit on two rails, and the scene moves into the room they leave through the camera's view
// offset, so a click still lands on what it shows.

import { Canvas, type RootState, useFrame, useThree } from "@react-three/fiber";
import {
  Component,
  type ReactNode,
  Suspense,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useReducer,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { Box3, Color, type Object3D, Vector3 } from "three";
import { type DrawnScene, drawnBoxes, tagOf } from "./draw";
import type { CameraMode } from "./camera-frame";
import { CameraRig, createCameraPad, createFramingStore } from "./camera-rig";
import { Card, NetworkBody, PartBody, ProbesBody, SerialBody, useProbeRead, WarningsBody } from "./cards";
import {
  type CardId,
  CARDS,
  crowded,
  type Desk,
  type DeskAction,
  deskReducer,
  phoneCard,
  type Rail,
  railCards,
  readDesk,
  shows,
  squeezed,
  type Surface,
  titleAction,
  withoutInputs,
} from "./desk";
import { CameraPadView, ChipRow, ViewBar } from "./desk-view";
import { useSize, useTraced } from "./hooks";
import { createHoverStore, type HoverStore } from "./hover";
import { InputsBody } from "./inputs";
import { type Hold, holdOf, openWarnings, PlayBar } from "./play-bar";
import type { Command, FrameMessage, Ref, Reply, SceneMessage, ScreenImage } from "./protocol";
import {
  type Box,
  findPins,
  fmt,
  keepProbes,
  PART_FIELDS,
  pinProbe,
  pinsOf,
  pinsToOffer,
  type Probe,
  PROBE_COLOURS,
  probeValue,
  readProbes,
  repinProbe,
  unstack,
} from "./readings";
import { instanceAt } from "./refs";
import { type Pick, SceneView } from "./scene-view";
import { commandLine, errorText, type SessionSource } from "./session";
import { useStageTheme } from "./stage-theme";
import { freeRooms, type Rect } from "./view-fit";

class ShowError extends Component<{ children: ReactNode }, { error: Error | null }> {
  override state = { error: null as Error | null };
  static getDerivedStateFromError(error: Error) {
    return { error };
  }
  override render() {
    const { error } = this.state;
    return error === null ? (
      this.props.children
    ) : (
      <pre className="absolute inset-0 m-0 whitespace-pre-wrap p-4 font-orbe-mono text-[13px] text-orbe-bad">{error.message}</pre>
    );
  }
}

/** Reads and writes one key of the page's storage, and shrugs off a page that has none. */
const stored = {
  get(key: string): string | null {
    try {
      return window.localStorage.getItem(key);
    } catch {
      return null;
    }
  },
  set(key: string, value: string) {
    try {
      window.localStorage.setItem(key, value);
    } catch {
      // A private window or a sandboxed frame keeps nothing, and the viewer works the same.
    }
  },
};

/** Narrower than this, the viewer shows one card under the play bar. */
const PHONE_PX = 600;
/** A phone's card takes at most this share of the viewer's height. */
const PHONE_CARD_SHARE = 0.42;
/** How often the cards read `get` while the session plays, in ms of wall time. */
const READ_MS = 100;
/** A phone shows one card, which its title folds, so the stage folds none. */
const NO_FOLDS: ReadonlySet<CardId> = new Set();

/** Clamps a box `width` by `height` placed at `x`, `y` inside `bounds` wide and tall. */
const inside = (x: number, y: number, width: number, height: number, bounds: { width: number; height: number }) => ({
  x: Math.max(4, Math.min(x, bounds.width - width - 4)),
  y: Math.max(4, Math.min(y, bounds.height - height - 4)),
});

/** A tip near the pointer that never leaves the viewer's box. */
function Tip({ x, y, box, children, testid, interactive = false }: { x: number; y: number; box: HTMLElement | null; children: ReactNode; testid: string; interactive?: boolean }) {
  const node = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const tip = node.current;
    if (tip === null || box === null) return;
    const bounds = box.getBoundingClientRect();
    const at = inside(x - bounds.left + 14, y - bounds.top + 14, tip.offsetWidth, tip.offsetHeight, bounds);
    tip.style.transform = `translate(${at.x}px, ${at.y}px)`;
    tip.style.visibility = "visible";
  });
  return (
    <div
      className={`absolute left-0 top-0 z-30 max-w-[min(360px,calc(100%-8px))] rounded-md border border-orbe-line bg-orbe-panel px-2 py-1 font-orbe-mono text-[12px] text-orbe-fg shadow-lg ${interactive ? "pointer-events-auto" : "pointer-events-none"}`}
      data-testid={testid}
      ref={node}
      style={{ visibility: "hidden" }}
    >
      {children}
    </div>
  );
}

/** The most pins a tip names. A part with more says how many it has. */
const OFFER_NAMED = 6;

/** What `get` reads at `ref`, as one line. A part with no single reading names its pins. */
function ReadLine({ scene, source, refName }: { scene: SceneMessage | null; source: SessionSource; refName: Ref }) {
  const reading = useProbeRead(source, refName);
  const value = probeValue(reading);
  const offer = scene === null ? [] : pinsToOffer(scene, refName, reading);
  if (offer.length > 0) return <div className="text-orbe-muted">no single reading: {offer.length > OFFER_NAMED ? `pin one of its ${offer.length} pins` : `pin ${offer.join(", ")}`}</div>;
  return (
    <div className={value === null && reading !== undefined ? "text-orbe-warn" : "text-orbe-probe"}>
      {reading === undefined ? "reading…" : value === null ? `missing${reading.ok ? "" : `: ${reading.message}`}` : fmt(value.value, value.unit)}
    </div>
  );
}

/** The tip for what is under the pointer. Over a pinned probe, whose label already names it and
 * reads it, the tip keeps only what that label does not say, and is gone when that is nothing. */
function HoverLabel({ hover, box, scene, source, probing, probes }: { hover: HoverStore; box: HTMLElement | null; scene: SceneMessage | null; source: SessionSource; probing: boolean; probes: readonly Probe[] }) {
  const hovered = useSyncExternalStore(hover.subscribe, hover.get);
  if (hovered === null) return null;
  const pinned = probes.some((probe) => probe.ref === hovered.ref);
  if (pinned && hovered.strip === undefined && hovered.why === undefined && hovered.error === undefined) return null;
  return (
    <Tip box={box} testid="hover-label" x={hovered.x} y={hovered.y}>
      {pinned ? null : <div>{hovered.ref}</div>}
      {hovered.strip === undefined ? null : <div className="text-orbe-muted">{hovered.strip}</div>}
      {hovered.why === undefined ? null : <div className="text-orbe-muted">not simulated: {hovered.why}</div>}
      {hovered.error === undefined ? null : <div className="text-orbe-bad">error: {hovered.error}</div>}
      {probing && !pinned ? <ReadLine refName={hovered.ref} scene={scene} source={source} /> : null}
    </Tip>
  );
}

/** The instances and wires the viewer could not draw, which the rest of the scene draws
 * around, and the commands the session refused or never got. */
function Errors({ errors }: { errors: readonly string[] }) {
  if (errors.length === 0) return null;
  return (
    <pre
      className="pointer-events-none absolute inset-x-3 bottom-14 z-10 m-0 max-h-[30%] overflow-hidden whitespace-pre-wrap rounded-md bg-orbe-panel/90 p-2 font-orbe-mono text-[12px] text-orbe-bad"
      data-testid="errors"
    >
      {errors.join("\n")}
    </pre>
  );
}

/** Paints the canvas clear colour and the scene background from the page theme. */
function StageBackdrop({ color }: { color: string }) {
  const gl = useThree((state) => state.gl);
  const scene = useThree((state) => state.scene);
  useLayoutEffect(() => {
    const next = new Color(color);
    scene.background = next;
    gl.setClearColor(next);
  }, [color, gl, scene]);
  return null;
}

/** The part a ref belongs to: the deepest instance whose ref it starts with. */
function partObject(built: DrawnScene, ref: Ref): Object3D | null {
  let best: Object3D | null = null;
  let length = 0;
  built.root.traverse((object) => {
    const tag = tagOf(object);
    if (tag?.instance === undefined) return;
    if ((ref === tag.ref || ref.startsWith(`${tag.ref}.`)) && tag.ref.length > length) {
      best = object;
      length = tag.ref.length;
    }
  });
  return best;
}

const point = new Vector3();
/** Where a probe's label sits from its marker's corner, in CSS px. */
const LABEL_LEFT = 14;
const LABEL_TOP = -4;

/** Moves each probe's marker to where it was pinned, or to its part's middle, each frame. A
 * marker past the edge stays on the edge, and its label turns to the side with room. A label
 * that would cover another moves down below it. */
function ProbeMarks({ probes, built, marks }: { probes: readonly Probe[]; built: DrawnScene | null; marks: Map<Ref, HTMLElement> }) {
  const places = useMemo(
    () =>
      probes.map((probe) => {
        if (probe.at !== undefined) return new Vector3(...probe.at);
        const part = built === null ? null : partObject(built, probe.ref);
        return part === null ? null : new Box3().setFromObject(part).getCenter(new Vector3());
      }),
    [probes, built],
  );
  useFrame(({ camera, size }) => {
    const labels: { label: HTMLElement; box: Box }[] = [];
    probes.forEach((probe, k) => {
      const node = marks.get(probe.ref);
      const place = places[k];
      if (node === undefined) return;
      if (place === null || place === undefined) {
        node.style.visibility = "hidden";
        return;
      }
      point.copy(place).project(camera);
      if (point.z > 1) {
        node.style.visibility = "hidden";
        return;
      }
      const x = Math.max(6, Math.min(size.width - 6, ((point.x + 1) / 2) * size.width));
      const y = Math.max(10, Math.min(size.height - 10, ((1 - point.y) / 2) * size.height));
      node.style.transform = `translate(${x - 5}px, ${y - 5}px)`;
      node.style.visibility = "visible";
      const label = node.lastElementChild as HTMLElement | null;
      if (label === null) return;
      const left = x + LABEL_LEFT + label.offsetWidth > size.width - 4 ? -(label.offsetWidth + 6) : LABEL_LEFT;
      label.style.left = `${left}px`;
      labels.push({ label, box: { x: x - 5 + left, y: y - 5 + LABEL_TOP, width: label.offsetWidth, height: label.offsetHeight } });
    });
    const down = unstack(labels.map(({ box }) => box));
    labels.forEach(({ label }, k) => {
      label.style.top = `${LABEL_TOP + (down[k] ?? 0)}px`;
    });
  });
  return null;
}

/** The room a warned part's mark leaves around it, and the least it measures, in CSS px. */
const MARK_PAD = 6;
const MARK_MIN = 30;

/** Moves `mark` around the part `warned` belongs to, as the camera draws its box, each frame. A
 * part out of the picture has its mark on the edge it left by. */
function WarnedMark({ warned, built, mark }: { warned: Ref | null; built: DrawnScene | null; mark: { readonly current: HTMLElement | null } }) {
  const corners = useMemo(() => {
    const part = built === null || warned === null ? null : partObject(built, warned);
    if (part === null) return null;
    const { min, max } = new Box3().setFromObject(part);
    return [0, 1, 2, 3, 4, 5, 6, 7].map((k) => new Vector3(k & 1 ? max.x : min.x, k & 2 ? max.y : min.y, k & 4 ? max.z : min.z));
  }, [built, warned]);
  useFrame(({ camera, size }) => {
    const node = mark.current;
    if (node === null) return;
    const seen = corners?.map((corner) => point.copy(corner).project(camera).toArray()) ?? [];
    if (seen.length === 0 || seen.some(([, , z]) => z > 1)) {
      node.style.visibility = "hidden";
      return;
    }
    /** Where the mark starts and how long it is along one side of the picture, `room` px long. */
    const span = (at: readonly number[], room: number) => {
      const [low, high] = [Math.min(...at) - MARK_PAD, Math.max(...at) + MARK_PAD];
      const short = Math.max(0, MARK_MIN - (high - low)) / 2;
      const from = Math.max(2, Math.min(room - MARK_MIN - 2, low - short));
      return { from, length: Math.max(MARK_MIN, Math.min(room - 2, high + short) - from) };
    };
    const x = span(seen.map(([x]) => ((x + 1) / 2) * size.width), size.width);
    const y = span(seen.map(([, y]) => ((1 - y) / 2) * size.height), size.height);
    node.style.transform = `translate(${x.from}px, ${y.from}px)`;
    node.style.width = `${x.length}px`;
    node.style.height = `${y.length}px`;
    node.style.visibility = "visible";
  });
  return null;
}

/** The room left of `right`, right of `left`, and between `top` and `bottom`, or null when it is
 * the whole box. */
/** The rooms, rounded to whole pixels, as one string, so a move under 1 px measures as no move. */
function roomsKey(rooms: readonly Rect[]): string {
  return rooms.map(({ x, y, width, height }) => [x, y, width, height].map(Math.round).join(",")).join(" ");
}

/** What the probe tool does, said for the pointer in use, and a button that ends it. */
function ProbingNote({ touch, end }: { touch: boolean; end: () => void }) {
  return (
    <div
      className="pointer-events-auto flex w-fit max-w-full items-center gap-2 rounded-md border border-orbe-probe/60 bg-orbe-panel py-1 pl-2.5 pr-1 font-orbe-mono text-[11px] text-orbe-probe shadow-[0_4px_16px_rgba(0,0,0,0.25)] backdrop-blur-sm"
      data-testid="probing"
    >
      <span className="min-w-0">{touch ? "⌖ Tap a pin, a hole or a part to probe it" : "⌖ Click a pin, a hole or a part to probe it"}</span>
      <button
        className="h-7 shrink-0 rounded border border-orbe-probe/60 px-2.5 text-orbe-probe hover:bg-orbe-probe/15"
        data-testid="probing-end"
        onClick={end}
        type="button"
      >
        {touch ? "Done" : "Done (Esc)"}
      </button>
    </div>
  );
}

interface DeskProps {
  scene: SceneMessage;
  source: SessionSource;
  send: (command: Command, reportRefusal?: boolean) => Promise<Reply | null>;
  desk: Desk;
  dispatch: (action: DeskAction) => void;
  phone: boolean;
  size: { width: number; height: number };
  probes: readonly Probe[];
  setProbes: (next: (list: readonly Probe[]) => readonly Probe[]) => void;
  probing: boolean;
  setProbing: (on: boolean) => void;
  /** The last pointer was a finger or a pen, so the page says tap rather than click. */
  touch: boolean;
  marks: Map<Ref, HTMLElement>;
  unread: Readonly<Partial<Record<CardId, number>>>;
  /** The session has sent a network line, so the Network chip has something to show. */
  networked: boolean;
  /** The scene has something to set, so the Inputs chip shows. */
  settable: boolean;
  /** The session's time, in ps, when a part was last pressed while paused, or null. */
  waiting: number | null;
  /** The part Hold to press drives, or null for no such button. */
  hold: Hold | null;
  bar: ReactNode;
  pad: ReactNode;
  onFree: (free: Rect[] | null) => void;
}

/** The play bar, the rails of cards, the chips and the probe markers. It reads `get` for the
 * Part and Probes cards, so those reads redraw only this layer. */
function DeskLayer({ scene, source, send, desk, dispatch, phone, size, probes, setProbes, probing, setProbing, touch, marks, unread, networked, settable, waiting, hold, bar, pad, onFree }: DeskProps) {
  const part = desk.selected;
  const partOpen = part !== null && shows(desk, "part", phone) && desk.cards.part === "open";
  const allPins = useMemo(() => (part === null ? [] : pinsOf(scene, part)), [scene, part]);
  // A filter belongs to the part it was typed for.
  const [typed, setTyped] = useState<{ part: Ref | null; text: string }>({ part: null, text: "" });
  const filter = typed.part === part ? typed.text : "";
  const found = useMemo(() => findPins(allPins, filter), [allPins, filter]);
  const pinList = useMemo(
    () => ({ ...found, total: allPins.length, filter, setFilter: (text: string) => setTyped({ part, text }) }),
    [found, allPins.length, filter, part],
  );
  const pins = found.shown;
  const refs = useMemo(() => {
    const list: Ref[] = partOpen && part !== null ? [part, ...pins.map((name) => `${part}.${name}` as Ref)] : [];
    for (const { ref } of probes) if (!list.includes(ref)) list.push(ref);
    return list;
  }, [partOpen, part, pins, probes]);
  const reads = useTraced(source, refs, [...PART_FIELDS.map(({ field }) => field)], READ_MS);

  const [left, setLeft] = useState<HTMLElement | null>(null);
  const [right, setRight] = useState<HTMLElement | null>(null);
  const [top, setTop] = useState<HTMLElement | null>(null);
  const topHeight = useSize(top).height;
  const leftHeight = useSize(left).height;
  const rightHeight = useSize(right).height;
  const railWidth = Math.round(Math.min(380, Math.max(260, size.width * 0.3)));
  const gutter = phone ? 8 : 12;
  const folds = useMemo(
    () => new Set([...squeezed(desk, "left", leftHeight), ...squeezed(desk, "right", rightHeight), ...crowded(desk, size.width - 2 * railWidth - 3 * gutter, railWidth)]),
    [desk, leftHeight, rightHeight, size.width, railWidth, gutter],
  );
  const cardNodes = useRef(new Map<CardId, HTMLElement>());
  const playBar = useRef<HTMLElement | null>(null);
  const bottom = useRef<HTMLDivElement>(null);
  const [padBox, setPadBox] = useState<HTMLDivElement | null>(null);
  const padHeight = useSize(padBox).height;
  const one = useRef<HTMLDivElement>(null);
  const free = useRef<Rect[] | null>(null);

  // The room the cards leave, measured after each layout and whenever a card's size changes.
  const measure = useCallback(() => {
    const { width, height } = size;
    if (width === 0) return;
    const box = bottom.current?.offsetParent?.getBoundingClientRect();
    if (box === undefined) return;
    const rect = (node: Element | null | undefined) => {
      const at = node?.getBoundingClientRect();
      return at === undefined || at.width === 0 ? null : { left: at.left - box.left, right: at.right - box.left, top: at.top - box.top, bottom: at.bottom - box.top };
    };
    const padAt = rect(padBox?.firstElementChild);
    const cardsShow = !desk.sceneOnly && (phone ? phoneCard(desk) !== null : railCards(desk, "left").length + railCards(desk, "right").length > 0);
    let next: Rect[] | null = null;
    if (cardsShow || padAt !== null) {
      const floor = Math.min(rect(bottom.current)?.top ?? height, phone ? (padAt?.top ?? height) : height);
      if (phone) {
        const top = rect(one.current)?.bottom ?? rect(playBar.current)?.bottom ?? 0;
        next = [{ x: 0, y: top, width, height: Math.max(0, floor - top) }];
      } else {
        // Each rail's cards as one box, and the pad. The rooms around them are where the board
        // may go, and the camera picks the one that shows it largest.
        const stack = (rail: Rail): Rect | null => {
          const boxes = railCards(desk, rail)
            .map((card) => rect(cardNodes.current.get(card)))
            .filter((box) => box !== null);
          if (boxes.length === 0) return null;
          const left = Math.min(...boxes.map((box) => box.left));
          const top = Math.min(...boxes.map((box) => box.top));
          return { x: left, y: top, width: Math.max(...boxes.map((box) => box.right)) - left, height: Math.max(...boxes.map((box) => box.bottom)) - top };
        };
        const covered = [stack("left"), stack("right"), padAt === null ? null : { x: padAt.left, y: padAt.top, width: padAt.right - padAt.left, height: padAt.bottom - padAt.top }];
        next = freeRooms({ x: 0, y: 0, width, height: floor }, covered.filter((box) => box !== null));
      }
    }
    const was = free.current;
    if (was === next || (was !== null && next !== null && roomsKey(was) === roomsKey(next))) return;
    free.current = next;
    onFree(next);
  }, [desk, left, onFree, padBox, phone, right, size]);
  useLayoutEffect(measure);
  useEffect(() => {
    const observer = new ResizeObserver(() => measure());
    for (const node of [left, right, top, bottom.current, padBox, one.current, playBar.current]) if (node) observer.observe(node);
    for (const node of cardNodes.current.values()) observer.observe(node);
    return () => observer.disconnect();
  });

  const pin = useCallback((ref: Ref) => setProbes((list) => pinProbe(list, { ref })), [setProbes]);
  const unpin = useCallback((ref: Ref) => setProbes((list) => list.filter((probe) => probe.ref !== ref)), [setProbes]);
  const repin = useCallback((from: Ref, to: Ref) => setProbes((list) => repinProbe(list, from, to)), [setProbes]);
  const body = (card: CardId) => {
    switch (card) {
      case "part":
        return <PartBody part={part} pin={pin} pinList={pinList} reads={reads} scene={scene} source={source} />;
      case "probes":
        return <ProbesBody probes={probes} probing={probing} reads={reads} repin={repin} scene={scene} setProbing={setProbing} unpin={unpin} />;
      case "inputs":
        return <InputsBody scene={scene} send={send} source={source} />;
      case "serial":
        return <SerialBody source={source} />;
      case "warnings":
        return <WarningsBody source={source} />;
      case "network":
        return <NetworkBody source={source} />;
    }
  };
  const drop = (card: CardId) => (x: number, y: number) => {
    const box = bottom.current?.offsetParent?.getBoundingClientRect();
    if (box === undefined) return;
    const rail: Rail = x - box.left < box.width / 2 ? "left" : "right";
    const before = railCards(desk, rail).find((each) => {
      if (each === card) return false;
      const at = cardNodes.current.get(each)?.getBoundingClientRect();
      return at !== undefined && y < at.top + at.height / 2;
    });
    dispatch({ type: "move", card, rail, before: before ?? null });
  };
  const card = (id: CardId, wide: boolean, extra = "") => {
    const squeezedNow = folds.has(id);
    return (
      <Card
        badge={unread[id] ?? 0}
        className={extra}
        folded={desk.cards[id] === "folded" || (wide && squeezedNow)}
        id={id}
        key={id}
        nodeRef={(node) => {
          if (node === null) cardNodes.current.delete(id);
          else cardNodes.current.set(id, node);
        }}
        onClose={() => dispatch({ type: "close", card: id })}
        onDrop={drop(id)}
        onFold={() => dispatch({ type: titleAction(squeezedNow && wide), card: id })}
        onSwap={() => dispatch({ type: "swap", card: id })}
        title={id === "part" && part !== null ? part : CARDS[id].title}
        wide={wide}
      >
        {body(id)}
      </Card>
    );
  };
  const solo = phone ? phoneCard(desk) : null;
  const hide = desk.sceneOnly;
  return (
    <>
      {probes.map(({ ref }, k) => {
        const reading = reads.got.get(ref);
        const value = probeValue(reading);
        const colour = PROBE_COLOURS[k % PROBE_COLOURS.length];
        const offer = pinsToOffer(scene, ref, reading).length > 0;
        return (
          <div
            className="pointer-events-none absolute left-0 top-0 z-[5]"
            data-testid="probe-mark"
            key={ref}
            ref={(node) => {
              if (node === null) marks.delete(ref);
              else marks.set(ref, node);
            }}
            style={{ visibility: "hidden" }}
          >
            <span className="block h-2.5 w-2.5 rounded-full border-2 border-black/40" style={{ background: colour }} />
            <span
              className="absolute left-3.5 top-[-4px] whitespace-nowrap rounded border border-l-[3px] border-orbe-line bg-orbe-panel px-1.5 font-orbe-mono text-[11px] leading-[18px] text-orbe-fg"
              data-testid="probe-label"
              style={{ borderLeftColor: colour }}
            >
              {ref}{" "}
              {offer ? (
                <span className="text-orbe-muted">pick a pin</span>
              ) : (
                <span className={reading !== undefined && value === null ? "text-orbe-warn" : ""}>{reading === undefined ? "…" : value === null ? "missing" : fmt(value.value, value.unit)}</span>
              )}
            </span>
          </div>
        );
      })}
      {hide && !probing ? null : (
        // The play bar, the probe's note and a phone's card stack in one column, so the note
        // never covers a control, and the left rail starts below them.
        <div className="pointer-events-none absolute z-10 flex flex-col gap-2" ref={setTop} style={{ top: gutter, left: gutter, right: phone ? gutter : railWidth + 2 * gutter }}>
          {hide ? null : (
            <PlayBar
              hold={hold}
              nodeRef={(node) => {
                playBar.current = node;
              }}
              onWarning={() => {
                if (desk.cards.warnings === "folded") dispatch({ type: "fold", card: "warnings" });
                else dispatch({ type: "raise", card: "warnings" });
              }}
              project={scene.project}
              send={send}
              source={source}
              waiting={waiting}
            />
          )}
          {probing ? <ProbingNote end={() => setProbing(false)} touch={touch} /> : null}
          {hide || solo === null ? null : (
            <div className="pointer-events-none flex min-h-0 flex-col" ref={one} style={{ maxHeight: Math.round(size.height * PHONE_CARD_SHARE) }}>
              {card(solo, false, "max-h-full")}
            </div>
          )}
        </div>
      )}
      {hide || phone ? null : (
        <>
          <div className="pointer-events-none absolute z-10 flex flex-col justify-end" ref={setLeft} style={{ left: gutter, top: Math.max(64, gutter + topHeight + 8), bottom: 56, width: railWidth }}>
            <div className="flex max-h-full min-h-0 flex-col gap-2 empty:hidden" data-rail="left">
              {railCards(desk, "left").map((id) => card(id, true))}
            </div>
          </div>
          <div className="pointer-events-none absolute z-10 flex flex-col" ref={setRight} style={{ right: gutter, top: gutter, bottom: 56 + (padHeight > 0 ? padHeight + 8 : 0), width: railWidth }}>
            <div className="flex max-h-full min-h-0 flex-col gap-2 empty:hidden" data-rail="right">
              {railCards(desk, "right").map((id) => card(id, true))}
            </div>
          </div>
        </>
      )}
      <div className="pointer-events-none absolute z-20 flex flex-col items-end" ref={setPadBox} style={{ right: gutter, bottom: phone ? 52 : 56 }}>
        {pad}
      </div>
      <div className="@container pointer-events-none absolute z-20 flex items-center gap-2" ref={bottom} style={{ left: gutter, right: gutter, bottom: gutter }}>
        <div className="min-w-0 flex-1">{hide ? null : <ChipRow desk={desk} dispatch={dispatch} folds={phone ? NO_FOLDS : folds} networked={networked} phone={phone} settable={settable} unread={unread} />}</div>
        {bar}
      </div>
    </>
  );
}

export interface ViewerProps {
  readonly source: SessionSource;
  /** Called once the canvas has its renderer, scene and camera. */
  readonly onCreated?: (state: RootState) => void;
  /** Called each time a scene's parts and wires are built. A page that shows a picture until then
   * holds the viewer `inert` under it, which turns its keys off too. */
  readonly onSceneBuilt?: () => void;
  /** A wheel scrolls the page, and zooms only with Ctrl or ⌘. One finger scrolls the page,
   * unless it lands on a dial, a glass or a button. Two fingers orbit and zoom. The site starts
   * with every card closed. The viewer's own page leaves this off. */
  readonly pageScroll?: boolean;
  /** The session's time, in ps, when a control of the page's own last pressed a part while the
   * session was paused, or null. The viewer sees its own presses. */
  readonly pressedAt?: number | null;
}

const HINT_MS = 1600;

const KEYS = new Set(["t", "h", "f", "p", "escape"]);

/** Draws the session's scene and its frames, sends presses, `set`, `play`, `pause` and `get`
 * back, and floats the cards over it. `T` toggles the top view, `H` the scene alone, `F` frames
 * the scene and `P` the probe. */
export function Viewer({ source, onCreated, onSceneBuilt, pageScroll = false, pressedAt = null }: ViewerProps) {
  const surface: Surface = pageScroll ? "site" : "cli";
  const stage = useStageTheme();
  const [box, setBox] = useState<HTMLDivElement | null>(null);
  const size = useSize(box);
  const phone = size.width > 0 && size.width < PHONE_PX;
  const [hint, setHint] = useState<string | null>(null);
  const [scene, setScene] = useState<SceneMessage | null>(null);
  const [live, setLive] = useState(false);
  const [built, setBuilt] = useState<DrawnScene | null>(null);
  const [mode, setMode] = useState<CameraMode>("tilted");
  const [seeThrough, setSeeThrough] = useState(true);
  const frame = useRef<FrameMessage | null>(null);
  const ledPeak = useRef<number[]>([]);
  const screens = useRef<(ScreenImage | undefined)[]>([]);
  const hover = useMemo(createHoverStore, []);
  const [partErrors, setPartErrors] = useState<readonly string[]>([]);
  const [sendErrors, setSendErrors] = useState<readonly string[]>([]);
  const [closed, setClosed] = useState<string | null>(null);
  const framing = useMemo(createFramingStore, []);
  const pad = useMemo(createCameraPad, []);
  const claim = useMemo(() => ({ current: false }), []);
  const marks = useMemo(() => new Map<Ref, HTMLElement>(), []);
  const [free, setFree] = useState<Rect[] | null>(null);

  const deskKey = `orbe-viewer-desk-${surface}`;
  const [kept, dispatch] = useReducer(deskReducer, surface, (from: Surface) => readDesk(stored.get(`orbe-viewer-desk-${from}`), from));
  useEffect(() => stored.set(deskKey, JSON.stringify(kept)), [kept, deskKey]);
  const settable = (scene?.world?.length ?? 0) + (scene?.params?.length ?? 0) > 0;
  const desk = useMemo(() => (settable ? kept : withoutInputs(kept)), [kept, settable]);
  const deskNow = useRef(desk);
  deskNow.current = desk;
  const probesKey = `orbe-viewer-probes-${surface}`;
  const [probes, setProbeList] = useState<readonly Probe[]>(() => readProbes(stored.get(probesKey)));
  const setProbes = useCallback(
    (next: (list: readonly Probe[]) => readonly Probe[]) =>
      setProbeList((list) => {
        const after = next(list);
        stored.set(probesKey, JSON.stringify(after));
        return after;
      }),
    [probesKey],
  );
  const [probing, setProbing] = useState(false);
  const [touch, setTouch] = useState(() => typeof window.matchMedia === "function" && window.matchMedia("(pointer: coarse)").matches);
  const [preview, setPreview] = useState<Pick | null>(null);
  const [unread, setUnread] = useState<Partial<Record<CardId, number>>>({});
  const [networked, setNetworked] = useState(false);
  const [warned, setWarned] = useState<Ref | null>(null);
  const warnedMark = useRef<HTMLDivElement>(null);
  const [waiting, setWaiting] = useState<number | null>(null);
  useEffect(() => {
    if (pressedAt !== null) setWaiting(pressedAt);
  }, [pressedAt]);

  const sceneBuilt = useRef(onSceneBuilt);
  sceneBuilt.current = onSceneBuilt;
  const onBuilt = useCallback(
    (next: DrawnScene) => {
      setPartErrors(next.errors);
      setBuilt(next);
      framing.set(drawnBoxes(next));
      sceneBuilt.current?.();
    },
    [framing],
  );
  const send = useCallback(
    (command: Command, reportRefusal = true): Promise<Reply | null> => {
      const fail = (why: string) => {
        const line = `${commandLine(command)}: ${why}`;
        console.error(line);
        setSendErrors((errors) => [...errors, line]);
      };
      // The press lands, and nothing moves until time runs.
      if (command.cmd === "press" && frame.current?.state === "paused") setWaiting(frame.current.t_ps);
      return source.send(command).then(
        (reply) => {
          if (!reply.ok && reportRefusal) fail(errorText(reply.error));
          return reply;
        },
        (error: unknown) => {
          fail(error instanceof Error ? error.message : String(error));
          return null;
        },
      );
    },
    [source],
  );

  useEffect(
    () =>
      source.subscribe((message) => {
        if (message.type === "scene") {
          frame.current = null;
          ledPeak.current = [];
          screens.current = [];
          setSendErrors([]);
          setUnread({});
          setNetworked(false);
          setWarned(null);
          setWaiting(null);
          setScene(message);
        } else if (message.type === "frame") {
          const peaks = ledPeak.current;
          for (let channel = 0; channel < message.led_a.length; channel += 1) {
            peaks[channel] = Math.max(peaks[channel] ?? 0, message.led_a[channel] ?? 0);
          }
          for (const [channel, image] of (message.screens ?? []).entries()) {
            if (image !== null) screens.current[channel] = image;
          }
          const before = frame.current;
          frame.current = message;
          setLive(true);
          setWarned(message.warning?.ref ?? null);
          const printed = (message.serial ?? []).filter((port) => port.text !== "");
          if (printed.length > 0) dispatch({ type: "printed" });
          // What arrived while its card was out of sight.
          const wide = (box?.offsetWidth ?? PHONE_PX) >= PHONE_PX;
          const lines = printed.reduce((sum, port) => sum + (port.replace === true ? 0 : Math.max(1, port.text.split("\n").length - 1)), 0);
          const sent = message.network !== undefined && message.network.replace !== true ? message.network.lines.length : 0;
          if (message.network !== undefined && message.network.lines.length > 0) setNetworked(true);
          // The first frame counts every warning from before the page opened.
          const fresh = Math.max(0, openWarnings(message) - openWarnings(before));
          const missed: Partial<Record<CardId, number>> = {};
          if (lines > 0 && !shows(deskNow.current, "serial", !wide)) missed.serial = lines;
          if (fresh > 0 && !shows(deskNow.current, "warnings", !wide)) missed.warnings = fresh;
          if (sent > 0 && !shows(deskNow.current, "network", !wide)) missed.network = sent;
          if (Object.keys(missed).length > 0) {
            setUnread((now) => {
              const next = { ...now };
              for (const [card, count] of Object.entries(missed) as [CardId, number][]) next[card] = (next[card] ?? 0) + count;
              return next;
            });
          }
        } else {
          setClosed(message.reason);
        }
      }),
    [source, box],
  );
  // A card that shows has nothing unread.
  useEffect(() => {
    setUnread((now) => {
      const seen = (Object.keys(now) as CardId[]).filter((card) => (now[card] ?? 0) > 0 && shows(desk, card, phone));
      if (seen.length === 0) return now;
      const next = { ...now };
      for (const card of seen) next[card] = 0;
      return next;
    });
  }, [desk, phone]);
  // A part or probe the new scene does not have is dropped.
  useEffect(() => {
    if (scene === null) return;
    // A probe reads a part, or a pin or hole of one: the part must still be there.
    const has = (ref: Ref) => {
      const path = ref.slice(1).split(".");
      return instanceAt(scene, path) !== undefined || (path.length > 1 && instanceAt(scene, path.slice(0, -1)) !== undefined);
    };
    if (desk.selected !== null && instanceAt(scene, desk.selected.slice(1).split(".")) === undefined) dispatch({ type: "select", part: null });
    // Kept, so a later scene that happens to reuse the name does not bring the probe back.
    setProbes((list) => keepProbes(list, has));
    // Only a new scene drops them.
  }, [scene]);

  const onPick = useCallback(
    (pick: Pick) => {
      if (!probing) {
        dispatch({ type: "select", part: pick.part });
        return;
      }
      if (pick.touch) {
        setPreview(pick);
        return;
      }
      setProbes((list) => pinProbe(list, { ref: pick.ref, at: pick.at }));
      dispatch({ type: "raise", card: "probes" });
    },
    [probing, setProbes],
  );
  const pinPreview = () => {
    if (preview === null) return;
    setProbes((list) => pinProbe(list, { ref: preview.ref, at: preview.at }));
    dispatch({ type: "raise", card: "probes" });
    setPreview(null);
  };
  useEffect(() => {
    if (!probing) setPreview(null);
  }, [probing]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      // A page that covers the view while it loads holds it inert, and its keys with it.
      if (box?.closest("[inert]") != null) return;
      const target = event.target as HTMLElement | null;
      if (target?.closest("input, textarea, select, [contenteditable=true]") != null || event.ctrlKey || event.metaKey || event.altKey) return;
      const key = event.key.toLowerCase();
      if (!KEYS.has(key)) return;
      if (key === "t") setMode((current) => (current === "top" ? "tilted" : "top"));
      else if (key === "h") dispatch({ type: "sceneOnly", on: !deskNow.current.sceneOnly });
      else if (key === "f") pad.reframe();
      else if (key === "p") setProbing((on) => !on);
      else if (key === "escape") {
        if (preview !== null) setPreview(null);
        else if (probing) setProbing(false);
        else if (deskNow.current.selected !== null) dispatch({ type: "select", part: null });
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [box, pad, preview, probing]);

  // The pointer last used, so the page says tap or click.
  useEffect(() => {
    if (box === null) return;
    const onDown = (event: PointerEvent) => setTouch(event.pointerType !== "mouse");
    box.addEventListener("pointerdown", onDown, { capture: true });
    return () => box.removeEventListener("pointerdown", onDown, { capture: true });
  }, [box]);

  useEffect(() => {
    if (!pageScroll || box === null) return;
    let timer = 0;
    const show = (text: string) => {
      setHint(text);
      window.clearTimeout(timer);
      timer = window.setTimeout(() => setHint(null), HINT_MS);
    };
    const canvas = () => box.querySelector("canvas");
    // Capture runs before OrbitControls' listener on the canvas, which would cancel the scroll.
    const onWheel = (event: WheelEvent) => {
      if (event.ctrlKey || event.metaKey || event.target !== canvas()) return;
      event.stopPropagation();
      show("Ctrl + scroll to zoom");
    };
    let finger: { id: number; x: number; y: number } | null = null;
    const onPointerDown = (event: PointerEvent) => {
      if (event.pointerType !== "touch" || event.target !== canvas()) return;
      finger = event.isPrimary ? { id: event.pointerId, x: event.clientX, y: event.clientY } : null;
    };
    const onPointerMove = (event: PointerEvent) => {
      if (finger === null || event.pointerId !== finger.id) return;
      if (claim.current) {
        finger = null;
        return;
      }
      const dx = event.clientX - finger.x;
      const dy = event.clientY - finger.y;
      if (dx * dx + dy * dy < 64) return;
      finger = null;
      show("Use two fingers to move the view");
    };
    const onPointerEnd = (event: PointerEvent) => {
      if (finger?.id === event.pointerId) finger = null;
    };
    box.addEventListener("wheel", onWheel, { capture: true });
    box.addEventListener("pointerdown", onPointerDown, { capture: true });
    box.addEventListener("pointermove", onPointerMove, { capture: true });
    box.addEventListener("pointerup", onPointerEnd, { capture: true });
    box.addEventListener("pointercancel", onPointerEnd, { capture: true });
    return () => {
      window.clearTimeout(timer);
      box.removeEventListener("wheel", onWheel, { capture: true });
      box.removeEventListener("pointerdown", onPointerDown, { capture: true });
      box.removeEventListener("pointermove", onPointerMove, { capture: true });
      box.removeEventListener("pointerup", onPointerEnd, { capture: true });
      box.removeEventListener("pointercancel", onPointerEnd, { capture: true });
    };
  }, [box, claim, pageScroll]);

  const created = useCallback(
    (state: RootState) => {
      // The first frame is the stage's colour, never the renderer's black.
      state.gl.setClearColor(new Color(stage.background));
      onCreated?.(state);
    },
    // The backdrop keeps the colour after this.
    [onCreated],
  );

  const bar = (
    <ViewBar
      desk={desk}
      dispatch={dispatch}
      mode={mode}
      pad={pad}
      printed={(built?.printed.length ?? 0) > 0}
      sceneOnlyOnly={!live}
      seeThrough={seeThrough}
      setMode={setMode}
      setSeeThrough={setSeeThrough}
    />
  );
  // The site's page has a Hold to press of its own under the stage.
  const hold = useMemo(() => (scene === null || pageScroll ? null : holdOf(scene)), [scene, pageScroll]);
  const padView = desk.pad ? <CameraPadView pad={pad} top={mode === "top"} /> : null;
  return (
    <div
      className="relative h-full w-full overflow-hidden"
      data-testid="viewer"
      data-surface={surface}
      ref={setBox}
      style={{ touchAction: pageScroll ? "pan-y" : "none", background: stage.background }}
    >
      <ShowError>
        {/* The effect composer forces tone mapping off. Bloom reads only the LED glow meshes. */}
        <Canvas dpr={[1, 1.75]} flat gl={{ antialias: false, alpha: false }} onCreated={created}>
          <StageBackdrop color={stage.background} />
          <CameraRig framing={framing} free={free} mode={mode} pad={pad} pageScroll={pageScroll} />
          <ProbeMarks built={built} marks={marks} probes={probes} />
          <WarnedMark built={built} mark={warnedMark} warned={warned} />
          {scene === null ? null : (
            <Suspense fallback={null}>
              <SceneView
                claim={claim}
                colours={stage}
                frame={frame}
                hover={hover}
                ledPeak={ledPeak}
                onBuilt={onBuilt}
                onPick={onPick}
                outlines={!desk.sceneOnly}
                probing={probing}
                scene={scene}
                screens={screens}
                seeThrough={seeThrough}
                selected={desk.selected}
                send={send}
              />
            </Suspense>
          )}
        </Canvas>
      </ShowError>
      {built === null && closed === null ? (
        <div className="pointer-events-none absolute inset-0 grid place-items-center font-orbe-mono text-[12px] text-orbe-muted" data-testid="loading">
          {scene === null ? "Waiting for the session…" : "Loading the scene…"}
        </div>
      ) : null}
      {warned === null || desk.sceneOnly ? null : (
        <div className="pointer-events-none absolute left-0 top-0 z-[4] rounded-lg border-2 border-orbe-warn" data-ref={warned} data-testid="warned-part" ref={warnedMark} style={{ visibility: "hidden" }}>
          <span className="absolute -right-2 -top-2 grid h-5 w-5 place-items-center rounded-full bg-orbe-warn text-[13px] font-bold leading-none text-black">!</span>
        </div>
      )}
      <Errors errors={[...partErrors, ...sendErrors]} />
      {closed === null && scene !== null && live ? (
        <DeskLayer
          bar={bar}
          desk={desk}
          dispatch={dispatch}
          marks={marks}
          onFree={setFree}
          pad={padView}
          phone={phone}
          probes={probes}
          probing={probing}
          scene={scene}
          send={send}
          setProbes={setProbes}
          setProbing={setProbing}
          size={size}
          hold={hold}
          networked={networked}
          settable={settable}
          touch={touch}
          source={source}
          waiting={waiting}
          unread={unread}
        />
      ) : closed === null ? (
        <>
          <div className="pointer-events-none absolute z-20 flex flex-col items-end" style={{ right: 12, bottom: 56 }}>
            {padView}
          </div>
          <div className="pointer-events-none absolute bottom-3 right-3 z-20">{bar}</div>
        </>
      ) : null}
      {closed === null ? null : (
        <div className="absolute inset-0 z-40 grid place-items-center bg-[rgba(16,17,20,0.8)] p-4 font-orbe-mono text-[13px] text-[#e6ebf2]" data-testid="closed">
          {`the session ended: ${closed}`}
        </div>
      )}
      {preview === null ? null : (
        <Tip box={box} interactive testid="probe-tip" x={preview.x} y={preview.y}>
          <div className="flex items-center gap-2">
            <span>{preview.ref}</span>
            <button aria-label="Cancel" className="ml-auto grid h-6 w-6 place-items-center rounded text-orbe-muted hover:text-orbe-fg" onClick={() => setPreview(null)} type="button">
              ×
            </button>
          </div>
          <ReadLine refName={preview.ref} scene={scene} source={source} />
          <button className="mt-1 h-8 w-full rounded border border-orbe-probe/60 bg-orbe-probe/15 text-orbe-probe" data-testid="probe-pin" onClick={pinPreview} type="button">
            ⌖ Pin this probe
          </button>
        </Tip>
      )}
      <HoverLabel box={box} hover={hover} probes={probes} probing={probing} scene={scene} source={source} />
      {hint === null ? null : (
        <div
          className="pointer-events-none absolute bottom-16 left-1/2 z-30 max-w-[calc(100%-24px)] -translate-x-1/2 whitespace-nowrap rounded-md border border-orbe-line bg-orbe-panel px-2.5 py-1.5 font-orbe-mono text-[12px] text-orbe-fg"
          data-testid="gesture-hint"
        >
          {hint}
        </div>
      )}
    </div>
  );
}
