// The backgrounds to choose from, each as a small picture drawn from its own values.
import { type Background, BACKGROUNDS, pickBackground, shown, useBackground } from "./backgrounds";

/** A board on the background, seen from the side the view starts from. */
function Small({ of: { back, desk, mat, lines, print, theme } }: { of: Background }) {
  const reach = mat === undefined ? 60 : 25;
  const marks = [-40, -30, -20, -10, 0, 10, 20, 30, 40].filter((at) => Math.abs(at) < reach);
  return (
    <svg aria-hidden="true" className="block w-full rounded-md" viewBox="0 0 60 40">
      <rect fill={desk} height="40" stroke={back} width="60" />
      <g transform="translate(30 21) scale(1 0.62) rotate(-32)">
        {mat === undefined ? null : <rect fill={mat.colour} height="50" rx={mat.corner / 2} width="54" x="-27" y="-25" />}
        {lines === undefined ? null : (
          <g fill="none" stroke={lines.colour} strokeOpacity="0.55" strokeWidth="0.7">
            {lines.as === "rings" ? (
              [10, 20, 30, 40].map((r) => <path d={`M-23 ${21 - r}A${r} ${r} 0 0 1 ${r - 23} 21`} key={r} />)
            ) : (
              <path d={marks.map((at) => `M${at} ${-reach}V${reach}M${-reach} ${at}H${reach}`).join("")} strokeDasharray={lines.as === "crosses" ? "1.4 8.6" : undefined} strokeDashoffset={0.7 - (reach % 10)} />
            )}
          </g>
        )}
        {print?.mark === undefined ? null : <circle cx={print.mark.in === "zero" ? -23 : 22} cy={print.mark.in === "zero" ? 21 : -20} fill="none" r="2.2" stroke={print.ink} />}
        <rect fill="#000" fillOpacity={theme === "dark" ? 0.5 : 0.3} height="19" rx="1" width="31" x="-13" y="-7" />
        <rect fill="#efeeea" height="19" rx="1" width="31" x="-15.5" y="-10.5" />
        <rect fill="#1f5fa8" height="6" rx="0.6" width="15" x="-12" y="-4" />
      </g>
      <circle cx="39" cy="14" fill="#ff3b30" r="2.1" />
    </svg>
  );
}

/** The choice of background, which touches nothing but the desk and its light. */
export function BackgroundChoice() {
  const now = useBackground();
  return (
    <div aria-label="Background" className="px-3 py-2" data-testid="backgrounds" role="group">
      <p className="m-0 pb-1.5 text-xs font-semibold text-orbe-muted">Background</p>
      <div className="grid grid-cols-3 gap-1.5">
        {BACKGROUNDS.map((each) => (
          <button
            aria-pressed={each.id === now.id}
            className="grid content-start gap-1 rounded-orbe p-1 text-center text-xs font-semibold text-orbe-muted hover:text-orbe-fg aria-pressed:bg-orbe-lift aria-pressed:text-orbe-fg"
            data-testid={`background-${each.id}`}
            key={each.id}
            onClick={() => pickBackground(each.id)}
            type="button"
          >
            <Small of={shown(each)} />
            {each.name}
          </button>
        ))}
      </div>
    </div>
  );
}
