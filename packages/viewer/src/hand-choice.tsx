// The styles of the hand to choose from, each as a small picture, beside the backgrounds.
import { HANDS, type HandId, setHand, setTone, TONES, useHandChoice } from "./hands";
import { look } from "./look";

const FINGERS = "M21.5 25 L17 11.5 M27 23 L25.5 7 M32.5 23 L34 8 M38 25 L42 13";
const THUMB = "M20 34 L11.5 26";

/** The hand from above, 60 by 40, in the colours of its style. */
function Small({ of, tone }: { of: HandId; tone: string }) {
  const line = (d: string, colour: string, wide: number, dash?: string) => <path d={d} fill="none" stroke={colour} strokeDasharray={dash} strokeLinecap={dash === undefined ? "round" : "butt"} strokeWidth={wide} />;
  const body = (colour: string, wide = 5) => (
    <>
      {line(FINGERS, colour, wide)}
      {line(THUMB, colour, wide + 0.5)}
      <rect fill={colour} height="16" rx="5" width="22" x="19" y="21" />
    </>
  );
  return (
    <svg aria-hidden="true" className="block w-full rounded-md bg-orbe-field" viewBox="0 0 60 40">
      {of === "wood" ? (
        <>
          {body("#e0b67c")}
          {[[21.5, 25], [27, 23], [32.5, 23], [38, 25], [19.3, 17.5], [26.2, 15], [33.3, 15.5], [40, 19], [16, 30]].map(([x, y]) => (
            <circle cx={x} cy={y} fill="#a8703f" key={`${x}`} r="2.1" />
          ))}
        </>
      ) : of === "robot" ? (
        <>
          {body("#4d535d", 3)}
          {line(FINGERS, "#ccd1d7", 5, "5 1.8")}
          {line(THUMB, "#ccd1d7", 5.5, "5 1.8")}
          <rect fill="#ccd1d7" height="9" rx="2" width="17" x="21.5" y="25" />
          <rect fill="#ff6a13" height="2.4" width="14" x="23" y="37.6" />
        </>
      ) : of === "skin" ? (
        <>
          {body(tone)}
          <rect fill="#87a0b9" height="6" rx="2" width="20" x="20" y="35" />
        </>
      ) : (
        <>
          {body("#64798a", 5.6)}
          {line("M18 14.5 L17 11.5 M25.8 10.5 L25.5 7 M33.7 11.5 L34 8 M41 16 L42 13 M13.5 28 L11.5 26", "#cf9f5b", 5.8)}
          <rect fill="#cf9f5b" height="4" width="22" x="19" y="24" />
          <rect fill="#cf9f5b" height="6" rx="1.5" width="25" x="17.5" y="35" />
        </>
      )}
    </svg>
  );
}

/** The choice of hand. It changes how the hand looks and nothing it does. */
export function HandChoice() {
  const { id, tone, own } = useHandChoice();
  if (look().id !== "made") return null;
  return (
    <div aria-label="Hand" className="px-3 pt-1 pb-2" data-testid="hands" role="group">
      <p className="m-0 pb-1.5 text-xs font-semibold text-orbe-muted">Hand</p>
      <div className="grid grid-cols-4 gap-1">
        {HANDS.map((each) => (
          <button
            aria-label={each.name}
            aria-pressed={each.id === id}
            className="grid content-start gap-1 rounded-orbe p-1 text-center text-xs font-semibold text-orbe-muted hover:text-orbe-fg aria-pressed:bg-orbe-lift aria-pressed:text-orbe-fg"
            data-testid={`hand-${each.id}`}
            key={each.id}
            onClick={() => setHand(each.id)}
            type="button"
          >
            <Small of={each.id} tone={TONES[tone] as string} />
            {each.name}
          </button>
        ))}
      </div>
      {id !== "skin" ? null : (
        <div aria-label="Skin tone" className="flex justify-center gap-1 pt-1" role="group">
          {TONES.map((colour, k) => (
            <button
              aria-label={`Tone ${k + 1} of ${TONES.length}`}
              aria-pressed={own && k === tone}
              className="grid size-7 place-items-center rounded-full border-2 border-transparent aria-pressed:border-orbe-fg"
              data-testid={`tone-${k}`}
              key={colour}
              onClick={() => setTone(k)}
              type="button"
            >
              <span aria-hidden="true" className="block size-5 rounded-full" style={{ background: colour }} />
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
