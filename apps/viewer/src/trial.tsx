// A small switch between the looks, for trying them by hand.
import { DRAWN, type LookId, setLook, setTableWay, type TableWay, TABLES, useBackground, useLook, useTableWay } from "@orbe/viewer";
import { useEffect, useState } from "react";

const LOOKS: readonly (readonly [LookId, string])[] = [
  ["now", "Today"],
  ["made", "New"],
  ["drawn", "Drawn"],
];
const PROJECTS: readonly (readonly [string, string])[] = [
  ["screen-led", "Breadboard, screen and LED"],
  ["strip", "Stripboard"],
  ["perf", "Perfboard"],
  ["kicad", "KiCad board"],
  ["servo", "Servo"],
];

const WAYS: Readonly<Record<TableWay, string>> = { lines: "Its lines stay", window: "It opens", behind: "Mat behind" };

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
  const on = useBackground();
  const way = useTableWay();
  const theme = look.id === "now" ? "dark" : look.id === "drawn" ? DRAWN[look.theme].theme : on.theme;
  const [open, setOpen] = useState(false);
  const block = params().get("block") ?? "screen-led";
  const detail = params().get("parts") === "middle";
  useEffect(() => {
    document.documentElement.dataset.lookTheme = theme;
  }, [theme]);
  if (params().has("bare")) return null;
  const pick = (id: LookId) => {
    setLook({ id });
    put("look", id, false);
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
            <button aria-pressed={!detail} onClick={() => put("parts", "today", true)} type="button">Parts as today</button>
            <button aria-pressed={detail} onClick={() => put("parts", "middle", true)} type="button">With more detail</button>
          </div>
          <div aria-label="The table from below" className="trial-row" role="group">
            {TABLES.map((id) => (
              <button aria-pressed={way === id} key={id} onClick={() => (setTableWay(id), put("table", id, false))} type="button">
                {WAYS[id]}
              </button>
            ))}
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
