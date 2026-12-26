// A small switch for trying the backgrounds by hand: a dark or a light device, and the project.
import { DRAWN, setDevice, setLook, useBackground, useLook } from "@orbe/viewer";
import { useEffect, useState } from "react";

const PROJECTS: readonly (readonly [string, string])[] = [
  ["visitor-counter", "Visitor counter"],
  ["screen-led", "Breadboard, screen and LED"],
  ["knob-dial", "Knob"],
  ["nano-max7219-scroll", "Wide text display"],
  ["kicad", "Green board"],
];

const params = () => new URLSearchParams(window.location.search);
// The backgrounds belong to the new look, so this page opens in it.
if (!params().has("look")) setLook({ id: "made" });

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
  const on = useBackground();
  const theme = look.id === "now" ? "dark" : look.id === "drawn" ? DRAWN[look.theme].theme : on.theme;
  const [open, setOpen] = useState(false);
  const block = params().get("block") ?? "screen-led";
  useEffect(() => {
    document.documentElement.dataset.lookTheme = theme;
  }, [theme]);
  if (params().has("bare")) return null;
  const pick = (next: "dark" | "light") => {
    setDevice(next);
    put("theme", next, false);
  };
  return (
    <div className="trial" data-testid="trial">
      <div className="trial-row">
        <button aria-pressed={theme === "dark"} onClick={() => pick("dark")} type="button">Dark</button>
        <button aria-pressed={theme === "light"} onClick={() => pick("light")} type="button">Light</button>
        <button aria-expanded={open} aria-label="Pick a project" onClick={() => setOpen(!open)} type="button">
          {open ? "Close" : "Project"}
        </button>
      </div>
      {open ? (
        <div className="trial-more">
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
