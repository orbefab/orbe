// The backgrounds to choose from, each as a small picture drawn from its own values.
import { type Background, BACKGROUNDS, setBackground, shown, useBackground } from "./backgrounds";
import { look } from "./look";

/** A board on its desk, 60 by 40, seen from the same side as the view. */
function Small({ of }: { of: Background }) {
  const { desk, mat, lines, theme } = of;
  const mark = mat?.print?.mark;
  // The desk's plane, 100 wide, laid down as the camera sees it.
  const laid = "translate(30 21) scale(1 0.62) rotate(-32)";
  const marks = [-40, -30, -20, -10, 0, 10, 20, 30, 40].filter((at) => mat === undefined || Math.abs(at) < 26);
  const reach = mat === undefined ? 60 : 25;
  return (
    <svg aria-hidden="true" className="block w-full rounded-md" viewBox="0 0 60 40">
      <rect fill={desk} height="40" width="60" />
      <g transform={laid}>
        {mat === undefined ? null : <rect fill={mat.colour} height="50" rx={mat.corner / 2} width="54" x="-27" y="-25" />}
        {lines?.as === "rings" ? (
          <g fill="none" stroke={lines.colour} strokeOpacity={lines.thick[1]} strokeWidth="0.7">
            {[10, 20, 30, 40, 50].map((r) => (
              <path d={`M-23 ${21 - r}A${r} ${r} 0 0 1 ${r - 23} 21`} key={r} />
            ))}
          </g>
        ) : lines?.as === "crosses" ? (
          <g fill={lines.colour} fillOpacity={lines.thick[1]}>
            {marks.flatMap((x) => marks.map((y) => <circle cx={x} cy={y} key={`${x},${y}`} r="0.8" />))}
          </g>
        ) : lines === undefined ? null : (
          <g stroke={lines.colour} strokeOpacity={lines.thick[1] * 0.8} strokeWidth="0.7">
            {marks.map((at) => (
              <path d={`M${at} ${-reach}V${reach}M${-reach} ${at}H${reach}`} key={at} />
            ))}
          </g>
        )}
        {mark === undefined ? null : (
          <g transform={mark.in === "zero" ? "translate(-23 21)" : "translate(23 -21)"}>
            <circle fill="none" r="2.4" stroke={mat?.print?.ink} strokeWidth="0.9" />
            <circle cx="1.5" cy="-1.9" fill="#e85d04" r="1" />
          </g>
        )}
        <rect fill="#000" fillOpacity={of.shade * 0.6} height="19" rx="1" width="31" x="-13" y="-7" />
        <rect fill={theme === "dark" ? "#e9e8e4" : "#f8f7f4"} height="19" rx="1" width="31" x="-15.5" y="-10.5" />
        <rect fill="#1f5fa8" height="6" rx="0.6" width="15" x="-12" y="-4" />
      </g>
      <circle cx="39" cy="14" fill="#ff3b30" r="2.1" />
    </svg>
  );
}

/** The choice of background. It touches nothing but the desk and its light. */
export function BackgroundChoice() {
  const now = useBackground();
  if (look().id !== "made") return null;
  return (
    <div aria-label="Background" className="px-3 pt-2 pb-2" data-testid="backgrounds" role="group">
      <p className="m-0 pb-1.5 text-xs font-semibold text-orbe-muted">Background</p>
      <div className="grid grid-cols-3 gap-1.5">
        {BACKGROUNDS.map((each) => (
          <button
            aria-label={each.name}
            aria-pressed={each.id === now.id}
            className="grid content-start gap-1 rounded-orbe p-1 text-center text-xs font-semibold text-orbe-muted hover:text-orbe-fg aria-pressed:bg-orbe-lift aria-pressed:text-orbe-fg"
            data-testid={`background-${each.id}`}
            key={each.id}
            onClick={() => setBackground(each.id)}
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
