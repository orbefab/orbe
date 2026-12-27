import { cn } from "@orbe/brand/classes";
import { embedLine } from "../embed";
import { Command, PILL_LINE } from "../pages/layout";

const SMALL = cn(PILL_LINE, "px-3.5 pt-[5px] pb-1.5 text-[15px] text-foreground max-sm:px-3.5");

/** The Embed button on a Block's page, and the box it opens with the line to copy. */
export function EmbedButton({ id, title }: { id: string; title: string }) {
  return (
    <>
      <button className={SMALL} data-js popoverTarget="embed" type="button">
        Embed
      </button>
      <div
        aria-labelledby="embed-title"
        className="m-auto w-[min(600px,calc(100vw-24px))] rounded-[26px] bg-card p-[18px] text-foreground shadow-window backdrop:bg-black/50 sm:p-7"
        data-testid="embed-box"
        id="embed"
        popover="auto"
        role="dialog"
      >
        <div className="flex items-start gap-4">
          <h2 className="mr-auto font-[650] text-[23px] leading-[1.15] tracking-[-0.025em]" id="embed-title">
            Put this circuit on your page
          </h2>
          <button className={SMALL} popoverTarget="embed" popoverTargetAction="hide" type="button">
            Close
          </button>
        </div>
        <p className="mt-1.5 mb-4 text-[15.5px] text-muted-foreground">
          Paste this line where your page takes HTML. Your readers see a picture, and one press runs the circuit right there.
        </p>
        <Command testId="embed-line" text={embedLine(id, title)} />
      </div>
    </>
  );
}
