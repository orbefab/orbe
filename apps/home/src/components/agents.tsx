import { AgentMark, AGENTS } from "@orbe/brand/agents";
import { cn, COLUMN } from "@orbe/brand/classes";
import { Ring } from "@orbe/brand/mark";
import { AGENTS_SECTION } from "../lib/orbe";
import { Lead, Title } from "./section";

interface Hanging {
  agent: (typeof AGENTS)[number];
  wire: string;
  /** How far the tile leans, in degrees. */
  lean: number;
  /** The socket on orbe's tile: which side of it, or below it. */
  side: -1 | 1;
  socket: "upper" | "lower" | "below";
  /** The tile's middle, and how far it hangs below orbe's tile, in each drawing. */
  wide: { x: number; drop: number };
  narrow: { x: number; drop: number };
}

const HANGING: readonly Hanging[] = [
  {
    agent: AGENTS[0],
    wire: "#27ae60",
    lean: -5.6,
    side: -1,
    socket: "upper",
    wide: { x: 84, drop: 124 },
    narrow: { x: 27, drop: 118 },
  },
  {
    agent: AGENTS[1],
    wire: "#2980b9",
    lean: 4.2,
    side: -1,
    socket: "lower",
    wide: { x: 280, drop: 84 },
    narrow: { x: 86, drop: 92 },
  },
  {
    agent: AGENTS[2],
    wire: "#e67e22",
    lean: -2.8,
    side: -1,
    socket: "below",
    wide: { x: 476, drop: 136 },
    narrow: { x: 145, drop: 112 },
  },
  {
    agent: AGENTS[3],
    wire: "#8e44ad",
    lean: 6.3,
    side: 1,
    socket: "below",
    wide: { x: 708, drop: 116 },
    narrow: { x: 205, drop: 100 },
  },
  {
    agent: AGENTS[4],
    wire: "#d12b2b",
    lean: 3.5,
    side: 1,
    socket: "lower",
    wide: { x: 904, drop: 76 },
    narrow: { x: 264, drop: 86 },
  },
  {
    agent: AGENTS[5],
    wire: "var(--cable-black)",
    lean: -4.9,
    side: 1,
    socket: "upper",
    wide: { x: 1100, drop: 130 },
    narrow: { x: 323, drop: 114 },
  },
];

interface Drawing {
  id: "wide" | "narrow";
  width: number;
  height: number;
  /** orbe's own tile, at the top in the middle. */
  orbe: number;
  tile: number;
  wire: number;
  plug: { width: number; length: number };
}

const WIDE: Drawing = {
  id: "wide",
  width: 1184,
  height: 440,
  orbe: 128,
  tile: 112,
  wire: 6,
  plug: { width: 11, length: 26 },
};

/** Phones have no room for the names. */
const NARROW: Drawing = {
  id: "narrow",
  width: 350,
  height: 250,
  orbe: 80,
  tile: 50,
  wire: 4,
  plug: { width: 8, length: 17 },
};

export function Agents() {
  return (
    <section className={cn(COLUMN, "pt-16 lg:pt-24")}>
      <Title>{AGENTS_SECTION.title}</Title>
      <Lead>{AGENTS_SECTION.lead}</Lead>
      <Plugs className="max-sm:hidden" drawing={WIDE} />
      <Plugs className="sm:hidden" drawing={NARROW} />
    </section>
  );
}

/** Each agent's tile, on a cable that plugs into orbe. */
function Plugs({ className, drawing }: { className: string; drawing: Drawing }) {
  const named = drawing.id === "wide";
  const across = (value: number) => `${(value / drawing.width) * 100}%`;
  const down = (value: number) => `${(value / drawing.height) * 100}%`;

  return (
    <div
      className={cn("@container relative mt-9", className)}
      style={{ aspectRatio: `${drawing.width} / ${drawing.height}` }}
    >
      <svg
        aria-hidden="true"
        className="absolute inset-0 size-full overflow-visible"
        fill="none"
        viewBox={`0 0 ${drawing.width} ${drawing.height}`}
      >
        {HANGING.map((hanging) => (
          <Wire drawing={drawing} hanging={hanging} key={hanging.wire} />
        ))}
      </svg>
      <span
        className="absolute top-0 flex aspect-square -translate-x-1/2 items-center justify-center rounded-[25%] bg-card shadow-lift"
        style={{ left: "50%", width: across(drawing.orbe) }}
      >
        <Ring className="size-[66%]" />
      </span>
      {HANGING.map(({ agent, lean, ...hanging }) => {
        const { x, drop } = hanging[drawing.id];
        return (
          <div
            className="absolute flex -translate-x-1/2 flex-col items-center gap-3.5 whitespace-nowrap font-semibold text-base sm:max-lg:gap-2 sm:max-lg:text-[13px]"
            key={agent.name}
            style={{ left: across(x), top: down(drawing.orbe + drop) }}
          >
            <span
              className="flex aspect-square items-center justify-center rounded-[26%] bg-card shadow-lift"
              style={{
                rotate: `${lean}deg`,
                width: `${(drawing.tile / drawing.width) * 100}cqw`,
              }}
            >
              <AgentMark agent={agent} alt={named ? "" : agent.name} className="size-[52%]" />
            </span>
            {named ? agent.name : null}
          </div>
        );
      })}
    </div>
  );
}

/** From the plug on an agent's tile to its socket on orbe's. */
function Wire({ drawing, hanging }: { drawing: Drawing; hanging: Hanging }) {
  const { orbe, plug, width } = drawing;
  const { side } = hanging;
  const middle = width / 2;
  const { x, drop } = hanging[drawing.id];
  const y = orbe + drop;
  const start = y - plug.length;

  let path: string;
  let socket: { x: number; y: number; width: number; height: number };
  if (hanging.socket === "below") {
    const end = middle + side * orbe * 0.2;
    const bend = (y - orbe - 2 * plug.length) * 0.62;
    path = `M${x} ${start + 2}C${x} ${start - bend} ${end} ${orbe + plug.length + bend} ${end} ${orbe + plug.length - 2}`;
    socket = { x: end - plug.width / 2, y: orbe, width: plug.width, height: plug.length };
  } else {
    const end = orbe * (hanging.socket === "upper" ? 0.32 : 0.68);
    const edge = middle + (side * orbe) / 2;
    const tip = edge + side * plug.length;
    path = `M${x} ${start + 2}C${x} ${start - (y - end) * 0.75} ${tip + side * Math.abs(x - tip) * 0.55} ${end} ${tip - side * 2} ${end}`;
    socket = {
      x: Math.min(edge, tip),
      y: end - plug.width / 2,
      width: plug.length,
      height: plug.width,
    };
  }

  return (
    <>
      <path d={path} stroke={hanging.wire} strokeLinecap="round" strokeWidth={drawing.wire} />
      <rect
        className="fill-jumper"
        height={plug.length + 3}
        rx="2"
        width={plug.width}
        x={x - plug.width / 2}
        y={start}
      />
      <rect className="fill-jumper" rx="2" {...socket} />
    </>
  );
}
