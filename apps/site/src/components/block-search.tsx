import { cn, FOCUS } from "@orbe/brand/classes";
import { useEffect, useState } from "react";
import { BLOCK_GROUPS, type BlockCard, type BlockGroupId, BOARD_KINDS, type BoardKind, CHOSEN_BLOCKS, elsewhereLine, findBlocks, groupBlocks, nearest } from "../blocks";
import type { NamedPart } from "../data";
import { BlockList, ChosenBlocks } from "../pages/blocks";
import { Answer, Group, ItemPicture, PILL_LINE, SWITCH, SWITCH_CHOICE } from "../pages/layout";
import { answer } from "../search";
import { keepInAddress, SearchField } from "./search-field";

/** What the visitor asked the list for. */
interface Asked {
  readonly q: string;
  readonly board: BoardKind | null;
  readonly kind: BlockGroupId | null;
}

const ALL: Asked = { q: "", board: null, kind: null };

function askedInAddress(): Asked {
  const params = new URLSearchParams(window.location.search);
  return {
    q: params.get("q") ?? "",
    board: BOARD_KINDS.find(({ id }) => id === params.get("board"))?.id ?? null,
    kind: BLOCK_GROUPS.find(({ id }) => id === params.get("kind"))?.id ?? null,
  };
}

const boardOf = (kind: BoardKind | null) => BOARD_KINDS.find(({ id }) => id === kind)?.name;

function BoardSwitch({ board, pick }: { board: BoardKind | null; pick: (board: BoardKind | null) => void }) {
  return (
    <div aria-label="Board" className={cn(SWITCH, "text-[15px] max-lg:grow lg:p-[5px] lg:text-base")} role="group">
      {[{ id: null, name: "All" }, ...BOARD_KINDS].map(({ id, name }) => (
        <button
          aria-pressed={board === id}
          className={cn(SWITCH_CHOICE, "px-[8px] pt-1.5 pb-[7px] max-[359px]:px-[4px] max-lg:flex-1 lg:px-[18px] lg:pt-2 lg:pb-[9px]", id === null && "min-w-[42px]")}
          key={name}
          onClick={() => pick(id)}
          type="button"
        >
          {name}
        </button>
      ))}
    </div>
  );
}

function KindSelect({ kind, pick }: { kind: BlockGroupId | null; pick: (kind: BlockGroupId | null) => void }) {
  return (
    <label className="relative max-lg:grow-[999] lg:min-w-0">
      <span className="sr-only">Kind of Block</span>
      <select
        className={cn(
          "h-full min-h-[43px] w-full cursor-pointer appearance-none text-ellipsis rounded-full bg-secondary pr-[34px] pb-px pl-4 font-semibold text-[15px] hover:text-foreground lg:text-base",
          kind === null ? "text-muted-foreground" : "text-foreground",
          FOCUS,
        )}
        onChange={(event) => pick(BLOCK_GROUPS.find(({ id }) => id === event.target.value)?.id ?? null)}
        value={kind ?? ""}
      >
        <option value="">All kinds</option>
        {BLOCK_GROUPS.map(({ id, short }) => (
          <option key={id} value={id}>
            {short}
          </option>
        ))}
      </select>
      <svg
        aria-hidden="true"
        className="pointer-events-none absolute top-1/2 right-3.5 size-4 -translate-y-1/2 text-muted-foreground"
        fill="none"
        stroke="currentColor"
        strokeLinecap="round"
        strokeLinejoin="round"
        strokeWidth="2"
        viewBox="0 0 24 24"
      >
        <path d="m6 9 6 6 6-6" />
      </svg>
    </label>
  );
}

/** The parts orbe has by that name, on the page that has no Block for it. */
function PartsForIt({ parts }: { parts: readonly NamedPart[] }) {
  return (
    <ul className="mt-4 grid gap-2">
      {parts.map((part) => (
        <li key={part.name}>
          <a className={cn("flex items-center gap-4 rounded-2xl bg-secondary py-2 pr-4 pl-3 font-semibold hover:bg-foreground/10", FOCUS)} href={part.href}>
            <ItemPicture className="h-[45px] w-[60px] flex-none dark:brightness-125" src={part.picture} />
            <span className="wrap-anywhere min-w-0">{part.title}</span>
          </a>
        </li>
      ))}
    </ul>
  );
}

/** What the page says when no Block fits: the Blocks past the filters, or else the parts of that name,
 * or else how to start without one. */
function NoBlock({ asked, near, blocks, parts, ask }: { asked: Asked; near: string | undefined; blocks: readonly BlockCard[]; parts: readonly NamedPart[]; ask: (asked: Asked) => void }) {
  const { q, board, kind } = asked;
  const other = board === null ? [] : findBlocks(blocks, q, null, kind);
  const elsewhere = other.length > 0 ? other.length : findBlocks(blocks, q).length;
  const has = elsewhere > 0 ? [] : answer(parts, q).slice(0, 3);
  const one = elsewhere === 1;
  const text =
    board !== null && other.length > 0
      ? elsewhereLine(other, board)
      : elsewhere > 0
        ? `${one ? "There is one" : `There are ${elsewhere}`} in the rest of the list.`
        : has.length > 1
          ? "But orbe has these parts, so your agent can build with them."
          : has.length === 1
            ? "But orbe has this part, so your agent can build with it."
            : "Tell your agent what you want to build. It can start from the parts orbe has.";
  return (
    <div className="mt-6 lg:mt-[46px]" data-testid="no-block">
      <Answer
        action={
          <>
            {near === undefined ? null : (
              <button className={PILL_LINE} onClick={() => ask({ ...asked, q: near })} type="button">
                Did you mean “{near}”?
              </button>
            )}
            <button className={PILL_LINE} onClick={() => ask(elsewhere > 0 ? { q, board: null, kind: other.length > 0 ? kind : null } : ALL)} type="button">
              {elsewhere === 0 ? "See all Blocks" : one ? "Show it" : "Show them"}
            </button>
          </>
        }
        text={text}
        title={nothingFor(asked)}
      >
        {has.length === 0 ? null : <PartsForIt parts={has} />}
      </Answer>
    </div>
  );
}

function nothingFor({ q, board, kind }: Asked): string {
  const asked = [
    ...(q.trim() === "" ? [] : [`for “${q.trim()}”`]),
    ...(kind === null ? [] : [`in ${BLOCK_GROUPS.find(({ id }) => id === kind)?.short}`]),
    ...(board === null ? [] : [`on ${boardOf(board)}`]),
  ];
  return `No Block ${asked.join(" ")} yet`;
}

/** Every Block in its group, with a search, a switch for the board and a list of kinds over them. A
 * search shows one list, the best first. */
export function BlockSearch({ blocks, parts }: { blocks: readonly BlockCard[]; parts: readonly NamedPart[] }) {
  const [asked, setAsked] = useState(ALL);
  useEffect(() => setAsked(askedInAddress()), []);
  const ask = (next: Asked) => {
    setAsked(next);
    keepInAddress({ q: next.q, board: next.board ?? "", kind: next.kind ?? "" });
  };
  const { q, board, kind } = asked;
  const searching = q.trim() !== "";
  const filtered = searching || board !== null || kind !== null;
  const found = findBlocks(blocks, q, board, kind);
  const every = findBlocks(blocks);
  const chosen = CHOSEN_BLOCKS.flatMap((name) => every.filter((block) => block.name === name));
  const shown = searching && found.length > 0;
  return (
    <div>
      <div
        className="mt-5 flex flex-wrap gap-2.5 lg:mt-7 lg:grid lg:grid-cols-[minmax(0,1fr)_auto_236px] lg:gap-3"
        data-js
        data-testid="find"
      >
        <SearchField
          className="max-lg:basis-full"
          label="Search the Blocks"
          onChange={(text) => ask({ ...asked, q: text })}
          placeholder="oled, servo, temperature"
          value={q}
        />
        <BoardSwitch board={board} pick={(to) => ask({ ...asked, board: to })} />
        <KindSelect kind={kind} pick={(to) => ask({ ...asked, kind: to })} />
      </div>
      <p className={shown ? "wrap-anywhere mt-[18px] pl-5 text-[15px] text-muted-foreground" : "sr-only"} data-testid="count" role="status">
        {!filtered ? "" : found.length === 0 ? nothingFor(asked) : searching ? `${found.length} for “${q.trim()}”` : `${found.length} ${found.length === 1 ? "Block" : "Blocks"}`}
      </p>
      {found.length === 0 ? (
        <NoBlock ask={ask} asked={asked} blocks={blocks} near={nearest(blocks, parts, q)} parts={parts} />
      ) : searching ? (
        <div className="mt-3 sm:mt-3.5">
          <BlockList blocks={found} />
        </div>
      ) : (
        <>
          {filtered || chosen.length === 0 ? null : (
            <Group title="Start with one of these">
              <ChosenBlocks blocks={chosen} />
            </Group>
          )}
          {groupBlocks(found).map((group) => (
            <Group id={group.id} key={group.id} title={group.name}>
              <BlockList blocks={group.blocks} />
            </Group>
          ))}
        </>
      )}
    </div>
  );
}
