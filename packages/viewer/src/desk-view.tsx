// The bars around the view: the chips that open cards, the view bar, and the camera pad that
// folds into it.

import { Toggle } from "@ui-sdk/react/toggle";
import { Toolbar, ToolbarButton } from "@ui-sdk/react/toolbar";
import type { ReactNode } from "react";
import { Badge } from "./cards";
import type { CameraMode } from "./camera-frame";
import type { CameraPad } from "./camera-rig";
import { type CardId, CARDS, CHIPS, type Desk, type DeskAction, pressed } from "./desk";
import { useRepeat } from "./hooks";

/** The bar every overlay shares. */
export const BAR = "pointer-events-auto rounded-md border border-orbe-line bg-orbe-panel text-orbe-fg shadow-[0_4px_16px_rgba(0,0,0,0.25)] backdrop-blur-sm";

/** One chip per card a chip opens, pressed while its card shows open, with what arrived while it
 * was out of sight. `folds` are the cards the stage folds to their titles. The row scrolls
 * sideways when it is wider than its room. On a phone held upright the chips are narrower,
 * so the usual three show whole beside the view bar. */
export function ChipRow({
  desk,
  dispatch,
  phone,
  folds,
  networked,
  settable,
  unread,
}: {
  desk: Desk;
  dispatch: (action: DeskAction) => void;
  phone: boolean;
  folds: ReadonlySet<CardId>;
  /** The session has sent a network line. Until then the Network chip stays out of the row,
   * unless its card is open or folded. */
  networked: boolean;
  /** The scene has something to set. Without it there is no Inputs chip. */
  settable: boolean;
  unread: Readonly<Partial<Record<CardId, number>>>;
}) {
  return (
    <div
      aria-label="Panels"
      className="pointer-events-auto flex min-w-0 gap-1.5 overflow-x-auto overscroll-x-contain [scrollbar-width:none] [&::-webkit-scrollbar]:hidden @max-[360px]:gap-1"
      data-testid="chips"
      role="toolbar"
      style={{ touchAction: "pan-x" }}
    >
      {CHIPS.map((card) => {
        const on = pressed(desk, card, phone, folds);
        if (card === "network" && !networked && desk.cards.network === "closed") return null;
        if (card === "inputs" && !settable) return null;
        return (
          <button
            aria-pressed={on}
            className={`flex h-8 shrink-0 items-center rounded-full border px-3 text-[12px] shadow-[0_2px_8px_rgba(0,0,0,0.2)] backdrop-blur-sm @max-[360px]:px-1.5 @max-[360px]:text-[11px] ${
              on ? "border-orbe-accent/70 bg-orbe-accent/15 text-orbe-fg" : "border-orbe-line bg-orbe-panel text-orbe-muted hover:text-orbe-fg"
            }`}
            data-testid={`chip-${card}`}
            key={card}
            onClick={() => dispatch({ type: "chip", card, phone, folds })}
            type="button"
          >
            {CARDS[card].title}
            {on ? null : <Badge count={unread[card] ?? 0} />}
          </button>
        );
      })}
    </div>
  );
}

const TOOL = "grid h-8 min-w-8 place-items-center rounded px-2 text-[12px] text-orbe-muted hover:bg-orbe-field hover:text-orbe-fg data-[pressed]:bg-orbe-field data-[pressed]:text-orbe-fg aria-pressed:bg-orbe-field aria-pressed:text-orbe-fg";

/** Top or 3D, frame, the camera pad, printed parts see-through or solid, and scene only.
 * Scene only keeps only this bar. */
export function ViewBar({
  mode,
  setMode,
  pad,
  desk,
  dispatch,
  printed,
  seeThrough,
  setSeeThrough,
  sceneOnlyOnly,
}: {
  mode: CameraMode;
  setMode: (mode: CameraMode) => void;
  pad: CameraPad;
  desk: Desk;
  dispatch: (action: DeskAction) => void;
  /** The scene draws a printed part, such as a case, so the bar offers to draw it solid. */
  printed: boolean;
  seeThrough: boolean;
  setSeeThrough: (on: boolean) => void;
  /** The pad and the panels need a live session; a still scene shows the camera's own buttons. */
  sceneOnlyOnly: boolean;
}) {
  return (
    <Toolbar aria-label="View" className={`${BAR} flex items-center gap-0.5 p-0.5 @max-[360px]:gap-0`} data-testid="view-bar">
      <Toggle aria-label="Top view (T)" className={TOOL} onPressedChange={(on) => setMode(on ? "top" : "tilted")} pressed={mode === "top"} title="Top view (T)">
        {mode === "top" ? "Top" : "3D"}
      </Toggle>
      <ToolbarButton aria-label="Frame the scene (F)" className={TOOL} onClick={() => pad.reframe()} title="Frame the scene (F)">
        ⌂
      </ToolbarButton>
      <Toggle aria-label="Camera pad" className={TOOL} onPressedChange={(open) => dispatch({ type: "pad", open })} pressed={desk.pad} title="Camera pad">
        ✥
      </Toggle>
      {printed ? (
        <Toggle
          aria-label="See-through printed parts"
          className={TOOL}
          data-testid="see-through"
          onPressedChange={setSeeThrough}
          pressed={seeThrough}
          title="See-through printed parts"
        >
          {seeThrough ? "See-through" : "Solid"}
        </Toggle>
      ) : null}
      {sceneOnlyOnly ? null : (
        <Toggle
          aria-label="Scene only (H)"
          className={TOOL}
          data-testid="scene-only"
          onPressedChange={(on) => dispatch({ type: "sceneOnly", on })}
          pressed={desk.sceneOnly}
          title="Scene only (H)"
        >
          {desk.sceneOnly ? "Show panels" : "Hide"}
        </Toggle>
      )}
    </Toolbar>
  );
}

/** A pad button that moves the view while it is held. */
function Hold({ label, act, children, className = "" }: { label: string; act: () => void; children: ReactNode; className?: string }) {
  const hold = useRepeat(act, undefined, 33);
  return (
    <button
      aria-label={label}
      className={`grid h-11 w-11 select-none place-items-center rounded-md border border-orbe-line bg-orbe-field text-[16px] text-orbe-fg active:bg-orbe-accent/25 ${className}`}
      style={{ touchAction: "none" }}
      title={label}
      type="button"
      {...hold}
    >
      {children}
    </button>
  );
}

/** A filled triangle pointing `to`. Drawn, since a font may show the left and right triangle
 * characters as colour emoji. */
function Arrow({ to }: { to: "up" | "down" | "left" | "right" }) {
  const turn = { up: 0, right: 90, down: 180, left: 270 }[to];
  return (
    <svg aria-hidden="true" height="12" style={{ transform: `rotate(${turn}deg)` }} viewBox="0 0 12 12" width="12">
      <path d="M6 1.5 11 10.5H1Z" fill="currentColor" />
    </svg>
  );
}

const TURN = 0.045;
const MOVE = 0.02;
const ZOOM = 1.04;

/** Large buttons that orbit, pan and zoom the view, for a finger or a person with no wheel. */
export function CameraPadView({ pad, top }: { pad: CameraPad; top: boolean }) {
  return (
    <div aria-label="Camera pad" className={`${BAR} grid grid-cols-[repeat(3,2.75rem)_0.25rem_2.75rem] gap-1 p-1.5`} data-testid="camera-pad" role="group">
      <span />
      <Hold act={() => pad.orbit(0, TURN)} label={top ? "Move up" : "Orbit up"}>
        <Arrow to="up" />
      </Hold>
      <span />
      <span />
      <Hold act={() => pad.zoom(ZOOM)} label="Zoom in">
        +
      </Hold>
      <Hold act={() => pad.orbit(TURN, 0)} label={top ? "Move left" : "Orbit left"}>
        <Arrow to="left" />
      </Hold>
      <Hold act={() => pad.reframe()} label="Frame the scene">
        ⌂
      </Hold>
      <Hold act={() => pad.orbit(-TURN, 0)} label={top ? "Move right" : "Orbit right"}>
        <Arrow to="right" />
      </Hold>
      <span />
      <Hold act={() => pad.zoom(1 / ZOOM)} label="Zoom out">
        −
      </Hold>
      <Hold act={() => pad.pan(MOVE, 0)} className="text-[12px]" label="Pan left">
        ⇠
      </Hold>
      <Hold act={() => pad.orbit(0, -TURN)} label={top ? "Move down" : "Orbit down"}>
        <Arrow to="down" />
      </Hold>
      <Hold act={() => pad.pan(-MOVE, 0)} className="text-[12px]" label="Pan right">
        ⇢
      </Hold>
      <span />
      <span />
    </div>
  );
}
