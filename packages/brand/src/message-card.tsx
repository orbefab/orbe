import { Fragment, type ReactNode } from "react";
import { AGENTS, AgentMark } from "./agents";
import { cn, FOCUS } from "./classes";
import type { Idea } from "./message";
import { Picture } from "./picture";
import { useAgentMessage } from "./use-agent-message";

/**
 * The visitor says what they want to build, and copies the whole message for their agent. The first
 * idea is in the box when the page opens. With `block` the message starts from that orbe Block, and
 * the card takes the size for its place beside the circuit. `children` go over the box.
 */
export function MessageCard({
  block,
  children,
  className,
  ideas,
}: {
  block?: string;
  children?: ReactNode;
  className?: string;
  ideas: readonly [Idea, ...Idea[]];
}) {
  const { typed, message, messageRef, note, pick, formProps, inputProps } = useAgentMessage(ideas, block);
  const small = block !== undefined;
  const words = "col-start-1 row-start-1 whitespace-pre-wrap wrap-anywhere";

  return (
    <form
      className={cn(
        "flex flex-col rounded-[26px] bg-card px-5 pt-6 pb-5 text-left shadow-[0_30px_70px_rgba(20,22,30,0.16)] lg:rounded-[30px] lg:px-9 lg:pt-8 lg:pb-7 dark:bg-[#262932]",
        small &&
          "px-[18px] pt-[22px] pb-[18px] shadow-[0_16px_44px_rgba(20,22,30,0.1),0_0_0_1px_var(--border)] lg:rounded-[26px] lg:px-7 lg:pt-[26px] lg:pb-6",
        className,
      )}
      {...formProps}
    >
      {children}
      <label className="font-semibold text-[15.5px] text-muted-foreground" htmlFor="idea">
        I want to build
      </label>
      {/* The copy under the box gives it its height, and shows a caret until someone types. */}
      <div
        className={cn(
          "mt-1 grid min-h-[62px] font-semibold text-[26px] leading-[1.2] tracking-[-0.028em] lg:min-h-11 lg:text-[33px]",
          small && "mt-0.5 min-h-0 text-2xl lg:min-h-0 lg:text-2xl",
        )}
      >
        <textarea
          autoComplete="off"
          className={cn(
            words,
            "peer w-full resize-none overflow-hidden bg-transparent caret-brand outline-none placeholder:text-muted-foreground",
          )}
          id="idea"
          rows={1}
          {...inputProps}
        />
        <span
          aria-hidden="true"
          className={cn(words, "pointer-events-none text-transparent peer-focus:[&>i]:invisible")}
        >
          {typed || ideas[0].text}
          <i className={cn(
              "ml-1 inline-block h-[25px] w-[3px] animate-caret bg-brand align-[-5px] lg:h-8",
              small && "h-[23px] align-[-4px] lg:h-[23px]",
            )} />
        </span>
      </div>
      <div className="mt-3.5 flex flex-wrap gap-2" data-js>
        {ideas.map((idea) => (
          <button
            aria-pressed={typed === idea.text}
            className={cn(
              "flex cursor-pointer items-center gap-2 rounded-full bg-secondary py-[5px] pr-[15px] pl-1.5 font-[550] text-[15px] text-muted-foreground hover:text-foreground aria-pressed:text-foreground aria-pressed:shadow-[0_0_0_2px_var(--brand)] dark:bg-[#343843]",
              FOCUS,
            )}
            key={idea.name}
            onClick={() => pick(idea.text)}
            type="button"
          >
            <Picture
              alt=""
              className={cn(
                "size-[30px] rounded-full bg-screen object-cover",
                small && "bg-white object-contain p-0.5 dark:bg-[#d9dade]",
              )}
              src={idea.picture}
            />
            {idea.name}
          </button>
        ))}
      </div>
      <p
        className={cn(
          "wrap-anywhere mt-5 whitespace-pre-wrap rounded-2xl bg-screen px-[19px] py-[15px] font-mono font-medium text-[13.5px] text-screen-muted leading-[1.65]",
          small && "mt-4 px-4 py-[13px] text-[13px] leading-[1.6]",
        )}
        ref={messageRef}
      >
        {message.before}
        <b className="font-medium text-white">{message.idea}</b>
        {block === undefined
          ? message.after
          : message.after.split(block).map((text, index) => (
              <Fragment key={index}>
                {index === 0 ? null : <b className="font-medium text-white">{block}</b>}
                {text}
              </Fragment>
            ))}
      </p>
      <div className={cn(
          "mt-5 flex flex-col-reverse items-center gap-[15px] sm:flex-row sm:justify-between",
          small && "mt-4 sm:mt-auto sm:pt-4",
        )}>
        <div className="flex gap-[11px]">
          {AGENTS.map((agent) => (
            <AgentMark agent={agent} alt={agent.name} className="size-[22px]" key={agent.name} />
          ))}
        </div>
        <button
          className={cn(
            "cursor-pointer whitespace-nowrap rounded-full bg-action px-[26px] py-3.5 font-[650] text-[17px] text-white hover:brightness-90 max-sm:w-full",
            FOCUS,
          )}
          data-js
          type="submit"
        >
          Copy for my agent
        </button>
      </div>
      <p className="mt-3 text-[15px] text-muted-foreground empty:mt-0 sm:text-right" role="status">
        {note}
      </p>
    </form>
  );
}
