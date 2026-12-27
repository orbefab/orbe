// Adapted from maker-sandbox (MIT, Copyright 2026 Alwurts).
// The viewer: the scene on the whole canvas, and one bar and the cards over it, which overlay.tsx
// places. The scene moves into the room they leave through the camera's view offset, so a click
// still lands on what it shows.

import { type Box as Boxed, lens, union } from "./camera-frame";
import { useBackground } from "./backgrounds";
import { DRAWN, useLook } from "./look";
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
import { Maximize2, X } from "lucide-react";
import { ClosedCard } from "./closed";
import { Box3, Color, Mesh, type Object3D, Vector3 } from "three";
import { type DrawnScene, drawnBoxes, tagOf } from "./draw";
import type { CameraMode } from "./camera-frame";
import { CameraRig, createCameraPad, createFramingStore } from "./camera-rig";
import { Card, NetworkBody, PartBody, ProbesBody, SerialBody, useProbeRead, WarningsBody } from "./cards";
import {
  type CardId,
  CARDS,
  chips,
  crowded,
  type Desk,
  type DeskAction,
  deskReducer,
  phoneCard,
  pressed,
  type Rail,
  railCards,
  readDesk,
  type Seen,
  shows,
  squeezed,
  type Surface,
  titleAction,
  without,
} from "./desk";
import { Bar, ChipRow, MoreMenu, Rule, type ViewProps, ViewTools } from "./desk-view";
import { Figures } from "./figures";
import { GrabHints, HintPlaces, hintsOf } from "./grab-hint";
import { FoldGrips, type Grip, GripPill, gripsOf, TryTray } from "./grips";
import { type Aim, builtBefore, goOnAt, type Guide, guideFits, keptStep, leftOver } from "./guide/guide";
import { GuideStage } from "./guide/stage";
import { useGuide } from "./guide/use-guide";
import { BuildWaits, GuideWhere, GuideWhole, Held } from "./guide/view";
import { useSize, useTraced } from "./hooks";
import { createHoverStore, type HoverStore } from "./hover";
import { gutter, Overlay, PHONE_PX, railWidth, ROOMY_PX, ROW_PX, type Size } from "./overlay";
import { Clock, type Hold, holdsOf, Notices, openWarnings, PANEL, PlayControls, Project } from "./play-bar";
import type { Command, FrameMessage, Ref, Reply, SceneMessage, ScreenImage, TestedMessage } from "./protocol";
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
import { drawnAt, LIGHT, Room, type Story, sunAt } from "./room";
import { SPAN } from "./props";
import { type Pick, SceneView, type Takes } from "./scene-view";
import { commandLine, errorText, type SessionSource } from "./session";
import { useStageTheme } from "./stage-theme";
import { TestBody, TestedStatus, TestedWord } from "./tested";
import type { Rect } from "./view-fit";
import { buildTab, type Steps, type Tab, type View, ViewTabs } from "./views";
import { useWays } from "./way";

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
      <pre className="absolute inset-0 m-0 whitespace-pre-wrap p-4 font-orbe-mono text-sm text-orbe-bad">{error.message}</pre>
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

/** How often the cards read `get` while the session plays, in ms of wall time. */
const READ_MS = 100;
/** A phone shows one card, which its title folds, so the stage folds none. */
const NO_FOLDS: ReadonlySet<CardId> = new Set();

/** What of {@link Seen} comes from frames. Once true it stays true until a new scene, so a chip
 * never goes from under the pointer. */
type Gave = Omit<Seen, "settable" | "probes">;
const NOTHING: Gave = { printed: false, warned: false, diagnosed: false, networked: false };

/** Clamps a box `width` by `height` placed at `x`, `y` inside `bounds` wide and tall. */
const inside = (x: number, y: number, width: number, height: number, bounds: { width: number; height: number }) => ({
  x: Math.max(4, Math.min(x, bounds.width - width - 4)),
  y: Math.max(4, Math.min(y, bounds.height - height - 4)),
});

/** How far above a finger its tip stands, in CSS px. */
const FINGER_PX = 44;

/** A tip near the pointer, or `over` a finger, that never leaves the viewer's box. */
function Tip({ x, y, box, children, testid, interactive = false, over = false }: { x: number; y: number; box: HTMLElement | null; children: ReactNode; testid: string; interactive?: boolean; over?: boolean }) {
  const node = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const tip = node.current;
    if (tip === null || box === null) return;
    const bounds = box.getBoundingClientRect();
    const [left, top] = over ? [-tip.offsetWidth / 2, -tip.offsetHeight - FINGER_PX] : [14, 14];
    const at = inside(x - bounds.left + left, y - bounds.top + top, tip.offsetWidth, tip.offsetHeight, bounds);
    tip.style.transform = `translate(${at.x}px, ${at.y}px)`;
    tip.style.visibility = "visible";
  });
  return (
    <div
      className={`absolute left-0 top-0 z-30 max-w-[min(22.5rem,calc(100%-8px))] rounded-orbe bg-orbe-panel px-2.5 py-1.5 font-orbe text-sm text-orbe-fg shadow-orbe ${interactive ? "pointer-events-auto" : "pointer-events-none"}`}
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
  if (pinned && hovered.strip === undefined && hovered.does === undefined && hovered.value === undefined && hovered.why === undefined && hovered.error === undefined) return null;
  return (
    <Tip box={box} over={hovered.finger} testid="hover-label" x={hovered.x} y={hovered.y}>
      {hovered.does === undefined ? null : <div>{hovered.does}</div>}
      {hovered.value === undefined ? (
        pinned ? null : <div className={hovered.does === undefined ? "" : "text-orbe-muted"}>{hovered.ref}</div>
      ) : (
        <div className="flex items-baseline gap-2" data-testid="drag-value">
          <span className="text-orbe-muted">{hovered.name ?? hovered.ref.slice(1)}</span>
          <span className="whitespace-pre font-semibold">
            <Figures>{hovered.value}</Figures>
          </span>
        </div>
      )}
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
    <pre className={`${PANEL} pointer-events-none m-0 max-h-40 max-w-full overflow-hidden whitespace-pre-wrap break-words rounded-orbe-bar px-3 py-2 font-orbe-mono text-xs text-orbe-bad`} data-testid="errors">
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
function ProbeMarks({ probes, built, marks, room }: { probes: readonly Probe[]; built: DrawnScene | null; marks: Map<Ref, HTMLElement>; room: Room }) {
  const places = useMemo(
    () =>
      probes.map((probe) => {
        if (probe.at !== undefined) return new Vector3(...probe.at);
        const part = built === null ? null : partObject(built, probe.ref);
        return part === null ? null : room.build.worldToLocal(new Box3().setFromObject(part).getCenter(new Vector3()));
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
      point.copy(place).applyMatrix4(room.build.matrixWorld).project(camera);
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

/** The room a part's mark leaves around it, and the least it measures, in CSS px. */
const MARK_PAD = 6;
const MARK_MIN = 30;

/** Moves `mark` around the part `of` belongs to, as the camera draws its box, each frame. A
 * part out of the picture has its mark on the edge it left by. */
function PartMark({ of, built, mark, room }: { of: Ref | null; built: DrawnScene | null; mark: { readonly current: HTMLElement | null }; room: Room }) {
  const corners = useMemo(() => {
    const part = built === null || of === null ? null : partObject(built, of);
    if (part === null) return null;
    // The part's box as the build lies flat, which then goes with the build.
    const box = new Box3();
    const back = room.build.matrixWorld.clone().invert();
    part.updateWorldMatrix(true, true);
    part.traverse((each) => {
      if (!(each instanceof Mesh) || !each.visible) return;
      each.geometry.boundingBox ?? each.geometry.computeBoundingBox();
      box.union(new Box3().copy(each.geometry.boundingBox).applyMatrix4(each.matrixWorld.clone().premultiply(back)));
    });
    const { min, max } = box;
    return [0, 1, 2, 3, 4, 5, 6, 7].map((k) => new Vector3(k & 1 ? max.x : min.x, k & 2 ? max.y : min.y, k & 4 ? max.z : min.z));
  }, [built, of]);
  useFrame(({ camera, size }) => {
    const node = mark.current;
    if (node === null) return;
    const seen = corners?.map((corner) => point.copy(corner).applyMatrix4(room.build.matrixWorld).project(camera).toArray()) ?? [];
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

/** What the probe tool does, said for the pointer in use, and a button that ends it. */
function ProbingNote({ touch, end }: { touch: boolean; end: () => void }) {
  return (
    <div
      className={`${PANEL} flex w-fit max-w-full items-center gap-3 rounded-orbe-bar py-1.5 pl-3.5 pr-1.5 text-sm`}
      data-testid="probing"
    >
      <span className="min-w-0">{touch ? "Tap a pin, a hole or a part to probe it" : "Click a pin, a hole or a part to probe it"}</span>
      <button
        className="min-h-8 shrink-0 rounded-full bg-orbe-probe/15 px-3 font-semibold text-orbe-probe hover:bg-orbe-probe/25"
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
  /** The view's own box. */
  stage: HTMLElement;
  scene: SceneMessage;
  source: SessionSource;
  send: (command: Command, reportRefusal?: boolean) => Promise<Reply | null>;
  desk: Desk;
  dispatch: (action: DeskAction) => void;
  phone: boolean;
  size: Size;
  surface: Surface;
  probes: readonly Probe[];
  setProbes: (next: (list: readonly Probe[]) => readonly Probe[]) => void;
  probing: boolean;
  setProbing: (on: boolean) => void;
  /** The last pointer was a finger or a pen, so the page says tap rather than click. */
  touch: boolean;
  marks: Map<Ref, HTMLElement>;
  unread: Readonly<Partial<Record<CardId, number>>>;
  /** What the circuit has given the cards so far. */
  seen: Seen;
  /** What the last test run says, or null when nothing does. */
  tested: TestedMessage | null;
  /** The part the Last test card points at. */
  pointed: Ref | null;
  setPointed: (ref: Ref | null) => void;
  /** The session's time, in ps, when a part was last pressed while paused, or null. */
  waiting: number | null;
  /** The part Hold to press drives, or null for no such button. */
  hold: Hold | null;
  view: ViewProps;
  toast: ReactNode;
  onFree: (free: readonly Rect[] | null) => void;
  room: Room;
  drawn: DrawnScene | null;
  trying: boolean;
  grips: readonly Grip[];
  /** The controls are folded into one button. */
  folded: boolean;
  fold: (folded: boolean) => void;
  /** Goes to the circuit, where a warning is read. */
  look: () => void;
  /** The control touched last. */
  touched: Ref | null;
  choose: (ref: Ref) => void;
  /** Sends what a control beside the board does, as a hand on the board does. */
  act: (command: Command) => Promise<Reply | null>;
  /** How far the row of views comes down, in CSS px. */
  inset: number;
  /** What just happened to the circuit. */
  said: ReactNode;
}

/** The bar, the cards and the probe markers of a running session. It reads `get` for the Part and
 * Probes cards, so those reads redraw only this layer. */
function DeskLayer({ stage, scene, source, send, desk, dispatch, phone, size, surface, probes, setProbes, probing, setProbing, touch, marks, unread, seen, tested, pointed, setPointed, waiting, hold, view, toast, onFree, drawn, room, trying, grips, folded, fold, look, touched, choose, act, inset, said }: DeskProps) {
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

  const [heights, setHeights] = useState<Readonly<Record<Rail, number>>>({ left: 0, right: 0 });
  const folds = useMemo(() => {
    if (phone) return NO_FOLDS;
    const rail = railWidth(size);
    return new Set([...squeezed(desk, "left", heights.left), ...squeezed(desk, "right", heights.right), ...crowded(desk, size.width - 2 * rail - 3 * gutter(phone), rail)]);
  }, [desk, heights, phone, size]);
  const cardNodes = useRef(new Map<CardId, HTMLElement>());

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
        return null;
      case "serial":
        return <SerialBody source={source} />;
      case "warnings":
        return <WarningsBody source={source} />;
      case "network":
        return <NetworkBody source={source} />;
      case "test":
        return tested === null ? null : <TestBody point={setPointed} pointed={pointed} scene={scene} tested={tested} />;
    }
  };
  const drop = (card: CardId) => (x: number, y: number) => {
    const rail: Rail = x - stage.getBoundingClientRect().left < size.width / 2 ? "left" : "right";
    const before = railCards(desk, rail).find((each) => {
      if (each === card) return false;
      const at = cardNodes.current.get(each)?.getBoundingClientRect();
      return at !== undefined && y < at.top + at.height / 2;
    });
    dispatch({ type: "move", card, rail, before: before ?? null });
  };
  const card = (id: CardId) => {
    const squeezedNow = folds.has(id);
    return (
      <Card
        badge={unread[id] ?? 0}
        className={phone ? "max-h-full" : ""}
        folded={desk.cards[id] === "folded" || squeezedNow}
        id={id}
        key={id}
        nodeRef={(node) => {
          if (node === null) cardNodes.current.delete(id);
          else cardNodes.current.set(id, node);
        }}
        onClose={() => dispatch({ type: "close", card: id })}
        onDrop={drop(id)}
        onFold={() => dispatch({ type: titleAction(squeezedNow), card: id })}
        onSwap={() => dispatch({ type: "swap", card: id })}
        title={id === "part" && part !== null ? part : CARDS[id].title}
        wide={!phone}
      >
        {body(id)}
      </Card>
    );
  };
  const solo = phone ? phoneCard(desk) : null;
  const hide = desk.sceneOnly;
  /** A view too low for the tray has one control at a time. */
  const compact = size.height < (phone ? 620 : 520);
  // Trying shows what the build itself shows. Of the cards only Serial is there, for a build that
  // speaks through it, and it opens by itself when the build has no lamp and no screen.
  const [heard, setHeard] = useState<boolean | null>(null);
  const mute = drawn !== null && drawn.screens.length === 0 && drawn.glows.length === 0;
  const hears = trying && seen.printed && (heard ?? (mute || desk.cards.serial === "open"));
  const shown = trying ? { ...desk, cards: { ...desk.cards, serial: hears ? ("open" as const) : ("closed" as const) } } : desk;
  const serial = hears ? (
    <Card badge={0} className={phone ? "max-h-full" : ""} folded={false} id="serial" nodeRef={() => {}} onClose={() => setHeard(false)} onDrop={() => {}} onFold={() => setHeard(false)} onSwap={() => {}} title={CARDS.serial.title} wide={false}>
      {body("serial")}
    </Card>
  ) : null;
  const open = hide ? [] : trying ? (seen.printed ? (["serial"] as const) : []) : chips(desk, surface, seen);
  const own = surface === "cli";
  const roomy = size.width >= ROOMY_PX;
  const foldGrips = <FoldGrips folded={folded} room={room} set={fold} />;
  // What the rest of the bar leaves, by what each piece measures.
  const wide = open.reduce((sum, card) => sum + 7.6 * CARDS[card].title.length + 27, 0);
  const left = size.width - 2 * gutter(phone) - 12 - 42 - (own ? 104 : 0) - (open.length === 0 ? 0 : wide + (roomy ? 7 : 0)) - (roomy ? 56 + (view.passable ? 66 : 0) : 0) - 42 - 42;
  const works =
    grips.length === 0 ? null : folded ? (
      foldGrips
    ) : phone || compact ? (
      <GripPill at={touched} choose={choose} fold={foldGrips} grips={grips} low={!compact ? null : size.width < 440 ? "narrow" : "wide"} room={room} send={act} source={source} />
    ) : (
      <TryTray at={touched} choose={choose} fold={foldGrips} grips={grips} room={room} send={act} source={source} width={left} />
    );
  return (
    <>
      {probes.map(({ ref }, k) => {
        const reading = reads.got.get(ref);
        const value = probeValue(reading);
        const colour = PROBE_COLOURS[k % PROBE_COLOURS.length];
        const offer = pinsToOffer(scene, ref, reading).length > 0;
        return (
          <div
            className="pointer-events-none absolute left-0 top-0 z-[5] font-orbe"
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
              className="absolute left-3.5 top-[-4px] whitespace-nowrap rounded-full bg-orbe-panel px-2.5 text-xs font-semibold leading-6 text-orbe-fg"
              data-testid="probe-label"
              style={{ boxShadow: `inset 0 0 0 1.5px ${colour}` }}
            >
              {ref}{" "}
              {offer ? (
                <span className="text-orbe-muted">pick a pin</span>
              ) : (
                <span className={reading !== undefined && value === null ? "text-orbe-warn" : ""}>
                  <Figures>{reading === undefined ? "…" : value === null ? "missing" : fmt(value.value, value.unit)}</Figures>
                </span>
              )}
            </span>
          </div>
        );
      })}
      <Overlay
        bar={
          <Bar full={phone && !hide}>
            {hide ? null : (
              <PlayControls
                clock={own && !phone}
                follow={works}
                hold={hold}
                phone={phone}
                send={send}
                source={source}
              />
            )}
            {open.length === 0 ? null : (
              <>
                {roomy ? <Rule /> : null}
                <ChipRow cards={open} desk={shown} dispatch={trying ? () => setHeard(!hears) : dispatch} folds={trying ? NO_FOLDS : folds} phone={phone} unread={unread} />
              </>
            )}
            {roomy ? (
              <>
                {hide ? null : <Rule />}
                <ViewTools {...view} />
              </>
            ) : null}
            <MoreMenu live={!trying} probing={probing} size={size} setProbing={setProbing} tools={!roomy} touch={touch} view={view} />
          </Bar>
        }
        head={
          <>
            {said}
            <Notices
              onlyFault={hide}
              onWarning={() => {
                // What it says is read in the circuit, so trying ends there.
                if (trying) look();
                if (desk.cards.warnings === "folded") dispatch({ type: "fold", card: "warnings" });
                else dispatch({ type: "raise", card: "warnings" });
              }}
              source={source}
              waiting={waiting}
            />
            {probing ? <ProbingNote end={() => setProbing(false)} touch={touch} /> : null}
          </>
        }
        inset={hide ? 0 : inset}
        onFree={onFree}
        onRails={setHeights}
        pad={null}
        phone={phone}
        rails={hide || phone ? null : trying ? { left: null, right: serial } : { left: railCards(desk, "left").map(card), right: railCards(desk, "right").map(card) }}
        size={size}
        solo={hide ? null : trying ? (phone ? serial : null) : solo === null ? null : card(solo)}
        toast={toast}
      />
    </>
  );
}

export interface ViewerProps {
  readonly source: SessionSource;
  /** The building steps of the project or the Block. Build shows them while every part and wire they
   * name is in the scene. */
  readonly guide?: Guide | undefined;
  /** The view that shows, for a page that has the row of views itself, and what a press on one of
   * the viewer's own tabs asks for. Without them the viewer keeps its own. */
  readonly view?: View;
  readonly onView?: (view: View) => void;
  /** Gives the page its row: the viewer then draws none, unless it fills the window. */
  readonly onTabs?: (tabs: readonly Tab<View>[]) => void;
  /** What a page too small for the steps does with Build: a frame on somebody else's page opens this
   * address, and any other fills the window. */
  readonly buildPage?: string;
  /** A circuit the agent made while the person was in the middle of something. It waits until they
   * take it or are done. */
  readonly held?: { readonly guide: Guide | undefined; readonly take: () => void } | null;
  /** Whether the person is in the middle of something: a step, or a hand on the build. */
  readonly onBusy?: (busy: boolean) => void;
  /** Called once the canvas has its renderer, scene and camera. */
  readonly onCreated?: (state: RootState) => void;
  /** Called each time a scene's parts and wires are built. A page that shows a picture until then
   * holds the viewer `inert` under it, which turns its keys off too. */
  readonly onSceneBuilt?: () => void;
  /** A wheel scrolls the page, and zooms only with Ctrl or ⌘. One finger scrolls the page,
   * unless it lands on a dial, a glass or a button. Two fingers orbit and zoom. The site starts
   * with every card closed. The viewer's own page leaves this off. */
  readonly pageScroll?: boolean;
  /** The controls start folded into one button, until this browser says otherwise. */
  readonly folded?: boolean;
  /** What the agent says about trying the project: what comes first, names and ranges. Without it
   * every part stands for itself. */
  readonly story?: Story | undefined;
}

const NO_STORY: Story = {};

const HINT_MS = 1600;

/** What lets go of what `command` pressed or moved, or undefined when it holds nothing. */
function undone(command: Command): Command | undefined {
  if (command.cmd === "press") return { cmd: "release", ref: command.ref };
  if (command.cmd === "set" && "rest" in command && command.rest !== undefined) return { cmd: "set", ref: command.ref, value: command.rest };
  return undefined;
}

/** The least room the steps take in a page, in CSS px. */
const BUILD_PX = { width: 520, height: 400 };
/** How far out on a sensor's line the picture reaches, in mm. */
const HAND_MM = 200;
/** How long the view says that the circuit changed, in ms. */
const SAID_MS = 9000;

const KEYS = new Set(["t", "h", "f", "u", "p", "escape"]);
/** What a person types into, whose letters are its own. A slider takes none. */
const TYPES = "input:not([type=range]), textarea, select, [contenteditable=true]";

/** Draws the session's scene and its frames, sends presses, `set`, `play`, `pause` and `get`
 * back, and floats the cards over it. `T` toggles the top view, `H` the scene alone, `F` frames
 * the scene, `U` looks from below the table and back, and `P` is the probe. */
export function Viewer({ source, onCreated, onSceneBuilt, pageScroll = false, guide, view: given, onView, onTabs, buildPage, held = null, onBusy, folded: startsFolded = false, story = NO_STORY }: ViewerProps) {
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
  const [wantsBelow, setWantsBelow] = useState(() => new URLSearchParams(window.location.search).has("below"));
  const look = useLook();
  const chosenBackground = useBackground();
  const ground = look.id === "drawn" ? DRAWN[look.theme] : chosenBackground;
  Object.assign(lens, look.traits.has("camera") ? { fov: 22, tilt: 47, azimuth: -35 } : { fov: 30, tilt: 40, azimuth: -35 });
  // Only a board has something on its underside: joints, tracks and wires.
  // The trial's `anywhere` offers it for the rest, to see what that shows.
  const anywhere = new URLSearchParams(window.location.search).has("anywhere");
  const passable = look.traits.has("floor") && (anywhere || (scene?.built.instances.some((each) => each.trim !== undefined) ?? false));
  const below = wantsBelow && passable;
  const setBelow = useCallback((on: boolean) => {
    setWantsBelow(on);
    if (on) setMode("tilted");
  }, []);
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
  const [free, setFree] = useState<readonly Rect[] | null>(null);

  const foldKey = `orbe-viewer-controls-${surface}`;
  const [folded, setFolded] = useState(() => {
    const kept = stored.get(foldKey);
    return kept === null ? startsFolded : kept === "folded";
  });
  const fold = useCallback(
    (next: boolean) => {
      setFolded(next);
      stored.set(foldKey, next ? "folded" : "open");
    },
    [foldKey],
  );
  const takes = useRef<Takes | null>(null);
  const deskKey = `orbe-viewer-desk-${surface}`;
  const [kept, dispatch] = useReducer(deskReducer, surface, (from: Surface) => readDesk(stored.get(`orbe-viewer-desk-${from}`), from));
  useEffect(() => stored.set(deskKey, JSON.stringify(kept)), [kept, deskKey]);
  const settable = (scene?.world?.length ?? 0) + (scene?.params?.length ?? 0) > 0;
  const [tested, setTested] = useState<TestedMessage | null>(null);
  const desk = useMemo(() => {
    // Every input is in the bar, once.
    const set = without(kept, "inputs");
    return tested === null ? without(set, "test") : set;
  }, [kept, tested]);
  const ways = useWays();
  const [mine, setMine] = useState<View>(surface === "site" ? ways.opens : "look");
  const asked = given ?? mine;
  const pick = useCallback(
    (next: View) => {
      setMine(next);
      onView?.(next);
    },
    [onView],
  );
  const fits = useMemo(() => (guide !== undefined && scene !== null && guideFits(scene, guide) ? guide : undefined), [guide, scene]);
  const [filled, setFilled] = useState(false);
  // How large the view is in its page, which stays as it was while it fills the window.
  const inPage = useRef(size);
  if (!filled) inPage.current = size;
  const small = pageScroll && inPage.current.width > 0 && (inPage.current.width < BUILD_PX.width || inPage.current.height < BUILD_PX.height);
  /** The page's own row shows, and not the viewer's. */
  const rowed = onTabs !== undefined && !filled;
  const [fresh, setFresh] = useState(false);
  const steps: Steps = guide === undefined ? "none" : fits === undefined ? "old" : fresh ? "new" : "ready";
  // A Block's page and an embed are finished work, so they have Build only with steps to show.
  const builds = scene !== null && (fits !== undefined || (surface === "cli" && (guide !== undefined || ways.empty === "say")));
  const together = ways.views === "together";
  const works = scene !== null && (settable || holdsOf(scene).length > 0);
  const tries = works && !together;
  const away = small && buildPage !== undefined;
  const view: View = (asked === "build" && builds && !(away && !filled)) || (asked === "try" && tries) ? asked : "look";
  /** What a hand has worked, which needs no hint any more. */
  const [worked, setWorked] = useState<ReadonlySet<Grip["kind"]>>(new Set());
  const work = useCallback((kind: Grip["kind"]) => setWorked((was) => (was.has(kind) ? was : new Set(was).add(kind))), []);
  /** Past the last step the circuit runs, and says what a hand can do with it. */
  const finish = () => {
    setWorked(new Set());
    setTouched(null);
    runs.current = true;
    pick(tries ? "try" : "look");
  };
  const scrolls = pageScroll && !filled;
  const guiding = useGuide({ guide: fits, open: view === "build", box, scrolls, reframe: pad.reframe, finish });
  /** The steps show, so the circuit has no power and the parts are the guide's to move. */
  const building = guiding !== null && view === "build";
  const [aim, setAim] = useState<Aim | null>(null);
  const [guideRoom, setGuideRoom] = useState<readonly Rect[] | null>(null);
  /** The circuit runs whenever it has power. While the steps show it stands still, and goes on where
   * it was after. */
  const runs = useRef(false);
  const rests = useRef(building);
  rests.current = building;
  const calm = typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  const names = useRef<SVGSVGElement>(null);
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
  const [gave, setGave] = useState<Gave>(NOTHING);
  const [warned, setWarned] = useState<Ref | null>(null);
  const warnedMark = useRef<HTMLDivElement>(null);
  const [pointed, setPointed] = useState<Ref | null>(null);
  const pointedMark = useRef<HTMLDivElement>(null);
  /** A person has pressed or moved something on the board or in the bar. It and the button below
   * outlast a new scene, so an agent that changes the circuit leaves both as they are. */
  const [used, setUsed] = useState(false);
  /** The button Hold to press holds, once a press or a step chose one. */
  const [chosen, setChosen] = useState<Ref | null>(null);
  const [waiting, setWaiting] = useState<number | null>(null);
  const room = useMemo(() => new Room(), []);
  const trying = view === "try";
  /** The control a hand touched last, on the board or in the bar. */
  const [touched, setTouched] = useState<Ref | null>(null);
  /** The scene that {@link built} draws. */
  const [drawnOf, setDrawnOf] = useState<SceneMessage | null>(null);
  const [changed, setChanged] = useState(0);
  useEffect(() => {
    let last = room.get();
    return room.subscribe(() => {
      const { inHand, held, kept, far, light, weather } = room.get();
      // A value typed in the bar has been worked too, and is in the bar already.
      if (kept && !last.kept) work("lean");
      if (held !== null && far !== last.far) work(room.reach(held as Ref)?.senses === "motion" ? "motion" : "reach");
      if (held !== null && weather !== last.weather) work("air");
      if (held === LIGHT && light !== last.light) work("light");
      last = room.get();
      if (inHand && room.tilts !== null) {
        setTouched(room.tilts);
        work("lean");
      } else if (held !== null) setTouched(held);
    });
  }, [room, work]);

  const sceneBuilt = useRef(onSceneBuilt);
  sceneBuilt.current = onSceneBuilt;
  /** Frames the build, and the bench a hand uses around it once a person tries it. */
  const flat = useRef<{ of: DrawnScene; boxes: readonly Boxed[] } | null>(null);
  const frameBuild = useRef((_: DrawnScene) => {});
  frameBuild.current = (next) => {
    // Measured once, flat on the bench: a hand may have the build by now.
    if (flat.current?.of !== next) flat.current = { of: next, boxes: drawnBoxes(next) };
    const boxes: Boxed[] = [...flat.current.boxes];
    const point = ({ x, y, z }: Vector3, [wide, tall, deep = wide]: readonly number[]): Boxed => ({ min: [x - (wide as number), y, z - (deep as number)], max: [x + (wide as number), y + (tall as number), z + (deep as number)] });
    // Where a hand mostly has the thing in front of a sensor, and where it waits beside.
    for (const { senses, from, along, rest, end, hold } of room.reaches) {
      const [half, deep] = SPAN[hold];
      boxes.push(point(from.clone().addScaledVector(along, senses === "motion" ? end : Math.min(end, drawnAt(HAND_MM))), [half, 8]), point(rest, [half, 14, deep]));
    }
    const { arc, station } = room;
    if (station !== null) boxes.push(point(station.object.position, station.size));
    if (arc !== null) for (const share of [0, 0.5, 0.75, 1]) boxes.push(point(sunAt(arc, share), [6, 8]));
    // One place for every view, so going from one to the next moves nothing.
    framing.set(boxes, "look");
  };
  const onBuilt = useCallback(
    (next: DrawnScene) => {
      setPartErrors(next.errors);
      setBuilt(next);
      setDrawnOf(running.current);
      frameBuild.current(next);
      sceneBuilt.current?.();
    },
    [],
  );
  /** The scene the session runs, from the moment its message comes, before the page draws it. */
  const running = useRef<SceneMessage | null>(null);
  /** Sends a command for `scene`, and nothing once a new scene has come: that follows an `open`,
   * which restarts the session with nothing held. */
  const send = useCallback(
    (command: Command, reportRefusal = true): Promise<Reply | null> => {
      if (scene !== running.current) return Promise.resolve(null);
      const fail = (why: string) => {
        const line = `${commandLine(command)}: ${why}`;
        console.error(line);
        setSendErrors((errors) => [...errors, line]);
      };
      // The press lands, and nothing moves until time runs.
      if (command.cmd === "press" && frame.current?.state === "paused") setWaiting(frame.current.t_ps);
      if (command.cmd === "press") {
        setUsed(true);
        // A touch on a glass presses no button.
        if (!("x" in command)) {
          setChosen(command.ref);
          setTouched(command.ref);
          work("button");
        }
      }
      return source.send(command).then(
        (reply) => {
          if (scene !== running.current) {
            // It ran after the `open`, on a scene where no hand holds anything.
            const undo = reply.ok ? undone(command) : undefined;
            if (undo !== undefined) source.send(undo).catch(() => {});
            return reply;
          }
          if (!reply.ok && reportRefusal) fail(errorText(reply.error));
          return reply;
        },
        (error: unknown) => {
          // The circuit it was for is gone.
          if (scene !== running.current) return null;
          fail(error instanceof Error ? error.message : String(error));
          return null;
        },
      );
    },
    [scene, source, work],
  );

  /** Sends what a hand does on the board. */
  const act = useCallback(
    (command: Command) => {
      if (command.cmd === "set" && scene === running.current) {
        room.note(command);
        setUsed(true);
        const ref = "ref" in command ? command.ref : null;
        if (ref?.endsWith(".position") === true) {
          setTouched(ref.slice(0, -".position".length) as Ref);
          work("knob");
        }
        if (frame.current?.state === "paused") setWaiting(frame.current.t_ps);
      }
      return send(command);
    },
    [room, scene, send, work],
  );

  useEffect(
    () =>
      source.subscribe((message) => {
        if (message.type === "scene") {
          // A changed circuit runs if the one before did. It comes in where the person is.
          if (running.current !== null && running.current !== message) {
            if (surface === "cli") setChanged((n) => n + 1);
            if (runs.current && !rests.current) void source.send({ cmd: "play" }).catch(() => {});
          }
          running.current = message;
          frame.current = null;
          ledPeak.current = [];
          screens.current = [];
          setSendErrors([]);
          setUnread({});
          setGave(NOTHING);
          setWarned(null);
          setPointed(null);
          // The next one follows, unless the session sends none, as a Block's does.
          setTested(null);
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
          if (!rests.current) runs.current = message.state === "playing";
          else if (message.state === "playing" && before?.state !== "playing") {
            runs.current = true;
            void source.send({ cmd: "pause" }).catch(() => {});
          }
          setWarned(message.warning?.ref ?? null);
          const printed = (message.serial ?? []).filter((port) => port.text !== "");
          // A card that opens by itself would slide the board from under the hand that reaches for it.
          if (printed.length > 0 && room.tilts === null && room.reaches.length === 0 && room.arc === null) dispatch({ type: "printed" });
          // What arrived while its card was out of sight.
          const wide = (box?.offsetWidth ?? PHONE_PX) >= PHONE_PX;
          const lines = printed.reduce((sum, port) => sum + (port.replace === true ? 0 : Math.max(1, port.text.split("\n").length - 1)), 0);
          const sent = message.network !== undefined && message.network.replace !== true ? message.network.lines.length : 0;
          setGave((was) => {
            const now: Gave = {
              printed: was.printed || printed.length > 0,
              warned: was.warned || openWarnings(message) > 0,
              diagnosed: was.diagnosed || message.diagnostics > 0,
              networked: was.networked || (message.network?.lines.length ?? 0) > 0,
            };
            return (Object.keys(now) as (keyof Gave)[]).every((each) => now[each] === was[each]) ? was : now;
          });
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
        } else if (message.type === "tested") {
          setTested(message.state === "no_project" ? null : message);
        } else if (message.type === "closed") {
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
  // The mark is the Last test card's, so it goes with the card.
  const testShows = shows(desk, "test", phone) && desk.cards.test === "open";
  useEffect(() => {
    if (!testShows) setPointed(null);
  }, [testShows]);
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
      if (target?.closest(TYPES) != null || event.ctrlKey || event.metaKey || event.altKey) return;
      const key = event.key.toLowerCase();
      if (!KEYS.has(key) || (rests.current && key !== "f" && key !== "escape")) return;
      if (key === "t") {
        setWantsBelow(false);
        setMode((current) => (current === "top" ? "tilted" : "top"));
      }
      else if (key === "h") dispatch({ type: "sceneOnly", on: !deskNow.current.sceneOnly });
      else if (key === "f") pad.reframe();
      else if (key === "u" && passable) setBelow(!below);
      else if (key === "p") setProbing((on) => !on);
      else if (key === "escape") {
        if (preview !== null) setPreview(null);
        else if (probing) setProbing(false);
        else if (deskNow.current.selected !== null && !rests.current) dispatch({ type: "select", part: null });
        else if (filledNow.current) window.history.back();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [below, box, pad, passable, preview, probing, setBelow]);

  // The pointer last used, so the page says tap or click.
  useEffect(() => {
    if (box === null) return;
    const onDown = (event: PointerEvent) => setTouch(event.pointerType !== "mouse");
    box.addEventListener("pointerdown", onDown, { capture: true });
    return () => box.removeEventListener("pointerdown", onDown, { capture: true });
  }, [box]);

  // In a page one finger scrolls, so it takes the build only once the view fills the screen.
  const hintNow = useRef("");
  hintNow.current = room.tilts !== null && (trying || together) && buildPage === undefined ? "Fill the screen to take it in your hand" : "Use two fingers to move the view";
  useEffect(() => {
    if (!scrolls || box === null) return;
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
      show(hintNow.current);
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
  }, [box, claim, scrolls]);

  const created = useCallback(
    (state: RootState) => {
      // The first frame is the stage's colour, never the renderer's black.
      state.gl.setClearColor(new Color(stage.background));
      onCreated?.(state);
    },
    // The backdrop keeps the colour after this.
    [onCreated],
  );

  // Trying starts the time, as a build on a bench runs.
  useEffect(() => {
    if (!trying) return;
    setProbing(false);
    dispatch({ type: "select", part: null });
    runs.current = true;
    if (frame.current?.state === "paused") void source.send({ cmd: "play" }).catch(() => {});
  }, [source, trying]);
  // Building takes the build out of the hand and the power off it, and gives both back after.
  useLayoutEffect(() => {
    if (!building) return;
    room.flat();
    // Only the build is built.
    room.clear(true);
    setMode("tilted");
    setProbing(false);
    setPointed(null);
    if (frame.current?.state === "playing") {
      runs.current = true;
      void source.send({ cmd: "pause" }).catch(() => {});
    }
    return () => {
      room.clear(false);
      if (runs.current) void source.send({ cmd: "play" }).catch(() => {});
    };
  }, [building, room, source]);
  // Steps that come while the page is open are new until the person looks.
  const had = useRef(false);
  useEffect(() => {
    if (fits !== undefined && had.current && view !== "build") setFresh(true);
    if (scene !== null) had.current = true;
    // Only other steps are new.
  }, [fits, scene]);
  useEffect(() => {
    if (view === "build") setFresh(false);
  }, [view]);
  const [said, setSaid] = useState(false);
  useEffect(() => {
    if (changed === 0) return;
    setSaid(true);
    const timer = window.setTimeout(() => setSaid(false), SAID_MS);
    return () => window.clearTimeout(timer);
  }, [changed]);
  // In the middle of something: a step, or a pointer down on the view.
  const busy = useRef(onBusy);
  busy.current = onBusy;
  useEffect(() => {
    if (building) {
      busy.current?.(true);
      return () => busy.current?.(false);
    }
    if (box === null) return;
    const down = () => busy.current?.(true);
    const up = (event: PointerEvent) => {
      if (event.type === "pointercancel" || event.buttons === 0) busy.current?.(false);
    };
    box.addEventListener("pointerdown", down, { capture: true });
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", up);
    return () => {
      box.removeEventListener("pointerdown", down, { capture: true });
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", up);
    };
  }, [box, building]);

  // The window is the view's own: one finger turns it, two move and zoom it, and the phone's Back
  // gives the page back. The circuit goes on, and the canvas stays where it is in the page.
  const filledNow = useRef(filled);
  filledNow.current = filled;
  const fill = useCallback(() => {
    if (filledNow.current) return;
    window.history.pushState({ ...window.history.state, orbeFilled: true }, "");
    setFilled(true);
  }, []);
  const wantsAll = small && buildPage === undefined && view === "build";
  useLayoutEffect(() => {
    if (wantsAll) fill();
  }, [fill, wantsAll]);
  /** Where the person was before Build. */
  const before = useRef<View>("look");
  if (view !== "build") before.current = view;
  const picking = useRef(pick);
  picking.current = pick;
  useLayoutEffect(() => {
    if (!filled || box === null) return;
    box.popover = "manual";
    box.showPopover();
    const back = () => {
      setFilled(false);
      // The page has no room for the steps.
      if (rests.current) picking.current(before.current);
    };
    window.addEventListener("popstate", back);
    return () => {
      window.removeEventListener("popstate", back);
      box.popover = null;
    };
  }, [box, filled]);

  const tabs = useMemo(() => {
    const all: Tab<View>[] = scene === null ? [] : [{ id: "look", label: together ? "Circuit" : "Look" }];
    if (builds) all.push(buildTab({ steps, step: guiding?.kept ?? 0, of: guiding?.guide.steps.length ?? 0, done: guiding?.done ?? false, open: view === "build", ...(away && buildPage !== undefined ? { href: buildPage } : {}) }));
    if (tries) all.push({ id: "try", label: "Try" });
    return all;
  }, [away, buildPage, builds, guiding?.done, guiding?.guide, guiding?.kept, scene, steps, together, tries, view]);
  const tellTabs = useRef(onTabs);
  tellTabs.current = onTabs;
  useEffect(() => {
    if (tabs.length > 0) tellTabs.current?.(tabs);
  }, [tabs]);
  const tools: ViewProps = { pad, desk, dispatch, printed: (built?.printed.length ?? 0) > 0, seeThrough, setSeeThrough, passable, below, setBelow };
  const seen: Seen = { ...gave, settable: false, probes: probes.length };
  const holds = useMemo(() => (scene === null ? [] : holdsOf(scene)), [scene]);
  const known = chosen !== null && holds.includes(chosen);
  const holding = known ? chosen : holds[0];
  const hold = useMemo<Hold | null>(() => (holding === undefined ? null : { ref: holding, all: holds, choose: setChosen }), [holding, holds]);
  // The room knows its sensors once the scene is built, and their names once the agent says them.
  const version = useSyncExternalStore(room.subscribe, () => room.version);
  const grips = useMemo(() => (scene === null || built === null || drawnOf !== scene ? [] : gripsOf(scene, room, holds)), [built, drawnOf, holds, room, scene, version]);
  useEffect(() => {
    if (built !== null) frameBuild.current(built);
  }, [built, version]);
  /** The view in which the whole board is a handle. */
  const working = trying || (together && view === "look");
  const hintNodes = useMemo(() => new Map<Grip["kind"], HTMLElement>(), []);
  const finger = scrolls && touch;
  const allHints = useMemo(() => (built === null ? [] : hintsOf(built, room, grips)), [built, grips, room]);
  // One at a time: the rings on the knobs and the buttons say the rest.
  const hints = working && live && !probing && !desk.sceneOnly && closed === null ? allHints.filter(({ kind }) => !(kind === "lean" && finger && buildPage !== undefined)).slice(0, 1).filter(({ kind }) => !worked.has(kind)) : [];
  const errors = [...partErrors, ...sendErrors];
  const toast = (
    <>
      <Errors errors={errors} />
      {hint === null ? null : (
        <div className="pointer-events-none rounded-full bg-orbe-fg px-4 py-2 text-center font-orbe text-sm font-semibold text-orbe-ground" data-testid="gesture-hint">
          {hint}
        </div>
      )}
    </>
  );
  const own = surface === "cli";
  const edge = gutter(phone);
  const waits = view === "build" && !building;
  const row = !rowed && tabs.length > 1;
  const headed = closed === null && scene !== null && (building || waits || filled || (!desk.sceneOnly && (row || own)));
  const inset = headed ? ROW_PX : 0;
  /** A circuit that waits for a person at a step, and where its own steps would go on. */
  const waiter = () => {
    if (held === null || guiding === null) return null;
    const { guide: next, take } = held;
    const words = "The agent changed the circuit.";
    if (next === undefined) {
      return (
        <Held
          act="See the new circuit"
          press={() => {
            pick("look");
            take();
          }}
          words={`${words} These steps still build the one before.`}
        />
      );
    }
    const has = builtBefore(guiding.guide, guiding.kept);
    const at = goOnAt(next, has);
    const out = leftOver(guiding.guide, next, has);
    return <Held act={`Go to step ${at}`} press={take} words={`${words} ${out.length === 0 ? "What you built stays." : `Take out ${out.join(" and ")} first.`} The new steps go on at ${at}, “${next.steps[at - 1]?.title}”.`} />;
  };
  const news = said ? (
    <p className={`${PANEL} m-0 max-w-full rounded-orbe-bar px-3.5 py-2 text-sm`} data-testid="circuit-changed" role="status">
      The agent changed the circuit, so it runs from the start.
    </p>
  ) : null;
  return (
    <div
      className={`orbe-viewer overflow-hidden ${filled ? "fixed inset-0 m-0 h-dvh max-h-none w-screen max-w-none border-0 p-0" : "relative h-full w-full"}`}
      data-testid="viewer"
      data-surface={surface}
      ref={setBox}
      style={{ touchAction: scrolls ? "pan-y" : "none", background: stage.background }}
    >
      <ShowError>
        {/* The effect composer forces tone mapping off. Bloom reads only the LED glow meshes. */}
        <Canvas dpr={[1, 1.75]} flat gl={{ antialias: false, alpha: false }} onCreated={created}>
          <StageBackdrop color={look.traits.has("floor") ? ground.back : stage.background} />
          <CameraRig below={below && !building} onBelow={setWantsBelow} passable={passable && !building} aim={building ? aim : null} framing={framing} leaned={room.leaned} free={building || waits ? guideRoom : free} mode={mode} onHand={guiding?.onHand} pad={pad} pageScroll={scrolls} />
          <ProbeMarks built={built} marks={marks} probes={probes} room={room} />
          <PartMark built={built} mark={warnedMark} of={warned} room={room} />
          <PartMark built={built} mark={pointedMark} of={pointed} room={room} />
          <HintPlaces hints={hints} nodes={hintNodes} room={room} />
          {guiding === null || built === null || scene === null || drawnOf !== scene ? null : (
            <GuideStage
              built={built}
              calm={calm}
              colours={stage}
              guide={guiding.guide}
              narrow={phone}
              onAim={setAim}
              onTick={guiding.onTick}
              open={building}
              play={guiding.play}
              room={guideRoom?.[0] ?? null}
              scene={scene}
              svg={names}
            />
          )}
          {scene === null ? null : (
            <Suspense fallback={null}>
              <SceneView
                active={null}
                chosen={known}
                claim={claim}
                colours={stage}
                first={null}
                frame={frame}
                handle={view === "look" && !together}
                hover={hover}
                ledPeak={ledPeak}
                marked={live && !desk.sceneOnly && !building}
                onBuilt={onBuilt}
                onPick={onPick}
                outlines={!desk.sceneOnly}
                room={room}
                story={story}
                takes={takes}
                probing={probing && !building}
                resting={building && guiding.step > 0}
                scene={scene}
                pageFinger={scrolls}
                trying={trying}
                whole={working}
                screens={screens}
                seeThrough={seeThrough}
                selected={desk.selected}
                send={act}
                used={used || (!together && view === "look")}
              />
            </Suspense>
          )}
        </Canvas>
      </ShowError>
      <GrabHints fill={finger && buildPage === undefined ? fill : null} hints={hints} nodes={hintNodes} take={takes} />
      <svg aria-hidden="true" className="orbe-guide-names pointer-events-none absolute inset-0 z-[6] size-full font-orbe" ref={names} />
      {headed ? (
        <header
          className="pointer-events-none absolute z-30 flex h-10 items-center gap-3 font-orbe"
          data-testid="row"
          style={{ top: edge, left: edge, right: building || waits || phone || filled ? edge : railWidth(size) + 2 * edge }}
        >
          {row ? <ViewTabs className="pointer-events-auto shadow-orbe" pick={pick} tabs={tabs} view={view} /> : null}
          {own && !phone ? (
            <div className="flex min-w-0 items-center gap-2">
              <Project name={scene?.project} />
              {tested === null || view !== "look" ? null : <TestedWord onPress={() => dispatch({ type: "chip", card: "test", phone, folds: NO_FOLDS })} open={pressed(desk, "test", phone, NO_FOLDS)} tested={tested} />}
            </div>
          ) : null}
          <div className={`flex shrink-0 items-center gap-1.5 ${row || own ? "ml-auto" : "w-full justify-between pl-2"}`}>
            {building ? <GuideWhere now={guiding} phone={phone} /> : null}
            {own && phone && view !== "build" ? <Clock source={source} /> : null}
          </div>
          {filled ? (
            <button aria-label="Back to the page" className="pointer-events-auto grid size-10 shrink-0 place-items-center rounded-full bg-orbe-panel text-orbe-fg shadow-orbe" data-testid="full-close" onClick={() => window.history.back()} type="button">
              <X aria-hidden="true" className="size-5" />
            </button>
          ) : null}
        </header>
      ) : null}
      {scrolls && touch && buildPage === undefined && live ? (
        <button aria-label="Fill the screen" className="pointer-events-auto absolute top-2 right-2 z-30 grid size-11 place-items-center rounded-full bg-orbe-panel text-orbe-fg shadow-orbe" data-testid="full-open" onClick={fill} type="button">
          <Maximize2 aria-hidden="true" className="size-4.5" />
        </button>
      ) : null}
      <p aria-live="polite" className="sr-only">
        {steps === "new" ? "The building steps are here, under Build." : ""}
      </p>
      {building && closed === null ? <GuideWhole held={waiter()} hint={hint} inset={edge + inset - 4} now={guiding} onRoom={setGuideRoom} size={size} /> : null}
      {waits && closed === null ? <BuildWaits at={guide === undefined ? 0 : Math.min(keptStep(guide), guide.steps.length)} inset={edge + inset - 4} old={steps === "old"} onRoom={setGuideRoom} size={size} /> : null}
      {built === null && closed === null ? (
        own && scene === null ? (
          <div className="pointer-events-none absolute inset-0 grid place-content-center gap-2 p-6 text-center font-orbe" data-testid="no-circuit">
            <h2 className="m-0 font-bold text-2xl text-orbe-fg tracking-[-0.015em]">No circuit yet</h2>
            <p className="m-0 max-w-[24rem] text-pretty text-orbe-muted">It shows up here when your agent opens one. You can leave this page open.</p>
          </div>
        ) : (
          <div className="pointer-events-none absolute inset-0 grid place-items-center p-4 text-center font-orbe text-sm text-orbe-muted" data-testid="loading">
            {scene === null ? "Waiting for the session…" : "Loading the scene…"}
          </div>
        )
      ) : null}
      {warned === null || desk.sceneOnly || building ? null : (
        <div className="pointer-events-none absolute left-0 top-0 z-[4] rounded-orbe-bar border-2 border-orbe-warn" data-ref={warned} data-testid="warned-part" ref={warnedMark} style={{ visibility: "hidden" }}>
          <span className="absolute -right-2 -top-2 grid size-5 place-items-center rounded-full bg-orbe-warn font-orbe text-[13px] font-bold leading-none text-black">!</span>
        </div>
      )}
      {pointed === null || desk.sceneOnly ? null : (
        <div className="pointer-events-none absolute left-0 top-0 z-[4] rounded-orbe-bar border-2 border-orbe-fg" data-ref={pointed} data-testid="pointed-part" ref={pointedMark} style={{ visibility: "hidden" }} />
      )}
      {closed === null ? <TestedStatus tested={tested} /> : null}
      {(closed === null && (building || waits)) || (own && scene === null) ? null : closed === null && box !== null && scene !== null && live ? (
        <DeskLayer
          act={act}
          choose={setTouched}
          grips={grips}
          fold={fold}
          folded={folded}
          inset={inset}
          said={news}
          desk={desk}
          drawn={built}
          room={room}
          look={() => pick("look")}
          touched={touched}
          trying={trying}
          dispatch={dispatch}
          marks={marks}
          onFree={setFree}
          phone={phone}
          probes={probes}
          probing={probing}
          scene={scene}
          send={send}
          setProbes={setProbes}
          setProbing={setProbing}
          size={size}
          hold={hold}
          seen={seen}
          pointed={pointed}
          setPointed={setPointed}
          stage={box}
          tested={tested}
          surface={surface}
          toast={toast}
          touch={touch}
          source={source}
          waiting={waiting}
          unread={unread}
          view={tools}
        />
      ) : closed === null ? (
        <Overlay
          bar={
            <Bar>
              <ViewTools {...tools} />
              <MoreMenu live={false} probing={probing} size={size} setProbing={setProbing} tools={false} touch={touch} view={tools} />
            </Bar>
          }
          inset={inset}
          onFree={setFree}
          pad={null}
          phone={phone}
          size={size}
          toast={toast}
        />
      ) : null}
      {closed === null ? null : (
        <div className="absolute inset-0 z-40 grid place-items-center bg-orbe-ground/80 p-4 text-center font-orbe text-base text-orbe-fg" data-testid="closed">
          {scene?.reopen === undefined ? `the session ended: ${closed}` : <ClosedCard reason={closed} reopen={scene.reopen} />}
        </div>
      )}
      {preview === null ? null : (
        <Tip box={box} interactive testid="probe-tip" x={preview.x} y={preview.y}>
          <div className="flex items-center gap-2">
            <span>{preview.ref}</span>
            <button aria-label="Cancel" className="ml-auto grid size-7 place-items-center rounded-full text-orbe-muted hover:bg-orbe-field hover:text-orbe-fg" onClick={() => setPreview(null)} type="button">
              <X aria-hidden="true" className="size-4" />
            </button>
          </div>
          <ReadLine refName={preview.ref} scene={scene} source={source} />
          <button className="mt-1.5 min-h-9 w-full rounded-full bg-orbe-probe/15 px-4 font-semibold text-orbe-probe hover:bg-orbe-probe/25" data-testid="probe-pin" onClick={pinPreview} type="button">
            Pin this probe
          </button>
        </Tip>
      )}
      <HoverLabel box={box} hover={hover} probes={probes} probing={probing} scene={scene} source={source} />
    </div>
  );
}
