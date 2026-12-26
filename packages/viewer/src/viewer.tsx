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
import { X } from "lucide-react";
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
import { Bar, CameraPadView, ChipRow, ModeSwitch, MoreMenu, Rule, type ViewProps, ViewTools } from "./desk-view";
import { Figures } from "./figures";
import { FollowGrip, gripsOf, TryTray } from "./grips";
import { type Aim, type Guide, guideFits } from "./guide/guide";
import { GuideStage } from "./guide/stage";
import { type GuideNow, useGuide } from "./guide/use-guide";
import { GuideButton, GuideCard, GuideDone, GuidePage, GuideWhole } from "./guide/view";
import { useLatest, useSize, useTraced } from "./hooks";
import { createHoverStore, type HoverStore } from "./hover";
import { InputsBody } from "./inputs";
import { gutter, Overlay, PHONE_PX, railWidth, ROOMY_PX, type Size } from "./overlay";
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
import { BLOCK, leanAngle, Room } from "./room";
import { type Pick, SceneView } from "./scene-view";
import { commandLine, errorText, type SessionSource } from "./session";
import { useStageTheme } from "./stage-theme";
import { TestBody, TestedStatus, TestedWord } from "./tested";
import type { Rect } from "./view-fit";
import { useWay } from "./way";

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
  pad: ReactNode;
  toast: ReactNode;
  onFree: (free: readonly Rect[] | null) => void;
  room: Room;
  drawn: DrawnScene | null;
  /** One view follows the hand, or a switch goes between looking and trying. */
  together: boolean;
  trying: boolean;
  setTrying: (on: boolean) => void;
  /** The control touched last. */
  touched: Ref | null;
  choose: (ref: Ref) => void;
  /** Sends what a control beside the board does, as a hand on the board does. */
  act: (command: Command) => Promise<Reply | null>;
  /** The build guide, when the project has one that fits the scene. */
  guide: GuideNow | null;
  /** The guide shows in a card, not over the whole view. */
  guideInCard: boolean;
  /** A page of its own that opens in place of the guide. */
  guidePage: string | undefined;
  /** That page is one file, to save. */
  guideSaves: boolean;
  saveGuide: (() => void) | undefined;
}

/** The bar, the cards and the probe markers of a running session. It reads `get` for the Part and
 * Probes cards, so those reads redraw only this layer. */
function DeskLayer({ stage, scene, source, send, desk, dispatch, phone, size, surface, probes, setProbes, probing, setProbing, touch, marks, unread, seen, tested, pointed, setPointed, waiting, hold, view, pad, toast, onFree, room, drawn, together, trying, setTrying, touched, choose, act, guide, guideInCard, guidePage, saveGuide }: DeskProps) {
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
        return <InputsBody scene={scene} send={send} source={source} />;
      case "serial":
        return <SerialBody source={source} />;
      case "warnings":
        return <WarningsBody source={source} />;
      case "network":
        return <NetworkBody source={source} />;
      case "test":
        return tested === null ? null : <TestBody point={setPointed} pointed={pointed} scene={scene} tested={tested} />;
      case "guide":
        return guide === null ? null : <GuideCard now={guide} save={saveGuide} />;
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
  const holds = useMemo(() => hold?.all ?? [], [hold]);
  // The room knows its sensors once the scene is built.
  const grips = useMemo(() => (drawn === null ? [] : gripsOf(scene, room, holds)), [drawn, holds, room, scene]);
  const open = hide || trying ? [] : chips(desk, surface, seen);
  const own = surface === "cli";
  const entry =
    guide === null || guide.open || (guideInCard && desk.cards.guide !== "closed") ? null : guidePage !== undefined ? (
      <GuidePage href={guidePage} saves={guideSaves} />
    ) : (
      <GuideButton now={guideInCard ? { ...guide, start: () => dispatch({ type: "chip", card: "guide", phone, folds }) } : guide} />
    );
  const ending = guide?.open === true && guide.atEnd && !guideInCard ? <GuideEnding now={guide} send={send} source={source} /> : null;
  const roomy = size.width >= ROOMY_PX;
  return (
    <>
      {(trying ? [] : probes).map(({ ref }, k) => {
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
          <Bar full={phone && !hide} tray={trying && !hide ? (room.tilts === null ? "w-[37rem]" : "w-[30rem]") : undefined}>
            {trying && !hide ? <TryTray grips={grips} phone={phone} room={room} send={act} source={source} /> : null}
            {hide ? null : (
              <PlayControls
                clock={own && !phone}
                follow={trying ? null : together ? <FollowGrip at={touched} choose={choose} grips={grips} phone={phone} room={room} send={act} source={source} /> : undefined}
                hold={hold}
                phone={phone}
                send={send}
                source={source}
              />
            )}
            {together || hide ? null : <ModeSwitch set={setTrying} trying={trying} />}
            {open.length === 0 ? null : (
              <>
                {roomy ? <Rule /> : null}
                <ChipRow cards={open} desk={desk} dispatch={dispatch} folds={folds} phone={phone} unread={unread} />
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
            {own && !hide ? (
              <div className="flex max-w-full items-center gap-3">
                {/* A name that leaves the word no room has its line to itself. */}
                <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1.5">
                  <Project name={scene.project} />
                  {tested === null ? null : <TestedWord onPress={() => dispatch({ type: "chip", card: "test", phone, folds })} open={pressed(desk, "test", phone, folds)} tested={tested} />}
                </div>
                {phone ? <Clock source={source} /> : null}
              </div>
            ) : null}
            {hide ? null : entry}
            {phone || ending === null ? null : (
              <div className="max-w-full" data-covers>
                {ending}
              </div>
            )}
            <Notices
              onlyFault={hide}
              onWarning={() => {
                // What it says is read in the circuit, so trying ends there.
                if (trying) setTrying(false);
                if (desk.cards.warnings === "folded") dispatch({ type: "fold", card: "warnings" });
                else dispatch({ type: "raise", card: "warnings" });
              }}
              source={source}
              waiting={waiting}
            />
            {probing ? <ProbingNote end={() => setProbing(false)} touch={touch} /> : null}
          </>
        }
        onFree={onFree}
        onRails={setHeights}
        pad={pad}
        phone={phone}
        rails={hide || phone || trying ? null : { left: railCards(desk, "left").map(card), right: railCards(desk, "right").map(card) }}
        size={size}
        solo={hide ? null : solo === null || trying ? (phone ? ending : null) : card(solo)}
        toast={toast}
      />
    </>
  );
}

/** The end of the guide, which knows whether the circuit runs. */
function GuideEnding({ now, source, send }: { now: GuideNow; source: SessionSource; send: (command: Command) => void }) {
  const frame = useLatest(source);
  return <GuideDone now={now} paused={frame?.state === "paused"} start={() => send({ cmd: "play" })} />;
}

export interface ViewerProps {
  readonly source: SessionSource;
  /** The build guide of the project or the Block. The viewer offers it when every part and wire it
   * names is in the scene. */
  readonly guide?: Guide | undefined;
  /** Where the guide shows. The viewer's own is `whole`. `only` is a page with a guide and no
   * session, which has nothing to go back to. */
  readonly guideIn?: "whole" | "card" | "only" | { readonly page: string };
  /** What a view too small for the guide does when a person opens it: fills the window, or opens
   * another page, as a frame on somebody's site must. */
  readonly guideSmall?: "fill" | { readonly page: string };
  /** Opens with the guide, as an address that ends in `guide` asks. */
  readonly guideOpen?: boolean;
  /** Saves the guide as one file, for a device this page does not open on. */
  readonly onSaveGuide?: (scene: SceneMessage, frame: FrameMessage | null, screens: readonly (ScreenImage | undefined)[]) => void;
  /** Called once the canvas has its renderer, scene and camera. */
  readonly onCreated?: (state: RootState) => void;
  /** Called each time a scene's parts and wires are built. A page that shows a picture until then
   * holds the viewer `inert` under it, which turns its keys off too. */
  readonly onSceneBuilt?: () => void;
  /** A wheel scrolls the page, and zooms only with Ctrl or ⌘. One finger scrolls the page,
   * unless it lands on a dial, a glass or a button. Two fingers orbit and zoom. The site starts
   * with every card closed. The viewer's own page leaves this off. */
  readonly pageScroll?: boolean;
}

const HINT_MS = 1600;

/** What lets go of what `command` pressed or moved, or undefined when it holds nothing. */
function undone(command: Command): Command | undefined {
  if (command.cmd === "press") return { cmd: "release", ref: command.ref };
  if (command.cmd === "set" && "rest" in command && command.rest !== undefined) return { cmd: "set", ref: command.ref, value: command.rest };
  return undefined;
}

const KEYS = new Set(["t", "h", "f", "u", "p", "escape"]);
/** What a person types into, whose letters are its own. A slider takes none. */
const TYPES = "input:not([type=range]), textarea, select, [contenteditable=true]";

/** Draws the session's scene and its frames, sends presses, `set`, `play`, `pause` and `get`
 * back, and floats the cards over it. `T` toggles the top view, `H` the scene alone, `F` frames
 * the scene and `P` the probe. */
export function Viewer({ source, onCreated, onSceneBuilt, pageScroll = false, guide, guideIn = "whole", guideSmall, guideOpen = false, onSaveGuide }: ViewerProps) {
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
  const [under, setUnder] = useState(() => new URLSearchParams(window.location.search).has("under"));
  const look = useLook();
  const chosenBackground = useBackground();
  const ground = look.id === "drawn" ? DRAWN[look.theme] : chosenBackground;
  Object.assign(lens, look.traits.has("camera") ? { fov: 22, tilt: 47, azimuth: -35 } : { fov: 30, tilt: 40, azimuth: -35 });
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

  const deskKey = `orbe-viewer-desk-${surface}`;
  const [kept, dispatch] = useReducer(deskReducer, surface, (from: Surface) => readDesk(stored.get(`orbe-viewer-desk-${from}`), from));
  useEffect(() => stored.set(deskKey, JSON.stringify(kept)), [kept, deskKey]);
  const settable = (scene?.world?.length ?? 0) + (scene?.params?.length ?? 0) > 0;
  const [tested, setTested] = useState<TestedMessage | null>(null);
  const desk = useMemo(() => {
    const set = settable ? kept : without(kept, "inputs");
    return tested === null ? without(set, "test") : set;
  }, [kept, settable, tested]);
  const inCard = guideIn === "card";
  const only = guideIn === "only";
  const fits = useMemo(() => (guide !== undefined && scene !== null && guideFits(scene, guide) ? guide : undefined), [guide, scene]);
  const [aim, setAim] = useState<Aim | null>(null);
  const [guideRoom, setGuideRoom] = useState<readonly Rect[] | null>(null);
  const guiding = useGuide(fits, box, !inCard, pageScroll, pad.reframe, guideOpen);
  const guideCard = inCard && guiding !== null && shows(desk, "guide", phone) && desk.cards.guide === "open";
  useEffect(() => {
    if (!inCard || guiding === null || guideCard === guiding.open) return;
    if (guideCard) guiding.start();
    else guiding.leave();
  }, [guideCard, guiding, inCard]);
  /** The steps show, so the circuit has no power and the parts are the guide's to move. */
  const building = guiding !== null && guiding.open && (only || !guiding.atEnd);
  const covered = building && !inCard;
  /** One finger and the wheel are the page's, unless the guide fills the window. */
  const scrolls = pageScroll && !filled;
  useEffect(() => {
    if (building) setMode("tilted");
  }, [building]);
  const fills = useRef(false);
  fills.current = guideSmall === "fill" && small;
  useLayoutEffect(() => setFilled(covered && fills.current), [covered]);
  // The top layer is over everything else on the page, and the canvas stays where it is.
  useLayoutEffect(() => {
    if (!filled || box === null) return;
    box.popover = "manual";
    box.showPopover();
    return () => {
      box.popover = null;
    };
  }, [box, filled]);
  /** Beside a card, the steps take the largest room it leaves. */
  const stepRoom = useMemo(() => (covered ? guideRoom : (free?.toSorted((a, b) => b.width * b.height - a.width * a.height) ?? null)), [covered, free, guideRoom]);
  const calm = typeof window.matchMedia === "function" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  const names = useRef<SVGSVGElement>(null);
  const saveGuide = onSaveGuide === undefined || scene === null ? undefined : () => onSaveGuide(scene, frame.current, screens.current);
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
  const together = useWay() === "together";
  const [asked, setAsked] = useState(false);
  const trying = asked && !together;
  /** The control a hand touched last, on the board or in the bar. */
  const [touched, setTouched] = useState<Ref | null>(null);
  /** The build is off the bench in the one view, so the camera makes room for it. */
  const [lifted, setLifted] = useState(false);
  useEffect(
    () =>
      room.subscribe(() => {
        const { inHand, blockHeld, lean } = room.get();
        setLifted(together && (inHand || leanAngle(lean) > 0));
        if (inHand && room.tilts !== null) setTouched(room.tilts);
        else if (blockHeld && room.hears !== null) setTouched(room.hears.ref);
      }),
    [room, together],
  );

  const sceneBuilt = useRef(onSceneBuilt);
  sceneBuilt.current = onSceneBuilt;
  /** Frames the build, and the bench a hand uses around it once a person tries it. */
  const flat = useRef<{ of: DrawnScene; boxes: readonly Boxed[] } | null>(null);
  const frameBuild = useRef((_: DrawnScene) => {});
  frameBuild.current = (next) => {
    // Measured once, flat on the bench: a hand may have the build by now.
    if (flat.current?.of !== next) flat.current = { of: next, boxes: drawnBoxes(next) };
    const boxes: Boxed[] = [...flat.current.boxes];
    const { hears } = room;
    if (hears !== null) {
      const [far, aside] = trying ? [230, 62] : [34 + 2 * BLOCK[2], 58 + BLOCK[0]];
      for (const [ahead, side] of [[far, aside], [far, trying ? -aside : aside], [0, 0]] as const) {
        const at = hears.from.clone().addScaledVector(hears.along, ahead).addScaledVector(hears.across, side);
        boxes.push({ min: [at.x, hears.floor, at.z], max: [at.x, hears.floor + (trying ? 10 : 2 * BLOCK[1]), at.z] });
      }
    }
    if ((trying || lifted) && room.tilts !== null) {
      const all = union(boxes);
      boxes.push({ min: [...all.min], max: [all.max[0], all.max[1] + 46, all.max[2]] });
    }
    framing.set(boxes, trying ? "try" : lifted ? "held" : "look");
  };
  useEffect(() => {
    if (built !== null) frameBuild.current(built);
  }, [built, trying, lifted]);
  const onBuilt = useCallback(
    (next: DrawnScene) => {
      setPartErrors(next.errors);
      setBuilt(next);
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
          fail(error instanceof Error ? error.message : String(error));
          return null;
        },
      );
    },
    [scene, source],
  );

  /** Sends what a hand does on the board. */
  const act = useCallback(
    (command: Command) => {
      if (command.cmd === "set" && scene === running.current) {
        setUsed(true);
        const ref = "ref" in command ? command.ref : null;
        if (ref?.endsWith(".position") === true) setTouched(ref.slice(0, -".position".length) as Ref);
        if (frame.current?.state === "paused") setWaiting(frame.current.t_ps);
      }
      return send(command);
    },
    [scene, send],
  );

  useEffect(
    () =>
      source.subscribe((message) => {
        if (message.type === "scene") {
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
          setWarned(message.warning?.ref ?? null);
          const printed = (message.serial ?? []).filter((port) => port.text !== "");
          // A card that opens by itself would slide the board from under the hand that reaches for it.
          if (printed.length > 0 && room.tilts === null && room.hears === null) dispatch({ type: "printed" });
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
      if (!KEYS.has(key)) return;
      if (key === "t") setMode((current) => (current === "top" ? "tilted" : "top"));
      else if (key === "h") dispatch({ type: "sceneOnly", on: !deskNow.current.sceneOnly });
      else if (key === "f") pad.reframe();
      else if (key === "u") setUnder((on) => !on);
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

  /** Trying starts the time, as a build on a bench runs. */
  const setTrying = (on: boolean) => {
    setAsked(on);
    if (!on) return;
    setProbing(false);
    dispatch({ type: "select", part: null });
    setMode("tilted");
    if (frame.current?.state === "paused") void source.send({ cmd: "play" }).catch(() => {});
  };
  const soldered = scene?.built.instances.some((each) => each.trim !== undefined) ?? false;
  const view: ViewProps = { mode, setMode, pad, desk, dispatch, printed: (built?.printed.length ?? 0) > 0, seeThrough, setSeeThrough, soldered, under, setUnder };
  const seen: Seen = { ...gave, settable, probes: probes.length };
  const holds = useMemo(() => (scene === null ? [] : holdsOf(scene)), [scene]);
  const known = chosen !== null && holds.includes(chosen);
  const holding = known ? chosen : holds[0];
  const hold = useMemo<Hold | null>(() => (holding === undefined ? null : { ref: holding, all: holds, choose: setChosen }), [holding, holds]);
  const padView = desk.pad ? <CameraPadView pad={pad} top={mode === "top"} /> : null;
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
          <CameraRig aim={building ? aim : null} framing={framing} free={building ? stepRoom : free} mode={mode} onHand={guiding?.onHand} pad={pad} pageScroll={pageScroll} />
          <ProbeMarks built={built} marks={marks} probes={probes} room={room} />
          <PartMark built={built} mark={warnedMark} of={warned} room={room} />
          <PartMark built={built} mark={pointedMark} of={pointed} room={room} />
          {guiding === null || built === null || scene === null ? null : (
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
              room={stepRoom?.[0] ?? null}
              scene={scene}
              svg={names}
            />
          )}
          {scene === null ? null : (
            <Suspense fallback={null}>
              <SceneView
                active={holds.length > 1 ? (holding ?? null) : null}
                chosen={known}
                claim={claim}
                colours={stage}
                first={holding ?? null}
                frame={frame}
                handle={together}
                hover={hover}
                ledPeak={ledPeak}
                marked={live && !desk.sceneOnly && !building}
                onBuilt={onBuilt}
                onPick={onPick}
                outlines={!desk.sceneOnly}
                room={room}
                probing={probing && !building}
                resting={building && guiding.step > 0 && !guiding.atEnd}
                scene={scene}
                trying={trying}
                screens={screens}
                seeThrough={seeThrough}
                under={under && soldered}
                selected={desk.selected}
                send={act}
                used={used}
              />
            </Suspense>
          )}
        </Canvas>
      </ShowError>
      <svg aria-hidden="true" className="orbe-guide-names pointer-events-none absolute inset-0 z-[6] size-full font-orbe" ref={names} />
      {covered && closed === null ? <GuideWhole now={guiding} onRoom={setGuideRoom} save={saveGuide} size={size} /> : null}
      {built === null && closed === null ? (
        <div className="pointer-events-none absolute inset-0 grid place-items-center p-4 text-center font-orbe text-sm text-orbe-muted" data-testid="loading">
          {scene === null ? "Waiting for the session…" : "Loading the scene…"}
        </div>
      ) : null}
      {warned === null || desk.sceneOnly ? null : (
        <div className="pointer-events-none absolute left-0 top-0 z-[4] rounded-orbe-bar border-2 border-orbe-warn" data-ref={warned} data-testid="warned-part" ref={warnedMark} style={{ visibility: "hidden" }}>
          <span className="absolute -right-2 -top-2 grid size-5 place-items-center rounded-full bg-orbe-warn font-orbe text-[13px] font-bold leading-none text-black">!</span>
        </div>
      )}
      {pointed === null || desk.sceneOnly ? null : (
        <div className="pointer-events-none absolute left-0 top-0 z-[4] rounded-orbe-bar border-2 border-orbe-fg" data-ref={pointed} data-testid="pointed-part" ref={pointedMark} style={{ visibility: "hidden" }} />
      )}
      {closed === null ? <TestedStatus tested={tested} /> : null}
      {closed === null && covered ? null : closed === null && box !== null && scene !== null && live ? (
        <DeskLayer
          act={act}
          choose={setTouched}
          guide={guiding}
          guideInCard={inCard}
          guidePage={typeof guideIn === "object" ? guideIn.page : small && typeof guideSmall === "object" ? guideSmall.page : undefined}
          guideSaves={typeof guideIn === "object"}
          saveGuide={saveGuide}
          desk={desk}
          drawn={built}
          room={room}
          setTrying={setTrying}
          together={together}
          touched={touched}
          trying={trying}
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
          view={view}
        />
      ) : closed === null ? (
        <Overlay
          bar={
            <Bar>
              <ViewTools {...view} />
              <MoreMenu live={false} probing={probing} size={size} setProbing={setProbing} tools={false} touch={touch} view={view} />
            </Bar>
          }
          onFree={setFree}
          pad={padView}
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
