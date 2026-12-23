import { cn, COLUMN, FOCUS } from "@orbe/brand/classes";
import { PARTS } from "@orbe/brand/links";
import { Picture } from "@orbe/brand/picture";
import { useRef, useState } from "react";
import { useOnScreen } from "../hooks/use-on-screen";
import { BOARDS } from "../lib/orbe";
import { PauseButton } from "./controls";
import { Title } from "./section";

export function Boards() {
  return (
    <section className={cn(COLUMN, "pt-[92px] lg:pt-[136px]")}>
      <Title>{BOARDS.title}</Title>
      <ul className="mt-[22px] grid grid-cols-2 gap-3 lg:mt-[34px] lg:grid-cols-4 lg:gap-4">
        {BOARDS.items.map((board) => (
          <li key={board.id}>
            <a
              className={cn(
                "relative block h-[222px] overflow-hidden rounded-3xl bg-card px-3.5 shadow-[inset_0_0_0_1px_var(--border)] hover:shadow-[inset_0_0_0_1.5px_var(--muted-foreground)] sm:max-lg:h-[330px] lg:h-[304px] lg:px-[22px]",
                FOCUS,
              )}
              href={`${PARTS}${board.id}/`}
            >
              <Picture
                alt={board.alt}
                className="-ml-[6%] mt-2 w-[112%] max-w-none sm:max-lg:ml-[5%] sm:max-lg:w-[90%] dark:brightness-120"
                height={360}
                src={`/home/${board.id}.webp`}
                width={480}
              />
              <span className="absolute right-2.5 bottom-3.5 left-[15px] text-[13.5px] text-muted-foreground leading-[1.4] lg:right-4 lg:bottom-5 lg:left-[22px] lg:text-[15px]">
                <b className="block font-semibold text-base text-foreground tracking-[-0.01em] lg:text-lg">
                  {board.name}
                </b>
                {board.about}
              </span>
            </a>
          </li>
        ))}
      </ul>
      <PartsRow />
    </section>
  );
}

/** The parts slide by for as long as the row is on screen. */
function PartsRow() {
  const row = useRef<HTMLDivElement>(null);
  const onScreen = useOnScreen(row);
  const [paused, setPaused] = useState(false);

  return (
    <>
      <div
        className="group -mx-5 mt-3 overflow-hidden [mask-image:linear-gradient(90deg,transparent,#000_9%,#000_91%,transparent)] motion-reduce:overflow-x-auto lg:-mx-12 lg:mt-4"
        ref={row}
      >
        <div
          className="flex w-max animate-parts group-hover:[animation-play-state:paused]!"
          style={{ animationPlayState: onScreen && !paused ? "running" : "paused" }}
        >
          <Parts />
          <Parts again />
        </div>
      </div>
      <div className="mt-[22px] flex items-center justify-center gap-4 text-center text-[17px] text-muted-foreground">
        <p>
          <b className="font-semibold text-foreground">{BOARDS.more}</b>{" "}
          <a className={cn("whitespace-nowrap underline hover:text-foreground", FOCUS)} href={PARTS}>
            {BOARDS.all}
          </a>
        </p>
        <PauseButton
          className="flex-none motion-reduce:hidden"
          onClick={() => setPaused(!paused)}
          paused={paused}
          what="the row of parts"
        />
      </div>
    </>
  );
}

/** The row holds its parts twice, so it can slide by half and start over unseen. */
function Parts({ again = false }: { again?: boolean }) {
  return (
    <ul aria-hidden={again} className={cn("flex", again && "motion-reduce:hidden")}>
      {BOARDS.parts.map((part) => (
        <li
          className="mr-3.5 flex h-[94px] w-28 flex-none items-center justify-center rounded-[20px] bg-card shadow-[inset_0_0_0_1px_var(--border)] lg:h-[124px] lg:w-[150px]"
          key={part.id}
        >
          <Picture
            alt={again ? "" : part.name}
            className="w-[94px] lg:w-[126px] dark:brightness-145"
            height={189}
            src={`/home/parts/${part.id}.webp`}
            width={252}
          />
        </li>
      ))}
    </ul>
  );
}
