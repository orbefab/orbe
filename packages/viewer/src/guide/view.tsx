// The build guide's words and buttons, over the whole view or in a card of it.

import { ArrowLeft, ArrowRight, ExternalLink, Hammer, Pause, Play, RotateCcw, Smartphone, X } from "lucide-react";
import { type ReactNode, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { PANEL } from "../play-bar";
import type { Rect } from "../view-fit";
import type { Guide, GuideEnd as End, GuideStep, GuideWire } from "./guide";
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

function Keys({ now, save, small, last = "Try it here" }: { last?: string; now: GuideNow; save: (() => void) | undefined; small: boolean }) {
  const { guide, step, playing, played, plays, go, toggle } = now;
  if (step === 0) {
    return (
      <>
        {save === undefined ? null : (
          <button className={`${QUIET} flex-1`} data-testid="guide-save" onClick={save} type="button">
            <Smartphone aria-hidden="true" className={ICON} />
            For your phone
          </button>
        )}
        <button className={`${LOUD} flex-1`} data-testid="guide-next" key="next" onClick={() => go(1)} type="button">
          Start
          <ArrowRight aria-hidden="true" className={ICON} />
        </button>
      </>
    );
  }
  const Icon = playing ? Pause : played ? RotateCcw : Play;
  const name = playing ? "Pause" : played ? "Again" : "Play";
  return (
    <>
      <button aria-label="Back" className={now.atEnd ? QUIET : `${QUIET} px-0`} data-testid="guide-back" onClick={() => go(step - 1)} type="button">
        <ArrowLeft aria-hidden="true" className={ICON} />
        {now.atEnd ? "Back to the steps" : null}
      </button>
      {plays ? (
        <button aria-label={name} className={small ? `${QUIET} px-0` : `${QUIET} flex-1`} data-testid="guide-play" onClick={toggle} type="button">
          <Icon aria-hidden="true" className={`${ICON} ${played && !playing ? "" : "fill-current"}`} />
          {small ? null : name}
        </button>
      ) : null}
      {now.atEnd ? null : <button className={`${played || !plays ? LOUD : QUIET} flex-[1.4]`} data-testid="guide-next" key="next" onClick={() => go(step + 1)} type="button">
        {step === guide.steps.length ? last : "Next"}
        <ArrowRight aria-hidden="true" className={ICON} />
      </button>}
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

const where = ({ guide, step, atEnd }: GuideNow) => (step === 0 || atEnd ? "" : `Step ${step} of ${guide.steps.length}`);

/** Reads the step out as it changes. */
const Said = ({ now }: { now: GuideNow }) => (
  <p aria-live="polite" className="sr-only">
    {now.step === 0 ? now.guide.title : `${where(now)}. ${now.guide.steps[now.step - 1]?.title ?? ""}`}
  </p>
);

/** What opens the guide. */
export function GuideButton({ now }: { now: GuideNow }) {
  return (
    <button className="pointer-events-auto inline-flex min-h-9 shrink-0 cursor-pointer items-center gap-1.5 rounded-full bg-orbe-accent px-3.5 font-orbe font-semibold text-black text-sm hover:brightness-110" data-testid="guide-open" onClick={now.start} type="button">
      <Hammer aria-hidden="true" className="size-4" />
      Build it
      {now.kept === 0 ? null : <span className="font-medium">· step {now.kept}</span>}
    </button>
  );
}

/** The way to a page of its own. */
export function GuidePage({ href, saves }: { href: string; saves: boolean }) {
  return (
    <div className="pointer-events-auto flex items-center gap-1.5 font-orbe font-semibold text-sm">
      <a className="inline-flex min-h-9 items-center gap-1.5 rounded-full bg-orbe-accent px-3.5 text-black no-underline hover:brightness-110" data-testid="guide-page" href={href} rel="noreferrer" target="_blank">
        <Hammer aria-hidden="true" className="size-4" />
        Build it
        <ExternalLink aria-hidden="true" className="size-3.5" />
      </a>
      {saves ? <a className="inline-flex min-h-9 items-center gap-1.5 rounded-full bg-orbe-panel px-3.5 text-orbe-fg no-underline shadow-orbe hover:bg-orbe-field" download="build-guide.html" href={href}>
        <Smartphone aria-hidden="true" className="size-4" />
        Save
      </a> : null}
    </div>
  );
}

/** The step in a card of the viewer. */
export function GuideCard({ now, save }: { now: GuideNow; save: (() => void) | undefined }) {
  const step = now.guide.steps[now.step - 1];
  return (
    <div className="flex max-h-full flex-col gap-2.5 px-3.5 pb-3.5" data-testid="guide-card">
      <Said now={now} />
      <Bar now={now} />
      <div className="flex min-h-0 flex-col gap-2.5 overflow-auto text-[0.9375rem]">
        {now.atEnd ? <EndWords guide={now.guide} /> : step === undefined ? <Cover guide={now.guide} small /> : <Words small step={step} />}
      </div>
      <div className="sticky bottom-0 flex gap-2 text-sm">
        {now.atEnd ? (
          <button className={`${QUIET} flex-1`} onClick={() => now.go(now.guide.steps.length)} type="button">
            <ArrowLeft aria-hidden="true" className={ICON} />
            Back to the steps
          </button>
        ) : (
          <Keys now={now} save={save} small />
        )}
      </div>
    </div>
  );
}

function EndWords({ guide: { end }, large = false }: { guide: Guide; large?: boolean }) {
  return (
    <>
      <h2 className={large ? TITLE : TITLE_SMALL}>{end.title}</h2>
      {end.text === undefined ? null : <p className="m-0 text-pretty">{end.text}</p>}
      {end.look === undefined ? null : <Look>{end.look}</Look>}
    </>
  );
}

/** What to do now that it runs, over the viewer's own controls. */
export function GuideDone({ now, paused, start }: { now: GuideNow; paused: boolean; start: () => void }) {
  return (
    <section aria-label="Your build" className={`${PANEL} flex min-h-0 w-[23rem] max-w-full flex-col gap-2 self-center overflow-auto rounded-orbe-card p-4 text-[0.9375rem]`} data-testid="guide-done">
      <EndWords guide={now.guide} />
      <div className="mt-1.5 flex flex-wrap gap-2 text-sm">
        <button className={`${QUIET} min-h-9`} onClick={() => now.go(now.guide.steps.length)} type="button">
          <ArrowLeft aria-hidden="true" className="size-4" />
          Steps
        </button>
        {paused ? (
          <button className={`${LOUD} min-h-9`} data-testid="guide-run" onClick={start} type="button">
            <Play aria-hidden="true" className="size-4 fill-current" />
            Turn it on
          </button>
        ) : null}
        <button className={`${QUIET} ml-auto min-h-9`} data-testid="guide-close" onClick={now.leave} type="button">
          Close
        </button>
      </div>
    </section>
  );
}

/** From this width the words stand beside the picture, or from a lower one when it is wider than tall. */
const beside = ({ width, height }: { width: number; height: number }) => width >= 760 || (width >= 520 && width > height * 1.25);

/** The guide over the whole view: the bar on top, the words below the picture or beside it. */
export function GuideWhole({ now, size, save, onRoom, alone, hint }: { hint: string | null; /** No viewer to leave for. */ alone: boolean; now: GuideNow; size: { readonly width: number; readonly height: number }; save: (() => void) | undefined; onRoom: (room: readonly Rect[]) => void }) {
  const picture = useRef<HTMLDivElement>(null);
  const words = useRef<HTMLDivElement>(null);
  const [keys, setKeys] = useState<HTMLElement | null>(null);
  const side = beside(size);
  const small = size.height < 520 || size.width < 350;
  const step = now.guide.steps[now.step - 1];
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
    words.current?.scrollTo(0, 0);
  }, [now.step]);
  // The keys keep the focus as they change, so Enter goes on from step to step.
  useEffect(() => {
    if (!alone) keys?.querySelector<HTMLElement>("[data-testid=guide-next]")?.focus({ preventScroll: true });
  }, [alone, keys]);

  const top = (
    <header className={`relative z-10 shrink-0 ${side ? "px-5 pt-2" : "px-3.5 pt-1"} ${side && small ? "pt-0" : ""}`}>
      <Bar now={now} />
      <div className="flex min-h-9 items-center justify-between gap-3">
        <p className="m-0 font-semibold text-orbe-muted text-sm" data-testid="guide-where">
          {where(now)}
        </p>
        {alone ? null : <button className="pointer-events-auto -mr-1 inline-flex min-h-9 cursor-pointer items-center gap-1.5 rounded-full px-3 font-semibold text-orbe-muted text-sm hover:bg-orbe-field hover:text-orbe-fg" data-testid="guide-leave" onClick={now.leave} type="button">
          <X aria-hidden="true" className="size-4" />
          Leave
        </button>}
      </div>
    </header>
  );
  const text = (
    <div className={`flex flex-col ${small ? "gap-2 text-[0.9375rem]" : "gap-3 text-[1.0625rem] leading-[1.42]"}`}>
      <Said now={now} />
      {now.atEnd ? <EndWords guide={now.guide} large={!small} /> : step === undefined ? <Cover guide={now.guide} small={small} /> : <Words small={small} step={step} />}
    </div>
  );
  const row = (
    <div className={`flex shrink-0 gap-2 ${small ? "py-2 text-sm" : "py-3 text-base"}`} ref={setKeys}>
      <Keys last={alone ? "See it whole" : "Try it here"} now={now} save={save} small={small} />
    </div>
  );
  // Only a turned view has something to turn back.
  const back = hint !== null ? (
    <p className="absolute inset-x-0 bottom-3 mx-auto my-0 w-max max-w-full rounded-full bg-orbe-fg px-4 py-2 font-semibold text-orbe-ground text-sm">{hint}</p>
  ) : now.turned ? (
    <button className={`${QUIET} pointer-events-auto absolute right-3 bottom-2 min-h-9 text-sm`} data-testid="guide-straight" onClick={now.straight} type="button">
      Turn it back
    </button>
  ) : null;
  return (
    <section aria-label="Build guide" className="@container pointer-events-none absolute inset-0 z-20 flex flex-col font-orbe text-orbe-fg" data-layout={side ? "beside" : "below"} data-testid="guide">
      {/* The floor fades out under the words, which stand on the page's own colour. */}
      {side ? <div aria-hidden="true" className={`absolute inset-y-0 left-0 bg-linear-to-r from-80% from-orbe-ground to-transparent ${small ? "w-[48%]" : "w-[calc(clamp(18rem,34%,26rem)+3rem)]"}`} /> : null}
      <div className="pointer-events-auto relative">{top}</div>
      {side ? (
        <div className="relative flex min-h-0 flex-1">
          <div className={`pointer-events-auto flex min-h-0 flex-col ${small ? "w-[42%] pl-4" : "w-[clamp(18rem,34%,26rem)] pl-6"}`}>
            <div className="min-h-0 flex-1 overflow-auto pr-1 pb-2" ref={words}>
              {text}
            </div>
            {row}
          </div>
          <div className="relative min-w-0 flex-1" ref={picture}>
            {back}
          </div>
        </div>
      ) : (
        <>
          <div className="relative min-h-0 flex-1" ref={picture}>
            {back}
          </div>
          <div className="pointer-events-auto flex shrink-0 flex-col bg-orbe-ground pb-[env(safe-area-inset-bottom)] shadow-[0_-0.75rem_0.75rem_-0.25rem_var(--stage)]" style={{ maxHeight: step === undefined ? "62%" : "54%", minHeight: "30%" }}>
            <div className="min-h-0 flex-1 overflow-auto overscroll-contain px-4 pt-1 pb-1" ref={words}>
              {text}
            </div>
            <div className="px-3.5">{row}</div>
          </div>
        </>
      )}
    </section>
  );
}
