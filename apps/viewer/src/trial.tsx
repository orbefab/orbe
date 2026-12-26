// A small switch between the looks, for trying them by hand.
import { type LookId, setLook, type Theme, useLook } from "@orbe/viewer";
import { useEffect, useState } from "react";

const LOOKS: readonly (readonly [LookId, string])[] = [
  ["now", "Today"],
  ["studio", "Studio"],
  ["bench", "Bench"],
  ["drawn", "Drawn"],
];
const PROJECTS: readonly (readonly [string, string])[] = [
  ["screen-led", "Breadboard, screen and LED"],
  ["strip", "Stripboard"],
  ["perf", "Perfboard"],
  ["kicad", "KiCad board"],
  ["servo", "Servo"],
];

const params = () => new URLSearchParams(window.location.search);

/** Writes `name` in the address, and loads the page again when the scene itself changes. */
function put(name: string, value: string, reload: boolean): void {
  const next = params();
  next.set(name, value);
  const url = `${window.location.pathname}?${next}`;
  if (reload) window.location.assign(url);
  else window.history.replaceState(null, "", url);
}

export function Trial() {
  const look = useLook();
  const [open, setOpen] = useState(false);
  const block = params().get("block") ?? "screen-led";
  const detail = params().get("parts") === "middle";
  useEffect(() => {
    document.documentElement.dataset.lookTheme = look.id === "now" ? "dark" : look.theme;
  }, [look]);
  if (params().has("bare")) return null;
  const pick = (id: LookId) => {
    setLook({ id });
    put("look", id, false);
  };
  const theme = (to: Theme) => {
    setLook({ theme: to });
    put("theme", to, false);
  };
  return (
    <div className="trial" data-testid="trial">
      <div className="trial-row">
        {LOOKS.map(([id, name]) => (
          <button aria-pressed={look.id === id} key={id} onClick={() => pick(id)} type="button">
            {name}
          </button>
        ))}
        <button aria-expanded={open} aria-label="More choices" onClick={() => setOpen(!open)} type="button">
          {open ? "Close" : "More"}
        </button>
      </div>
      {open ? (
        <div className="trial-more">
          <div className="trial-row">
            {(["dark", "light"] as const).map((each) => (
              <button aria-pressed={look.id === "now" ? each === "dark" : look.theme === each} disabled={look.id === "now"} key={each} onClick={() => theme(each)} type="button">
                {each === "dark" ? "Dark" : "Light"}
              </button>
            ))}
          </div>
          <div className="trial-row">
            <button aria-pressed={!detail} onClick={() => put("parts", "today", true)} type="button">Parts as today</button>
            <button aria-pressed={detail} onClick={() => put("parts", "middle", true)} type="button">With more detail</button>
          </div>
          <select aria-label="Project" onChange={(event) => put("block", event.target.value, true)} value={block}>
            {PROJECTS.map(([id, name]) => (
              <option key={id} value={id}>{name}</option>
            ))}
          </select>
        </div>
      ) : null}
    </div>
  );
}
