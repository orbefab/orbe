// The words and buttons of the Build view, what it says when there are no steps to show, and the
// note that hands the finished build over.

import { ArrowLeft, ArrowRight, Check, Copy, ListChecks, Pause, Play, RotateCcw, X } from "lucide-react";
import { type ReactNode, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { PANEL } from "../play-bar";
import type { Rect } from "../view-fit";
import { builtAlready, type Guide, type GuideEnd as End, type GuideStep, type GuideWire } from "./guide";
import type { GuideNow } from "./use-guide";

const DRAWN = "h-2 self-start rounded-full shadow-[0_0_0_1.5px_rgb(255_255_255/0.4)]";

const Hole = ({ on, say }: End) => (
  <span className="whitespace-nowrap">
    {on === undefined ? null : `${on} `}
    <b className="font-bold">{say}</b>
  </span>
);

/** A wire as a short piece of itself, its colour in a word and its two holes. */
function Wires({ wires, small }: { wires: readonly GuideWire[]; small: boolean }) {
  return (
    <ul className={`m-0 grid list-none gap-1.5 p-0 ${small ? "text-base" : "text-[1.1875rem]"}`}>
      {wires.map(({ between, colour, called, ends }) => (
        <li className={`grid items-baseline gap-2.5 ${small ? "grid-cols-[1.5rem_3.75rem_1fr]" : "grid-cols-[2rem_4.25rem_1fr]"}`} key={between.join()}>
          <i aria-hidden="true" className={`${DRAWN} ${small ? "mt-2" : "mt-2.5"}`} style={{ background: colour }} />
          <span className="text-orbe-muted">{called}</span>
          <span>
            <Hole {...ends[0]} /> <span className="text-orbe-muted">to</span> <Hole {...ends[1]} />
          </span>
        </li>
      ))}
    </ul>
  );
}

const LINK = "underline decoration-orbe-accent underline-offset-[3px]";
const Look = ({ children }: { children: ReactNode }) => <p className="m-0 border-orbe-accent border-l-[3px] pl-3 text-pretty">{children}</p>;

function Program({ program }: { program: NonNullable<GuideStep["program"]> }) {
  const { file, source, board, library, older } = program;
  return (
    <>
      <p className="m-0 text-pretty">
        Open <b>{file}</b> in the Arduino IDE.
        {library === undefined ? null : (
          <>
            {" "}
            Add the library <b>{library}</b>.
          </>
        )}{" "}
        Pick the board <b>{board}</b> and upload.
      </p>
      {older === undefined ? null : (
        <Look>
          If the upload fails, pick the processor <b>{older}</b> and try again.
        </Look>
      )}
      <a className={`${QUIET} w-fit no-underline`} download={file} href={`data:text/plain;charset=utf-8,${encodeURIComponent(source)}`}>
        Save {file}
      </a>
    </>
  );
}

const TITLE = "m-0 text-balance font-bold leading-[1.1] tracking-[-0.015em] text-[1.75rem] @3xl:text-[2.25rem]";
const TITLE_SMALL = "m-0 text-balance font-bold text-xl leading-tight tracking-[-0.015em]";

function Words({ step, small }: { step: GuideStep; small: boolean }) {
  return (
    <>
      <h2 className={small ? TITLE_SMALL : TITLE}>{step.title}</h2>
      {step.wires.length === 0 ? null : <Wires small={small} wires={step.wires} />}
      {step.text === undefined ? null : <p className="m-0 text-pretty">{step.text}</p>}
      {step.program === undefined ? null : <Program program={step.program} />}
      {step.look === undefined ? null : <Look>{step.look}</Look>}
    </>
  );
}

function Cover({ guide, small }: { guide: Guide; small: boolean }) {
  return (
    <>
      <h2 className={`m-0 text-balance font-bold leading-[1.08] tracking-[-0.015em] ${small ? "text-xl" : "text-[2rem] @3xl:text-[2.5rem]"}`}>{guide.title}</h2>
      <p className="m-0 text-pretty">{guide.text}</p>
      <h3 className="m-0 mt-2 font-bold text-base">What you need</h3>
      <ul className="m-0 grid list-none p-0">
        {guide.needs.map(({ count, name, note, shop, colours }) => (
          <li className="grid grid-cols-[1.75rem_1fr] border-orbe-line border-t py-2" key={name}>
            <b>{count}</b>
            <div className="min-w-0">
              {name}
              {shop === undefined ? null : (
                <>
                  {" "}
                  <a className={`${LINK} text-[0.9em] text-orbe-muted`} href={shop.url} rel="noreferrer" target="_blank">
                    {shop.seller}
                  </a>
                </>
              )}
              {note === undefined ? null : <small className="block text-[0.85em] text-orbe-muted">{note}</small>}
              {colours === undefined ? null : (
                <span aria-hidden="true" className="mt-2 flex gap-1.5">
                  {colours.map((colour, k) => (
                    <i className={`${DRAWN} w-7`} key={k} style={{ background: colour }} />
                  ))}
                </span>
              )}
            </div>
          </li>
        ))}
      </ul>
    </>
  );
}

const KEY = "inline-flex min-h-11 min-w-11 shrink-0 cursor-pointer items-center justify-center gap-2 whitespace-nowrap rounded-full px-4 font-semibold disabled:cursor-default disabled:opacity-35";
const QUIET = `${KEY} bg-orbe-field text-orbe-fg hover:bg-orbe-lift`;
const LOUD = `${KEY} bg-orbe-accent text-black hover:brightness-110`;
const ICON = "size-[1.125rem] shrink-0";

function Keys({ now, small }: { now: GuideNow; small: boolean }) {
  const { guide, step, kept, done, playing, played, plays, go, again, toggle } = now;
  if (step === 0) {
    const on = kept > 0 && !done;
    return (
      <>
        {on ? (
          <button className={`${QUIET} flex-1`} data-testid="guide-again" onClick={again} type="button">
            Start over
          </button>
        ) : null}
        <button className={`${LOUD} flex-1`} data-testid="guide-next" key="next" onClick={() => (on ? go(kept) : again())} type="button">
          {on ? `Back to step ${kept}` : done ? "Build it again" : "Start"}
          <ArrowRight aria-hidden="true" className={ICON} />
        </button>
      </>
    );
  }
  const Icon = playing ? Pause : played ? RotateCcw : Play;
  const name = playing ? "Pause" : played ? "Again" : "Play";
  return (
    <>
      <button aria-label="Back" className={`${QUIET} px-0`} data-testid="guide-back" onClick={() => go(step - 1)} type="button">
        <ArrowLeft aria-hidden="true" className={ICON} />
      </button>
      {plays ? (
        <button aria-label={name} className={small ? `${QUIET} px-0` : `${QUIET} flex-1`} data-testid="guide-play" onClick={toggle} type="button">
          <Icon aria-hidden="true" className={`${ICON} ${played && !playing ? "" : "fill-current"}`} />
          {small ? null : name}
        </button>
      ) : null}
      <button className={`${played || !plays ? LOUD : QUIET} flex-[1.4]`} data-testid="guide-next" key="next" onClick={() => go(step + 1)} type="button">
        {step === guide.steps.length ? "Try it" : "Next"}
        <ArrowRight aria-hidden="true" className={ICON} />
      </button>
    </>
  );
}

/** One piece for each step, filled up to this one. */
function Bar({ now }: { now: GuideNow }) {
  const { guide, step, go, filling } = now;
  return (
    <nav aria-label="Steps" className="flex gap-1">
      {guide.steps.map(({ title }, k) => (
        <button
          aria-current={step === k + 1 ? "step" : undefined}
          aria-label={`Step ${k + 1}: ${title}`}
          className="flex-1 cursor-pointer py-2.5"
          data-testid="guide-piece"
          key={title}
          onClick={() => go(k + 1)}
          title={title}
          type="button"
        >
          <span className="block h-1 overflow-hidden rounded-full bg-orbe-lift">
            {/* Filled by hand as the step plays, so a picture redraws nothing else. */}
            <i
              className="block h-full origin-left rounded-full bg-orbe-fg"
              key={step === k + 1 ? "now" : "still"}
              ref={(node) => {
                if (step === k + 1 && node !== null) filling.current = node;
              }}
              style={{ transform: `scaleX(${k + 1 < step ? 1 : 0})` }}
            />
          </span>
        </button>
      ))}
    </nav>
  );
}

const where = ({ guide, step }: GuideNow) => (step === 0 ? "" : `Step ${step} of ${guide.steps.length}`);

/** Reads the step out as it changes. */
const Said = ({ now }: { now: GuideNow }) => (
  <p aria-live="polite" className="sr-only">
    {now.step === 0 ? now.guide.title : `${where(now)}. ${now.guide.steps[now.step - 1]?.title ?? ""}`}
  </p>
);

const LIGHT = "pointer-events-auto inline-flex min-h-9 cursor-pointer items-center gap-1.5 rounded-full px-2.5 font-semibold text-orbe-muted text-sm hover:bg-orbe-field hover:text-orbe-fg";

/** Which step it is, in the row with the views, and the way to the list of parts or to the start. */
export function GuideWhere({ now, phone }: { now: GuideNow; phone: boolean }) {
  if (now.step === 0) return null;
  return (
    <>
      <p className="m-0 whitespace-nowrap font-semibold text-orbe-muted text-sm" data-testid="guide-where">
        {phone ? `${now.step} of ${now.guide.steps.length}` : where(now)}
      </p>
      {now.done ? (
        <button className={LIGHT} data-testid="guide-restart" onClick={now.again} title="Start over" type="button">
          <RotateCcw aria-hidden="true" className="size-4" />
          <span className={phone ? "sr-only" : ""}>Start over</span>
        </button>
      ) : (
        <button className={LIGHT} data-testid="guide-parts" onClick={() => now.go(0)} title="What you need" type="button">
          <ListChecks aria-hidden="true" className="size-4" />
          <span className={phone ? "sr-only" : ""}>What you need</span>
        </button>
      )}
    </>
  );
}

/** A line for the person's agent, and a button that copies it. */
function ForAgent({ text }: { text: string }) {
  const [copied, setCopied] = useState(false);
  const copy = () => {
    navigator.clipboard?.writeText(text).then(
      () => {
        setCopied(true);
        window.setTimeout(() => setCopied(false), 1600);
      },
      () => {},
    );
  };
  return (
    <button className="group flex w-fit max-w-full items-center gap-3 rounded-orbe-bar bg-orbe-field py-2.5 pr-3 pl-4 text-left font-semibold hover:bg-orbe-lift" data-testid="for-agent" onClick={copy} type="button">
      <span className="min-w-0">{text}</span>
      <span className="flex shrink-0 items-center gap-1.5 text-orbe-muted text-sm group-hover:text-orbe-fg">
        {copied ? <Check aria-hidden="true" className="size-4" /> : <Copy aria-hidden="true" className="size-4" />}
        <span aria-live="polite">{copied ? "Copied" : "Copy"}</span>
      </span>
    </button>
  );
}

/** From this width the words stand beside the picture, or from a lower one when it is wider than tall. */
const beside = ({ width, height }: { width: number; height: number }) => width >= 760 || (width >= 520 && width > height * 1.25);
type Box = { readonly width: number; readonly height: number };

/** The Build view: the row and the steps on top, the words below the picture or beside it. The room
 * it leaves for the picture goes to the camera. */
function Frame({ size, inset, bar, words, keys, over, tall, onRoom, turn }: { size: Box; inset: number; bar: ReactNode; words: ReactNode; keys: ReactNode; over: ReactNode; tall: boolean; onRoom: (room: readonly Rect[]) => void; turn: unknown }) {
  const picture = useRef<HTMLDivElement>(null);
  const text = useRef<HTMLDivElement>(null);
  const side = beside(size);
  const small = size.height < 520 || size.width < 350;
  const shown = useRef("");
  const measure = useCallback(() => {
    const node = picture.current;
    const box = node?.offsetParent?.getBoundingClientRect();
    if (node === null || box === undefined) return;
    const at = node.getBoundingClientRect();
    const room = { x: Math.round(at.left - box.left), y: Math.round(at.top - box.top), width: Math.round(at.width), height: Math.round(at.height) };
    const key = JSON.stringify(room);
    if (key === shown.current) return;
    shown.current = key;
    onRoom([room]);
  }, [onRoom]);
  useLayoutEffect(measure);
  useEffect(() => {
    if (picture.current === null) return;
    const observer = new ResizeObserver(measure);
    observer.observe(picture.current);
    return () => observer.disconnect();
  }, [measure]);
  useEffect(() => {
    text.current?.scrollTo(0, 0);
  }, [turn]);
  const written = <div className={`flex flex-col ${small ? "gap-2 text-[0.9375rem]" : "gap-3 text-[1.0625rem] leading-[1.42]"}`}>{words}</div>;
  const row = keys === null ? null : <div className={`flex shrink-0 gap-2 ${small ? "py-2 text-sm" : "py-3 text-base"}`}>{keys}</div>;
  return (
    <section aria-label="Build" className="@container pointer-events-none absolute inset-0 z-20 flex flex-col font-orbe text-orbe-fg" data-layout={side ? "beside" : "below"} data-testid="guide" style={{ paddingTop: inset }}>
      {/* The floor fades out under the words, which stand on the page's own colour. */}
      {side ? <div aria-hidden="true" className={`absolute inset-y-0 left-0 bg-linear-to-r from-80% from-orbe-ground to-transparent ${small ? "w-[48%]" : "w-[calc(clamp(18rem,34%,26rem)+3rem)]"}`} /> : null}
      <div className={`pointer-events-auto relative z-10 shrink-0 ${side ? "px-5" : "px-3.5"}`}>{bar}</div>
      {side ? (
        <div className="relative flex min-h-0 flex-1">
          <div className={`pointer-events-auto flex min-h-0 flex-col pt-2 ${small ? "w-[42%] pl-4" : "w-[clamp(18rem,34%,26rem)] pl-6"}`}>
            <div className="min-h-0 flex-1 overflow-auto pr-1 pb-2" ref={text}>
              {written}
            </div>
            {row}
          </div>
          <div className="relative min-w-0 flex-1" ref={picture}>
            {over}
          </div>
        </div>
      ) : (
        <>
          <div className="relative min-h-0 flex-1" ref={picture}>
            {over}
          </div>
          <div className="pointer-events-auto flex shrink-0 flex-col bg-orbe-ground pb-[env(safe-area-inset-bottom)] shadow-[0_-0.75rem_0.75rem_-0.25rem_var(--screen)]" style={{ maxHeight: tall ? "62%" : "54%", minHeight: "30%" }}>
            <div className="min-h-0 flex-1 overflow-auto overscroll-contain px-4 pt-1 pb-1" ref={text}>
              {written}
            </div>
            <div className="px-3.5">{row}</div>
          </div>
        </>
      )}
    </section>
  );
}

const small = (size: Box) => size.height < 520 || size.width < 350;

export function GuideWhole({ now, size, inset, held, hint, onRoom }: { now: GuideNow; size: Box; inset: number; /** What the agent changed meanwhile. */ held: ReactNode; hint: string | null; onRoom: (room: readonly Rect[]) => void }) {
  const step = now.guide.steps[now.step - 1];
  const tight = small(size);
  return (
    <Frame
      bar={<Bar now={now} />}
      inset={inset}
      keys={<Keys now={now} small={tight} />}
      onRoom={onRoom}
      over={
        hint !== null ? (
          <p className="absolute inset-x-0 bottom-3 mx-auto my-0 w-max max-w-full rounded-full bg-orbe-fg px-4 py-2 font-semibold text-orbe-ground text-sm">{hint}</p>
        ) : now.turned ? (
          // Only a turned view has something to turn back.
          <button className={`${QUIET} pointer-events-auto absolute right-3 bottom-2 min-h-9 text-sm`} data-testid="guide-straight" onClick={now.straight} type="button">
            Turn it back
          </button>
        ) : null
      }
      size={size}
      tall={step === undefined}
      turn={now.step}
      words={
        <>
          <Said now={now} />
          {held}
          {step === undefined ? <Cover guide={now.guide} small={tight} /> : <Words small={tight} step={step} />}
          {step !== undefined && builtAlready(step, now.has) ? <Look>You built this already. Check it and go on.</Look> : null}
        </>
      }
    />
  );
}

/** Build with no steps to show: none yet, or steps for a circuit that has changed since. */
export function BuildWaits({ old, at, size, inset, onRoom }: { old: boolean; /** The step the person was on. */ at: number; size: Box; inset: number; onRoom: (room: readonly Rect[]) => void }) {
  return (
    <Frame
      bar={null}
      inset={inset}
      keys={null}
      onRoom={onRoom}
      over={null}
      size={size}
      tall={false}
      turn={old}
      words={
        <div className="contents" data-testid={old ? "build-old" : "build-none"}>
          <h2 className={small(size) ? TITLE_SMALL : TITLE}>{old ? "The circuit changed" : "No steps yet"}</h2>
          <p className="m-0 text-pretty">
            {old
              ? `The steps were written before that and no longer fit, so they are not shown.${at > 0 ? ` You were on step ${at}.` : ""} Ask your agent for new ones.`
              : "Your agent writes the building steps once the circuit works. Ask for them:"}
          </p>
          <ForAgent text={old ? "The circuit changed. Update the building steps to match it." : "Write the building steps for this circuit."} />
        </div>
      }
    />
  );
}

/** What waits for a person in the middle of building: a circuit the agent changed, maybe with steps. */
export function Held({ words, act, press }: { words: string; act: string; press: () => void }) {
  return (
    <div className="flex flex-wrap items-center gap-x-3 gap-y-2 rounded-orbe-bar bg-orbe-field p-3 text-[0.9375rem] leading-snug" data-testid="held" role="status">
      <p className="m-0 min-w-48 flex-1 text-pretty">
        <i aria-hidden="true" className="mr-2 inline-block size-2 rounded-full bg-orbe-warn" />
        {words}
      </p>
      <button className="min-h-9 shrink-0 rounded-full bg-orbe-lift px-3.5 font-semibold text-sm hover:brightness-125" data-testid="held-take" onClick={press} type="button">
        {act}
      </button>
    </div>
  );
}
