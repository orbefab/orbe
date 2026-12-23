import { cn, FOCUS } from "@orbe/brand/classes";
import { DOCS } from "@orbe/brand/links";
import { MessageCard } from "@orbe/brand/message-card";
import { START } from "../lib/orbe";
import { Lead, Title } from "./section";

/** The visitor says what they want to build, and takes the whole message to their agent. */
export function StartProject() {
  return (
    <div className="mx-auto mt-[92px] max-w-[1280px] lg:mt-[130px] lg:px-12" id="start">
      <section className="relative flex flex-col overflow-hidden bg-panel px-4 pt-[50px] pb-[34px] text-center lg:min-h-[716px] lg:rounded-[36px] lg:pt-[62px] lg:pb-6">
        <Cables />
        <Title className="relative font-[650] text-[33px] leading-[1.08] tracking-[-0.035em] lg:text-[44px] lg:leading-[1.08]">
          {START.title}
        </Title>
        <Lead className="relative text-[16.5px]">{START.lead}</Lead>
        <MessageCard className="relative mx-auto mt-[26px] w-full max-w-[720px] lg:mt-[49px]" ideas={START.ideas} />
        <p className="relative mt-[18px] text-[15px] text-muted-foreground lg:mt-auto lg:pt-8">
          {START.computer}{" "}
          <a className={cn("underline hover:text-foreground", FOCUS)} href={DOCS}>
            {START.install}
          </a>
        </p>
      </section>
    </div>
  );
}

/** Jumper wires from the panel's edges to the card, `from` and `to` in the panel's pixels. */
const CABLES = [
  { color: "#27ae60", side: "left", from: 180, to: 300 },
  { color: "#2980b9", side: "left", from: 350, to: 380 },
  { color: "#e67e22", side: "left", from: 550, to: 460 },
  { color: "#8e44ad", side: "right", from: 210, to: 300 },
  { color: "#d12b2b", side: "right", from: 420, to: 380 },
  { color: "var(--cable-black)", side: "right", from: 580, to: 460 },
] as const;

function Cables() {
  return (
    <svg
      aria-hidden="true"
      className="absolute inset-0 hidden size-full xl:block"
      fill="none"
      preserveAspectRatio="xMidYMin"
      viewBox="0 0 1184 716"
    >
      {CABLES.map(({ color, from, side, to }) => (
        <g key={color} transform={side === "right" ? "translate(1184) scale(-1 1)" : undefined}>
          <path
            d={`M-10 ${from}C90 ${from} 120 ${to} 210 ${to}`}
            stroke={color}
            strokeLinecap="round"
            strokeWidth="6"
          />
          <rect className="fill-jumper" height="12" rx="2" width="26" x="206" y={to - 6} />
        </g>
      ))}
    </svg>
  );
}
