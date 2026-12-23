import { cn } from "@orbe/brand/classes";
import type { Need, Shop } from "../needs";
import { ItemPicture, LINK } from "../pages/layout";
import { ResistorDrawing, WiresDrawing } from "./part-drawing";

export interface ShownNeed extends Need {
  /** The part's picture, or null when it has none. */
  readonly picture: string | null;
}

function Picture({ need }: { need: ShownNeed }) {
  const box = "h-[54px] w-[72px] flex-none object-contain sm:mb-2 sm:h-[116px] sm:w-full";
  if (need.bands !== undefined) return <ResistorDrawing bands={need.bands} className={box} />;
  if (need.part === null) return <WiresDrawing className={box} />;
  return <ItemPicture className={cn(box, "dark:brightness-125")} lazy src={need.picture} />;
}

function ShopLink({ seller, url }: Shop) {
  return (
    <a className={cn(LINK, "text-foreground")} href={url} rel="noopener">
      {seller}
    </a>
  );
}

/** A value whose number and unit stay on one line. */
const unbroken = (value: string) => value.replaceAll(" ", "\u00a0");

/** Where to get it. A name alone sits at the row's end on a phone. Anything longer goes under the words. */
function Shops({ need }: { need: ShownNeed }) {
  const { shops, search, value } = need;
  if (search === undefined && shops.length === 0) return null;
  const long = search !== undefined || shops.length > 1 || shops.some(({ seller, note, opens }) => seller.length > 14 || note !== undefined || opens !== undefined);
  return (
    <p
      className={cn(
        "text-[15.5px] leading-[1.4] sm:mt-auto sm:pt-2.5",
        long ? "col-start-2 -col-end-1 mt-[3px] text-muted-foreground" : "text-right max-[359px]:col-start-2 max-[359px]:mt-[3px] max-[359px]:text-left sm:text-left",
      )}
    >
      {search === undefined
        ? shops.map((shop, index) => (
            <span key={shop.url}>
              {index === 0 ? null : " or "}
              <ShopLink {...shop} />
              {shop.note === undefined ? null : `, ${shop.note}`}
              {shop.opens === undefined ? null : ` opens at ${unbroken(shop.opens)}. Pick ${unbroken(value ?? "")} there.`}
            </span>
          ))
        : `Search for ${search}`}
    </p>
  );
}

/** Each thing to get for a circuit: a row on a phone, a card past it. `also` says what else it takes that
 * orbe has no part for. */
export function WhatYouNeed({ needs, also, checked }: { needs: readonly ShownNeed[]; also: string | null; checked: string | null }) {
  return (
    <>
      <ul
        className={cn(
          "max-sm:relative max-sm:overflow-hidden max-sm:rounded-[20px] max-sm:bg-card max-sm:after:pointer-events-none max-sm:after:absolute max-sm:after:inset-0 max-sm:after:rounded-[inherit] max-sm:after:shadow-[inset_0_0_0_1px_var(--border)] max-sm:[&>*+*]:border-t",
          "sm:grid sm:grid-cols-[repeat(auto-fill,minmax(208px,1fr))] sm:gap-4",
        )}
        data-testid="needs"
      >
        {needs.map((need) => (
          <li
            className="max-sm:grid max-sm:grid-cols-[72px_minmax(0,1fr)_auto] max-sm:items-center max-sm:gap-x-3.5 max-sm:py-[9px] max-sm:pr-[18px] max-sm:pl-3 sm:flex sm:min-w-0 sm:flex-col sm:rounded-[24px] sm:bg-card sm:px-[18px] sm:pt-3.5 sm:pb-4 sm:shadow-[inset_0_0_0_1px_var(--border)]"
            data-count={need.count}
            data-need={need.part ?? "wires"}
            data-refs={need.refs.join(" ")}
            key={`${need.part ?? ""} ${need.name} ${need.detail}`}
          >
            <Picture need={need} />
            <div className="min-w-0">
              <p className="wrap-anywhere font-semibold leading-[1.3] tracking-[-0.01em]">
                {need.part === null ? (
                  `${need.count} ${need.name}`
                ) : (
                  <>
                    {need.count === 1 ? null : (
                      <span className="mr-1.5 inline-block rounded-full bg-secondary px-2 pt-px pb-0.5 text-[15px] leading-[1.3]">{need.count}×</span>
                    )}
                    {need.name}
                  </>
                )}
              </p>
              {need.detail === "" ? null : <p className="wrap-anywhere mt-0.5 text-[15px] text-muted-foreground leading-[1.35]">{need.detail}</p>}
            </div>
            <Shops need={need} />
          </li>
        ))}
      </ul>
      {also === null ? null : (
        <p className="mt-4" data-testid="also">
          {also}
        </p>
      )}
      {checked === null ? null : (
        <p className="mt-3.5 text-[15px] text-muted-foreground" data-testid="checked">
          {checked}
        </p>
      )}
    </>
  );
}
