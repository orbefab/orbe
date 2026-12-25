import { cn } from "@orbe/brand/classes";
import { type ReactNode, useRef, useState } from "react";
import { embedLine, embedPath, HEIGHTS } from "../embed";
import { Command, PILL_LINE, SWITCH, SWITCH_CHOICE } from "../pages/layout";

function Choice({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5">
      <span className="text-[15px] text-muted-foreground">{label}</span>
      <div aria-label={label} className={cn(SWITCH, "text-[15px]")} role="group">
        {children}
      </div>
    </div>
  );
}

function Option({ on, pick, children }: { on: boolean; pick: () => void; children: ReactNode }) {
  return (
    <button aria-pressed={on} className={cn(SWITCH_CHOICE, "px-3 pt-[5px] pb-1.5")} onClick={pick} type="button">
      {children}
    </button>
  );
}

/** The Embed button on a Block's page, and the box it opens: what readers get, two choices, and the line to copy. */
export function EmbedBox({ id, title }: { id: string; title: string }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [open, setOpen] = useState(false);
  const [height, setHeight] = useState<number>(HEIGHTS[1][1]);
  const [now, setNow] = useState(false);
  const show = () => {
    setOpen(true);
    dialog.current?.showModal();
  };
  return (
    <>
      <button className={cn(PILL_LINE, "px-3.5 pt-[5px] pb-1.5 text-[15px] text-foreground")} data-js data-testid="embed-open" onClick={show} type="button">
        Embed
      </button>
      <dialog
        aria-labelledby="embed-title"
        className="m-auto max-h-[calc(100dvh-24px)] w-[min(720px,calc(100vw-24px))] max-w-none overflow-y-auto rounded-[26px] bg-card p-[18px] text-foreground shadow-window backdrop:bg-black/50 lg:p-7"
        data-testid="embed-box"
        onClick={(event) => event.target === event.currentTarget && event.currentTarget.close()}
        onClose={() => setOpen(false)}
        ref={dialog}
      >
        <div className="flex items-start gap-4">
          <h2 className="mr-auto font-[650] text-[23px] leading-[1.15] tracking-[-0.025em]" id="embed-title">
            Put this circuit on your page
          </h2>
          <button className={cn(PILL_LINE, "px-3.5 pt-[5px] pb-1.5 text-[15px]")} onClick={() => dialog.current?.close()} type="button">
            Close
          </button>
        </div>
        <p className="mt-1.5 mb-4 text-[15.5px] text-muted-foreground">Your readers can run it and press its buttons, right in your text.</p>
        {/* The frame a reader gets, at the size they get it. A closed box holds none, so it runs nothing. */}
        <div style={{ height }}>
          {open ? <iframe className="block size-full rounded-[12px]" key={String(now)} src={embedPath(id, now)} title={`${title}, as your readers see it`} /> : null}
        </div>
        <div className="my-4 flex flex-wrap gap-x-6 gap-y-3">
          <Choice label="Height">
            {HEIGHTS.map(([name, px]) => (
              <Option key={name} on={height === px} pick={() => setHeight(px)}>
                {name}
              </Option>
            ))}
          </Choice>
          <Choice label="Starts">
            <Option on={!now} pick={() => setNow(false)}>
              On a press
            </Option>
            <Option on={now} pick={() => setNow(true)}>
              By itself
            </Option>
          </Choice>
        </div>
        <Command testId="embed-line" text={embedLine(id, title, { height, now })} />
        <p className="mt-3 text-[15px] text-muted-foreground">
          Paste it where your page takes HTML.{now ? " A circuit that starts by itself loads about 5 MB for each new reader." : ""}
        </p>
      </dialog>
    </>
  );
}
