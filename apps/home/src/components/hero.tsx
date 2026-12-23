import { cn, FOCUS } from "@orbe/brand/classes";
import { Picture } from "@orbe/brand/picture";
import { Hand } from "lucide-react";
import { type CSSProperties, useEffect, useRef, useState } from "react";
import { useOnScreen } from "../hooks/use-on-screen";
import { useTheremin } from "../hooks/use-theremin";
import { useTone } from "../hooks/use-tone";
import { blockPage, HERO } from "../lib/orbe";
import { handAt, READINGS, TALL, type View, WIDE } from "../lib/theremin";
import { PillLink } from "./controls";
import { Words } from "./section";
import { LightStrip } from "./theremin-picture";

/** On wide screens everything sits where it does on a screen 1280 wide, in shares of the width. */
export function Hero() {
  const section = useRef<HTMLElement>(null);
  const stage = useRef<HTMLDivElement>(null);
  const { nearness, index, reading, touched, handProps } = useTheremin(stage);
  const tone = useTone(reading.hz, useOnScreen(section));
  const note = reading.hz > 0 ? `${reading.hz} Hz` : "Quiet";
  const tall = handAt(TALL, nearness);
  const wide = handAt(WIDE, nearness);

  return (
    <section className="@container relative mx-auto max-w-[1280px]" ref={section}>
      <div className="pt-[126px] max-sm:pb-5 sm:pt-[88px] lg:pt-0 lg:relative lg:aspect-[1280/830]">
        <div className="relative z-10 px-5 lg:absolute lg:top-[8.44cqw] lg:left-12 lg:w-[62.5cqw] lg:px-0">
          <h1 className="font-[650] text-[42px] leading-[1.02] tracking-[-0.04em] max-[374px]:text-[38px] sm:text-[52px] lg:text-[5cqw]">
            {HERO.title}
          </h1>
        </div>
        <div className="relative z-10 mt-6 px-5 lg:absolute lg:bottom-[6.5cqw] lg:left-12 lg:mt-0 lg:w-[33.6cqw] lg:px-0">
          <p className="text-[16.5px] text-muted-foreground sm:max-w-[36rem] lg:text-[clamp(16px,1.445cqw,18.5px)]">
            <Words>{HERO.lead}</Words>
          </p>
          <div className="mt-4 flex gap-3 max-sm:flex-wrap lg:mt-6">
            <PillLink href="#start" look="solid">
              {HERO.start}
            </PillLink>
            <PillLink href="#play" look="line">
              {HERO.more}
            </PillLink>
          </div>
          <a className={cn("mt-4 inline-block rounded font-semibold text-[15px] underline underline-offset-4 lg:text-base", FOCUS)} href={blockPage(HERO.block)}>
            {HERO.play}
          </a>
        </div>
        <div className="relative z-10 mt-5 flex items-center gap-3 px-5 text-[15px] text-muted-foreground lg:absolute lg:top-[9.7cqw] lg:right-12 lg:mt-0 lg:block lg:px-0 lg:text-right lg:text-base">
          <span className="block min-w-[104px] font-[650] text-[30px] text-foreground tabular-nums leading-[1.05] tracking-[-0.04em] lg:text-[46px]">
            {note}
          </span>
          <span className="block lg:mt-0.5">hand at {reading.cm} cm</span>
          <button
            className={cn(
              "cursor-pointer rounded-full px-[15px] py-1.5 font-semibold text-[14.5px] text-foreground shadow-[inset_0_0_0_1.5px_currentColor] hover:bg-foreground/8 max-lg:ml-auto lg:mt-2.5",
              FOCUS,
            )}
            data-js
            onClick={tone.toggle}
            type="button"
          >
            {tone.on ? "Sound off" : "Sound on"}
          </button>
        </div>
        <div
          className="relative aspect-[860/882] max-sm:-mx-5 sm:max-lg:-mt-[9vw] sm:aspect-[1160/779] lg:absolute lg:top-[5.156cqw] lg:left-[7.5cqw] lg:w-[90.625cqw]"
          ref={stage}
        >
          <HeroPicture className="sm:hidden" index={index} nearness={nearness} view={TALL} />
          <HeroPicture className="max-sm:hidden" index={index} nearness={nearness} view={WIDE} />
          <div
            aria-label={HERO.hand}
            aria-valuemax={READINGS[0].cm}
            aria-valuemin={READINGS[7].cm}
            aria-valuenow={reading.cm}
            aria-valuetext={`${reading.cm} cm, ${note}`}
            className={cn(
              "absolute top-(--tall-y) left-(--tall-x) z-10 flex size-[54px] -translate-1/2 cursor-grab touch-none select-none items-center justify-center rounded-full bg-brand text-white shadow-[0_10px_28px_rgba(232,93,4,0.4)] active:cursor-grabbing sm:top-(--wide-y) sm:left-(--wide-x) lg:size-16",
              "before:absolute before:-inset-[7px] before:rounded-full before:border-2 before:border-brand before:opacity-0",
              !touched && "before:animate-ripple",
              FOCUS,
            )}
            data-js
            role="slider"
            style={
              {
                "--tall-x": `${tall.x}%`,
                "--tall-y": `${tall.y}%`,
                "--wide-x": `${wide.x}%`,
                "--wide-y": `${wide.y}%`,
              } as CSSProperties
            }
            tabIndex={0}
            {...handProps}
          >
            <Hand aria-hidden="true" className="size-[27px] lg:size-8" strokeWidth={1.8} />
            <span
              className={cn(
                "pointer-events-none absolute top-[60px] left-1/2 -translate-x-1/2 max-sm:-translate-x-[58%] whitespace-nowrap rounded-full bg-primary px-[13px] py-[5px] font-semibold text-[13px] text-primary-foreground transition-opacity duration-300 lg:top-[73px] lg:text-[14.5px]",
                touched && "opacity-0",
              )}
            >
              {HERO.drag}
            </span>
          </div>
        </div>
      </div>
    </section>
  );
}

/** The page's theme shows one picture and hides the other. A hidden lazy picture does not load. */
const THEMES = [
  { theme: "dark", shown: "hidden dark:block" },
  { theme: "light", shown: "dark:hidden" },
] as const;

/** Fades into the page where the picture ends. */
const MASK = {
  tall: "[mask-image:linear-gradient(transparent,#000_12%,#000_88%,transparent)]",
  wide: "[mask-composite:intersect] [mask-image:linear-gradient(#000_94%,transparent),linear-gradient(270deg,transparent,#000_12%)]",
};

function files(view: View, part: string) {
  const path = `/home/theremin-${view.id}${part}`;
  return view.widths
    ? {
        src: `${path}-${view.widths[0]}.webp`,
        srcSet: view.widths.map((width) => `${path}-${width}.webp ${width}w`).join(", "),
        sizes: view.sizes,
      }
    : { src: `${path}.webp` };
}

function HeroPicture({
  className,
  index,
  nearness,
  view,
}: {
  className: string;
  index: number;
  nearness: number;
  view: View;
}) {
  // The lights wait until the page is up, so the picture comes first.
  const [ready, setReady] = useState(false);
  useEffect(() => setReady(true), []);
  const hand = handAt(view, nearness);
  const silent = READINGS.length - view.lights.frames;

  return (
    <div className={cn("absolute inset-0", className)}>
      <div className={cn("absolute inset-0", MASK[view.id])}>
        {THEMES.map(({ theme, shown }) => (
          <div className={shown} key={theme}>
            <Picture
              {...files(view, `-${theme}`)}
              alt={HERO.picture}
              className="absolute inset-0 size-full"
              draggable={false}
              fetchPriority="high"
              height={view.height}
              width={view.width}
            />
            {ready ? (
              <LightStrip
                {...files(view, `-ring-${theme}`)}
                frame={index < silent ? null : index - silent}
                lights={view.lights}
              />
            ) : null}
          </div>
        ))}
      </div>
      <svg aria-hidden="true" className="pointer-events-none absolute inset-0 size-full" data-js>
        <line
          className="stroke-3 stroke-brand"
          strokeDasharray="1 11"
          strokeLinecap="round"
          x1={`${view.sensor.x}%`}
          x2={`${hand.x}%`}
          y1={`${view.sensor.y}%`}
          y2={`${hand.y}%`}
        />
      </svg>
    </div>
  );
}
