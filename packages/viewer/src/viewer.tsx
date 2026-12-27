// Adapted from maker-sandbox (MIT, Copyright 2026 Alwurts).
// The viewer: the scene on the whole canvas, and one bar and the cards over it, which overlay.tsx
// places. The scene moves into the room they leave through the camera's view offset, so a click
// still lands on what it shows.

import { Canvas, type RootState, useFrame, useThree } from "@react-three/fiber";
import {
  Component,
  type ComponentProps,
  type CSSProperties,
  memo,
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
import { useBackground } from "./backgrounds";
import { ClosedCard } from "./closed";
import { Flows } from "./current-flow";
import { CurrentLayer, type CurrentRead } from "./current-layer";
import { CurrentNote, CurrentNumbers, CurrentWords } from "./current-note";
import type { NumberNode } from "./current-numbers";
import { Box3, Color, type Object3D, Vector3 } from "three";
import { type DrawnScene, drawnBoxes, tagOf } from "./draw";
import { CameraRig, createFramingStore } from "./camera-rig";
import { Card, NetworkBody, PartBody, ProbesBody, SerialBody, useProbeRead, WarningsBody } from "./cards";
import {
  type CardId,
  CARDS,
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
  tucked,
  without,
} from "./desk";
import { Bar, ChipRow, InputsChip, MoreMenu, Rule, type ViewProps } from "./desk-view";
import { Figures } from "./figures";
import { FULL_BOX, useFull } from "./full";
import { useSize, useTraced } from "./hooks";
import { createHoverStore, type HoverStore } from "./hover";
import { Inputs, inputsOf } from "./inputs";
import { gutter, Overlay, PHONE_PX, railWidth, ROOMY_PX, type Size } from "./overlay";
import { Clock, holdsOf, Notices, openWarnings, PANEL, PlayControls, Project } from "./play-bar";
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
import { Redraw } from "./redraw";
import { instanceAt } from "./refs";
import { type Pick, SceneView } from "./scene-view";
import { type Answer, commandLine, errorText, type SessionSource } from "./session";
import { stored } from "./stored";
import { TestBody, TestedStatus, TestedWord } from "./tested";
import { useCloser, useTurnKeys } from "./turn/hands";
import { TurnMarker, useCube } from "./turn/marker";
import { createTurn, type Turn } from "./turn/turn";
import type { Rect } from "./view-fit";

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

/** How often the cards read `get` while the session plays, in ms of wall time. */
const READ_MS = 100;
/** A phone shows one card, which its title folds, so the stage folds none. */
const NO_FOLDS: ReadonlySet<CardId> = new Set();

/** Once one is true it stays true until a new scene, so a row of More never goes. */
const NOTHING: Seen = { warned: false, diagnosed: false, networked: false };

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
function HoverLabel({ hover, box, scene, source, probing, probes, flows, read }: { flows: Flows | null; read: CurrentRead | null; hover: HoverStore; box: HTMLElement | null; scene: SceneMessage | null; source: SessionSource; probing: boolean; probes: readonly Probe[] }) {
  const hovered = useSyncExternalStore(hover.subscribe, hover.get);
  // A wire's current stands in for the hole or the part behind it.
  if (flows !== null && read !== null && hovered?.value === undefined && !probing) {
    return (
      <Tip box={box} over={read.finger} testid="hover-label" x={read.x} y={read.y}>
        <CurrentWords flows={flows} link={read.link} />
      </Tip>
    );
  }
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
          <span className="text-orbe-muted">{hovered.ref.slice(1)}</span>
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

/** Paints the canvas clear colour and the scene background. */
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

/** Each probe's marker, and what places them all where the last draw left the camera. */
interface ProbeLabels {
  readonly nodes: Map<Ref, HTMLElement>;
  place: () => void;
}

/** Moves each probe's marker to where it was pinned, or to its part's middle, each frame. A
 * marker past the edge stays on the edge, and its label turns to the side with room. A label
 * that would cover another moves down below it. */
function ProbeMarks({ probes, built, marks }: { probes: readonly Probe[]; built: DrawnScene | null; marks: ProbeLabels }) {
  const places = useMemo(
    () =>
      probes.map((probe) => {
        if (probe.at !== undefined) return new Vector3(...probe.at);
        const part = built === null ? null : partObject(built, probe.ref);
        return part === null ? null : new Box3().setFromObject(part).getCenter(new Vector3());
      }),
    [probes, built],
  );
  const get = useThree((state) => state.get);
  const place = () => {
    const { camera, size } = get();
    const labels: { label: HTMLElement; box: Box }[] = [];
    probes.forEach((probe, k) => {
      const node = marks.nodes.get(probe.ref);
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
  };
  useFrame(place);
  useLayoutEffect(() => {
    marks.place = place;
  });
  return null;
}

/** The room a part's mark leaves around it, and the least it measures, in CSS px. */
const MARK_PAD = 6;
const MARK_MIN = 30;

/** Moves `mark` around the part `of` belongs to, as the camera draws its box, each frame. A
 * part out of the picture has its mark on the edge it left by. */
function PartMark({ of, built, mark }: { of: Ref | null; built: DrawnScene | null; mark: { readonly current: HTMLElement | null } }) {
  const corners = useMemo(() => {
    const part = built === null || of === null ? null : partObject(built, of);
    if (part === null) return null;
    const { min, max } = new Box3().setFromObject(part);
    return [0, 1, 2, 3, 4, 5, 6, 7].map((k) => new Vector3(k & 1 ? max.x : min.x, k & 2 ? max.y : min.y, k & 4 ? max.z : min.z));
  }, [built, of]);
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

type SceneProps = ComponentProps<typeof SceneView>;

/** The canvas. It draws only when something asks, and it asks itself whenever a prop changes, so
 * all it shows comes in as a prop, or in a ref with a frame of the session. `Viewer` renders for
 * less than that, such as a count of unread lines. */
const Picture = memo(function Picture({
  built,
  framing,
  free,
  marks,
  onCreated,
  pageScroll,
  refits,
  pointed,
  pointedMark,
  probes,
  scene,
  turn,
  warned,
  warnedMark,
  ...shown
}: Omit<SceneProps, "scene"> & {
  scene: SceneMessage | null;
  built: DrawnScene | null;
  framing: ReturnType<typeof createFramingStore>;
  free: readonly Rect[] | null;
  marks: ProbeLabels;
  onCreated: (state: RootState) => void;
  pageScroll: boolean;
  refits: boolean;
  pointed: Ref | null;
  pointedMark: { readonly current: HTMLElement | null };
  probes: readonly Probe[];
  turn: Turn;
  warned: Ref | null;
  warnedMark: { readonly current: HTMLElement | null };
}) {
  return (
    // The effect composer forces tone mapping off. Bloom reads only the LED glow meshes.
    <Canvas dpr={[1, 1.75]} flat frameloop="demand" gl={{ antialias: false, alpha: false }} onCreated={onCreated}>
      <StageBackdrop color={shown.on.back} />
      <CameraRig framing={framing} free={free} pageScroll={pageScroll} refits={refits} turn={turn} />
      <ProbeMarks built={built} marks={marks} probes={probes} />
      <PartMark built={built} mark={warnedMark} of={warned} />
      <PartMark built={built} mark={pointedMark} of={pointed} />
      {scene === null ? null : (
        <Suspense fallback={null}>
          <SceneView {...shown} scene={scene} />
        </Suspense>
      )}
      <Redraw />
    </Canvas>
  );
});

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
  send: (command: Command) => Promise<Reply | null>;
  /** Sends what a line of the inputs does, as a hand on the board does. */
  act: (command: Command) => Promise<Reply | null>;
  /** The newest frame. */
  frame: { readonly current: FrameMessage | null };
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
  marks: ProbeLabels;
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
  view: ViewProps;
  /** The current of each link while it shows, or null. */
  flows: Flows | null;
  turn: ReactNode;
  toast: ReactNode;
  onFree: (free: readonly Rect[] | null) => void;
}

/** The bar, the cards and the probe markers of a running session. It reads `get` for the Part and
 * Probes cards, so those reads redraw only this layer. */
function DeskLayer({ stage, scene, source, send, act, frame, desk, dispatch, phone, size, surface, probes, setProbes, probing, setProbing, touch, marks, unread, seen, tested, pointed, setPointed, waiting, view, flows, turn, toast, onFree }: DeskProps) {
  const cube = useCube();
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

  // A new reading can change a label's width, and the board draws nothing for it.
  useLayoutEffect(() => marks.place());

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
  const own = surface === "cli";
  const roomy = size.width >= ROOMY_PX;
  const inputs = useMemo(() => inputsOf(scene), [scene]);
  const chip = useRef<HTMLButtonElement>(null);
  const list = (open: boolean) => dispatch({ type: "inputs", open });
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
              if (node === null) marks.nodes.delete(ref);
              else marks.nodes.set(ref, node);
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
              <>
                <PlayControls clock={own && !phone} send={send} source={source} />
                {roomy ? <Rule /> : null}
                {inputs.length === 0 ? null : (
                  <InputsChip
                    nodeRef={chip}
                    open={desk.inputs}
                    set={(open, keys) => {
                      list(open);
                      // A keyboard goes on in the list.
                      if (open && keys) window.setTimeout(() => stage.querySelector<HTMLElement>("[data-testid=inputs] :is(input, button)")?.focus());
                    }}
                  />
                )}
                <ChipRow desk={desk} dispatch={dispatch} folds={folds} phone={phone} surface={surface} unread={unread} />
              </>
            )}
            <MoreMenu cards={hide ? [] : tucked(desk, surface, seen)} live phone={phone} probing={probing} size={size} setProbing={setProbing} touch={touch} unread={unread} view={view} />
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
            <Notices
              onlyFault={hide}
              onWarning={() => {
                if (desk.cards.warnings === "folded") dispatch({ type: "fold", card: "warnings" });
                else dispatch({ type: "raise", card: "warnings" });
              }}
              source={source}
              waiting={waiting}
            />
            {flows === null || hide ? null : <CurrentNote end={() => view.setCurrent(false)} flows={flows} phone={phone} />}
            {probing ? <ProbingNote end={() => setProbing(false)} touch={touch} /> : null}
          </>
        }
        inputs={
          hide || !desk.inputs || inputs.length === 0 ? null : (
            <Inputs
              inputs={inputs}
              now={frame}
              onClose={() => {
                list(false);
                chip.current?.focus();
              }}
              scene={scene}
              send={act}
              source={source}
            />
          )
        }
        arranged={[desk, probes, probing, view.current, cube]}
        onFree={onFree}
        onRails={setHeights}
        phone={phone}
        rails={hide || phone ? null : { left: railCards(desk, "left").map(card), right: railCards(desk, "right").map(card) }}
        size={size}
        solo={hide || solo === null ? null : card(solo)}
        toast={toast}
        turn={turn}
      />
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
  /** The Block's own page. With it, a touch screen gets a button that shows the view full screen,
   * where one finger turns it and two pan and zoom. A frame that may not do that opens this page. */
  readonly page?: string;
  /** The page's picture still covers the view. Until it goes the board stays where the camera frames
   * it, as the picture shows it, and then it eases into the room the bar and the cards leave. */
  readonly covered?: boolean;
}

const HINT_MS = 1600;
/** With no room to move to, the board stays where the camera frames it. */
const NO_ROOMS: readonly Rect[] = [];
/** A view lower than this, in CSS px, has a small cube. */
const LOW_PX = 480;

/** What lets go of what `command` pressed or moved, or undefined when it holds nothing. */
function undone(command: Command): Command | undefined {
  if (command.cmd === "press") return { cmd: "release", ref: command.ref };
  if (command.cmd === "set" && "rest" in command && command.rest !== undefined) return { cmd: "set", ref: command.ref, value: command.rest };
  return undefined;
}

const KEYS = new Set(["h", "p", "c", "escape"]);
/** What a person types into, whose letters are its own. A slider takes none. */
const TYPES = "input:not([type=range]), textarea, select, [contenteditable=true]";

/** Draws the session's scene and its frames, sends presses, `set`, `play`, `pause` and `get`
 * back, and floats the cards over it. `H` shows the scene alone, `P` is the probe and `C` the current. The keys that
 * turn the view are in turn/hands.ts. */
export function Viewer({ source, onCreated, onSceneBuilt, pageScroll = false, page, covered = false }: ViewerProps) {
  const surface: Surface = pageScroll ? "site" : "cli";
  const on = useBackground();
  const [box, setBox] = useState<HTMLDivElement | null>(null);
  const size = useSize(box);
  const phone = size.width > 0 && size.width < PHONE_PX;
  const full = useFull(box, page);
  const filled = full?.on === true;
  /** One finger and the wheel are the page's, but not in full screen. */
  const scrolls = pageScroll && !filled;
  const [hint, setHint] = useState<string | null>(null);
  const [scene, setScene] = useState<SceneMessage | null>(null);
  const [live, setLive] = useState(false);
  const [built, setBuilt] = useState<DrawnScene | null>(null);
  const [seeThrough, setSeeThrough] = useState(true);
  const frame = useRef<FrameMessage | null>(null);
  const ledPeak = useRef<number[]>([]);
  const screens = useRef<(ScreenImage | undefined)[]>([]);
  const landed = useRef<(() => void) | null>(null);
  const hover = useMemo(createHoverStore, []);
  const [partErrors, setPartErrors] = useState<readonly string[]>([]);
  const [sendErrors, setSendErrors] = useState<readonly string[]>([]);
  const [closed, setClosed] = useState<string | null>(null);
  const framing = useMemo(createFramingStore, []);
  const turn = useMemo(createTurn, []);
  const claim = useMemo(() => ({ current: false }), []);
  const marks = useMemo<ProbeLabels>(() => ({ nodes: new Map(), place: () => {} }), []);
  const [free, setFree] = useState<readonly Rect[] | null>(null);

  const deskKey = `orbe-viewer-desk-${surface}`;
  const [kept, dispatch] = useReducer(deskReducer, surface, (from: Surface) => readDesk(stored.get(`orbe-viewer-desk-${from}`), from));
  useEffect(() => stored.set(deskKey, JSON.stringify(kept)), [kept, deskKey]);
  const [tested, setTested] = useState<TestedMessage | null>(null);
  const desk = useMemo(() => (tested === null ? without(kept, "test") : kept), [kept, tested]);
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
  const [gave, setGave] = useState<Seen>(NOTHING);
  const [warned, setWarned] = useState<Ref | null>(null);
  const warnedMark = useRef<HTMLDivElement>(null);
  const [pointed, setPointed] = useState<Ref | null>(null);
  const pointedMark = useRef<HTMLDivElement>(null);
  /** A person has pressed or moved something on the board or in the list. It outlasts a new scene, so
   * an agent that changes the circuit leaves it as it is. */
  const [used, setUsed] = useState(false);
  const [waiting, setWaiting] = useState<number | null>(null);
  /** A person asked for the current. It outlasts a new scene. */
  const [current, setCurrent] = useState(false);
  /** What each wire carries, from the moment the session says it until the current is hidden. */
  const [flows, setFlows] = useState<Flows | null>(null);
  const flowsNow = useRef<Flows | null>(null);
  const [read, setRead] = useState<CurrentRead | null>(null);
  /** The same, for the click or tap that made it. */
  const reads = useRef(false);
  const onRead = useCallback((next: CurrentRead | null) => {
    reads.current = next !== null;
    setRead(next);
  }, []);
  const numbers = useRef<(NumberNode | null)[]>([]);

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
  /** The scene the session runs, from the moment its message comes, before the page draws it. */
  const running = useRef<SceneMessage | null>(null);
  /** Sends a command for `scene`, and nothing once a new scene has come: that follows an `open`,
   * which restarts the session with nothing held. */
  const send = useCallback(
    (command: Command, reportRefusal = true): Promise<Answer | null> => {
      if (scene !== running.current) return Promise.resolve(null);
      const fail = (why: string) => {
        const line = `${commandLine(command)}: ${why}`;
        console.error(line);
        setSendErrors((errors) => [...errors, line]);
      };
      // The press lands, and nothing moves until time runs.
      if (command.cmd === "press" && frame.current?.state === "paused") setWaiting(frame.current.t_ps);
      if (command.cmd === "press") setUsed(true);
      return source.send(command).then(
        (reply) => {
          if (scene !== running.current) {
            // It ran after the `open`, on a scene where no hand holds anything.
            const undo = reply.ok ? undone(command) : undefined;
            if (undo !== undefined) source.send(undo).catch(() => {});
            return reply;
          }
          if (!reply.ok) fail(errorText(reply.error));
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

  // The session reads the currents only while a page shows them, and each scene starts without.
  useEffect(() => {
    if (!current || scene === null) return;
    let on = true;
    const show = (next: Flows | null) => {
      flowsNow.current = next;
      setFlows(next);
    };
    void send({ cmd: "currents", on: true }).then((answer) => {
      if (on && answer?.currents !== undefined) show(new Flows(answer.currents, performance.now()));
    });
    return () => {
      on = false;
      show(null);
      if (scene === running.current) source.send({ cmd: "currents", on: false }).catch(() => {});
    };
  }, [current, scene, send, source]);

  /** Sends what a hand does on the board or in the list of inputs. */
  const act = useCallback(
    (command: Command) => {
      if (command.cmd === "set" && scene === running.current) {
        setUsed(true);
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
          if (message.currents !== undefined) flowsNow.current?.take(message.currents, performance.now());
          landed.current?.();
          setLive(true);
          setWarned(message.warning?.ref ?? null);
          const printed = (message.serial ?? []).filter((port) => port.text !== "");
          if (printed.length > 0) dispatch({ type: "printed" });
          // What arrived while its card was out of sight.
          const wide = (box?.offsetWidth ?? PHONE_PX) >= PHONE_PX;
          const lines = printed.reduce((sum, port) => sum + (port.replace === true ? 0 : Math.max(1, port.text.split("\n").length - 1)), 0);
          const sent = message.network !== undefined && message.network.replace !== true ? message.network.lines.length : 0;
          setGave((was) => {
            const now: Seen = {
              warned: was.warned || openWarnings(message) > 0,
              diagnosed: was.diagnosed || message.diagnostics > 0,
              networked: was.networked || (message.network?.lines.length ?? 0) > 0,
            };
            return (Object.keys(now) as (keyof Seen)[]).every((each) => now[each] === was[each]) ? was : now;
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
        // A click or a tap on a wire asks for its current, not for the part behind it.
        if (reads.current) return;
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
      if (key === "h") dispatch({ type: "sceneOnly", on: !deskNow.current.sceneOnly });
      else if (key === "p") setProbing((on) => !on);
      else if (key === "c") setCurrent((on) => !on);
      else if (key === "escape") {
        if (preview !== null) setPreview(null);
        else if (probing) setProbing(false);
        else if (deskNow.current.selected !== null) dispatch({ type: "select", part: null });
        else if (full?.on === true) full.toggle();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [box, full, preview, probing]);
  useTurnKeys(turn, box, scrolls);
  // A part that answers a press keeps its second one, and a tap that chose a part takes that back.
  useCloser(
    turn,
    box,
    () => probing || claim.current || !["", "auto"].includes(box?.querySelector("canvas")?.style.cursor ?? ""),
    () => dispatch({ type: "select", part: null }),
  );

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
      show("Use two fingers to turn the view");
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
      setHint(null);
      box.removeEventListener("wheel", onWheel, { capture: true });
      box.removeEventListener("pointerdown", onPointerDown, { capture: true });
      box.removeEventListener("pointermove", onPointerMove, { capture: true });
      box.removeEventListener("pointerup", onPointerEnd, { capture: true });
      box.removeEventListener("pointercancel", onPointerEnd, { capture: true });
    };
  }, [box, claim, scrolls]);

  const created = useCallback(
    (state: RootState) => {
      // The first frame is the background's colour, never the renderer's black.
      state.gl.setClearColor(new Color(on.back));
      onCreated?.(state);
    },
    // The backdrop keeps the colour after this.
    [onCreated],
  );

  const view: ViewProps = { desk, dispatch, printed: (built?.printed.length ?? 0) > 0, seeThrough, setSeeThrough, current, setCurrent, full: touch || filled ? full : null };
  const first = useMemo(() => (scene === null ? null : (holdsOf(scene)[0] ?? null)), [scene]);
  const layer = useMemo(
    () => (scene === null || flows === null ? null : <CurrentLayer flows={flows} frame={frame} numbers={numbers} onRead={onRead} scene={scene} />),
    [flows, onRead, scene],
  );
  const marker = <TurnMarker small={phone || size.height < LOW_PX} turn={turn} />;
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
      className={`orbe-viewer overflow-hidden ${filled ? FULL_BOX : "relative h-full w-full"}`}
      data-testid="viewer"
      data-surface={surface}
      data-theme={on.theme}
      ref={setBox}
      style={{ touchAction: scrolls ? "pan-y" : "none", background: "var(--stage)", "--stage": on.back } as CSSProperties}
    >
      <ShowError>
        <Picture
          built={built}
          claim={claim}
          current={layer}
          on={on}
          first={first}
          frame={frame}
          framing={framing}
          free={covered ? NO_ROOMS : free}
          hover={hover}
          landed={landed}
          ledPeak={ledPeak}
          marked={live && !desk.sceneOnly}
          marks={marks}
          onBuilt={onBuilt}
          onCreated={created}
          onPick={onPick}
          outlines={!desk.sceneOnly}
          pageScroll={scrolls}
          refits={page !== undefined}
          pointed={pointed}
          pointedMark={pointedMark}
          probes={probes}
          probing={probing}
          scene={scene}
          screens={screens}
          seeThrough={seeThrough}
          selected={desk.selected}
          send={act}
          turn={turn}
          used={used}
          warned={warned}
          warnedMark={warnedMark}
        />
      </ShowError>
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
      {flows === null ? null : <CurrentNumbers nodes={numbers} />}
      {closed === null ? <TestedStatus tested={tested} /> : null}
      {closed === null && box !== null && scene !== null && live ? (
        <DeskLayer
          desk={desk}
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
          act={act}
          frame={frame}
          seen={gave}
          pointed={pointed}
          setPointed={setPointed}
          stage={box}
          tested={tested}
          surface={surface}
          toast={toast}
          touch={touch}
          turn={marker}
          source={source}
          flows={flows}
          waiting={waiting}
          unread={unread}
          view={view}
        />
      ) : closed === null ? (
        <Overlay
          bar={
            <Bar>
              <MoreMenu live={false} probing={probing} size={size} setProbing={setProbing} touch={touch} view={view} />
            </Bar>
          }
          onFree={setFree}
          phone={phone}
          size={size}
          toast={toast}
          turn={marker}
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
      <HoverLabel box={box} flows={flows} read={read} hover={hover} probes={probes} probing={probing} scene={scene} source={source} />
    </div>
  );
}
