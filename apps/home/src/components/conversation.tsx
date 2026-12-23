import { AgentMark, AGENTS } from "@orbe/brand/agents";
import { cn, COLUMN, FOCUS } from "@orbe/brand/classes";
import { Ring } from "@orbe/brand/mark";
import { Picture } from "@orbe/brand/picture";
import { useRef } from "react";
import { useConversation } from "../hooks/use-conversation";
import { type Message, MESSAGES, type Scene } from "../lib/conversation";
import { CONVERSATION, HERO } from "../lib/orbe";
import { WINDOW_HANDS, WINDOW_LIGHTS } from "../lib/theremin";
import { PauseButton, Verdict } from "./controls";
import { Lead, Title } from "./section";
import { LightStrip } from "./theremin-picture";

/** The chat with an agent, and orbe's window beside it. */
export function Conversation() {
  const section = useRef<HTMLElement>(null);
  const { scene, agent, moves, begun, paused, togglePaused, pick } = useConversation(section);

  return (
    <section className={cn(COLUMN, "pt-[92px] lg:pt-[150px]")} ref={section}>
      <Title>{CONVERSATION.title}</Title>
      <Lead>{CONVERSATION.lead}</Lead>
      <div className="relative mt-9 lg:pb-10">
        <div className="relative z-10 flex flex-col gap-[15px] rounded-[20px] bg-card p-[18px] text-[15.5px] leading-[1.45] shadow-window lg:min-h-[580px] lg:w-[47.3%] lg:px-7 lg:pt-[22px] lg:pb-8 lg:text-[17px]">
          <div className="flex items-center justify-between border-border border-b pb-3.5">
            <p className="flex items-center gap-2.5 whitespace-nowrap font-semibold text-sm lg:text-[15px]">
              <AgentMark agent={agent} className="size-5" />
              {agent.name}
            </p>
            <div className="flex gap-0.5" data-js>
              {AGENTS.map((choice, index) => (
                <button
                  aria-label={choice.name}
                  aria-pressed={choice === agent}
                  className={cn(
                    "flex h-8 w-[27px] cursor-pointer items-center justify-center rounded-[10px] opacity-45 transition duration-200 hover:opacity-100 aria-pressed:bg-secondary aria-pressed:opacity-100 sm:w-8",
                    FOCUS,
                  )}
                  key={choice.name}
                  onClick={() => pick(index)}
                  title={choice.name}
                  type="button"
                >
                  <AgentMark agent={choice} className="size-[18px]" />
                </button>
              ))}
            </div>
          </div>
          <div className="flex flex-1 flex-col justify-between gap-[15px] lg:gap-5">
            {MESSAGES.map((message, index) => (
              <Bubble here={index < scene.messages} key={message.text} message={message} />
            ))}
          </div>
        </div>
        <OrbeWindow begun={begun} scene={scene} />
        {moves ? (
          <PauseButton
            className="max-lg:mt-3 lg:absolute lg:bottom-0 lg:left-0"
            onClick={togglePaused}
            paused={paused}
            what="the conversation"
          />
        ) : null}
      </div>
    </section>
  );
}

function Bubble({ here, message }: { here: boolean; message: Message }) {
  const arrives = cn(
    "transition duration-[450ms] motion-reduce:transition-none",
    !here && "translate-y-2.5 opacity-0",
  );
  if (message.from === "orbe") {
    return (
      <div
        className={cn(
          "flex items-start gap-3 rounded-[13px] px-3.5 py-[11px] shadow-[inset_0_0_0_1px_var(--border)]",
          arrives,
        )}
      >
        <Verdict ok={message.ok} />
        <p>
          <code className="mb-0.5 block font-mono font-medium text-[13.5px] text-muted-foreground">
            {message.command}
          </code>
          {message.text}
        </p>
      </div>
    );
  }
  return (
    <p
      className={cn(
        message.from === "you" &&
          "max-w-[400px] self-end rounded-[18px] rounded-br-[5px] bg-secondary px-[17px] py-3",
        arrives,
      )}
    >
      {message.text}
    </p>
  );
}

function OrbeWindow({ begun, scene }: { begun: boolean; scene: Scene }) {
  const { reading, status } = scene;
  const hand = reading?.hand ?? null;
  const fade = "transition-opacity duration-[450ms] motion-reduce:transition-none";

  return (
    <div className="relative mt-4 h-[300px] overflow-hidden rounded-[20px] bg-screen text-screen-foreground shadow-window sm:max-lg:h-[min(76vw,640px)] lg:absolute lg:top-10 lg:right-0 lg:bottom-0 lg:mt-0 lg:h-auto lg:w-[64.2%]">
      <div className="relative z-10 flex items-center justify-between px-[22px] py-3.5 text-[14.5px] text-screen-muted lg:pl-[calc(17.9%+24px)]">
        <p className="flex items-center gap-2 font-semibold text-screen-foreground">
          <Ring className="size-[23px]" />
          {CONVERSATION.project}
        </p>
        <span>{status}</span>
      </div>
      <div
        className={cn(
          "absolute top-6 -left-[6%] aspect-[3/2] w-[112%] lg:top-4 lg:-left-[2.6%] lg:w-[113.2%]",
          fade,
          !reading && "opacity-0",
        )}
      >
        <Picture
          alt={HERO.picture}
          className="absolute inset-0 size-full"
          height={800}
          src="/home/window-theremin.webp"
          width={1200}
        />
        {begun || hand ? (
          <LightStrip
            frame={hand ? WINDOW_HANDS.indexOf(hand) : null}
            lights={WINDOW_LIGHTS}
            src="/home/window-theremin-ring.webp"
          />
        ) : null}
      </div>
      <p
        aria-hidden={reading ? true : undefined}
        className={cn(
          "absolute top-1/2 left-1/2 -translate-x-1/2 whitespace-nowrap text-[#8b8f9a] text-base lg:left-[62%]",
          fade,
          reading && "opacity-0",
        )}
      >
        {CONVERSATION.waiting}
      </p>
      {reading ? (
        <dl className="absolute bottom-3 left-3 flex gap-1.5 text-[12.5px] max-[480px]:flex-col min-[481px]:right-3 min-[481px]:left-auto lg:right-[22px] lg:bottom-5 lg:gap-2.5 lg:text-sm">
          <Reading label="Hand" value={hand ? `${hand} cm` : "away"} />
          <Reading bad={reading.bad} label={reading.label} value={reading.value} />
        </dl>
      ) : null}
    </div>
  );
}

function Reading({ bad = false, label, value }: { bad?: boolean; label: string; value: string }) {
  return (
    <div
      className={cn(
        "rounded-xl px-[11px] py-[7px] transition duration-300 lg:px-[15px] lg:py-[9px]",
        bad ? "bg-fail text-[#ffdcdc]" : "bg-[#1f2229] text-screen-muted",
      )}
    >
      <dt>{label}</dt>
      <dd className="font-semibold text-base text-screen-foreground lg:text-[19px]">{value}</dd>
    </div>
  );
}
