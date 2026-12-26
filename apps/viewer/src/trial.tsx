// The trial's own switch: which way to try a build, and which build. It is not part of the viewer.
import { setWay, useBackground, useLook, useWay } from "@orbe/viewer";
import { useEffect } from "react";

const BUILDS: readonly (readonly [string, string])[] = [
  ["level", "Marble game"],
  ["reach", "Distance bar"],
  ["reach-mistake", "Distance bar with a mistake"],
];

const params = () => new URLSearchParams(window.location.search);

/** Writes `name` in the address, and loads the page again when the build itself changes. */
function put(name: string, value: string, reload: boolean): void {
  const next = params();
  next.set(name, value);
  const url = `${window.location.pathname}?${next}`;
  if (reload) window.location.assign(url);
  else window.history.replaceState(null, "", url);
}

export function Trial() {
  const look = useLook();
  const { theme } = useBackground();
  const way = useWay();
  useEffect(() => {
    document.documentElement.dataset.lookTheme = look.id === "now" ? "dark" : theme;
  }, [look, theme]);
  if (params().has("bare")) return null;
  const pick = (next: "together" | "modes") => {
    setWay(next);
    put("way", next, false);
  };
  return (
    <div className="trial" data-testid="trial">
      <div className="trial-row">
        <button aria-pressed={way === "together"} onClick={() => pick("together")} type="button">1 Together</button>
        <button aria-pressed={way === "modes"} onClick={() => pick("modes")} type="button">2 Look | Try</button>
      </div>
      <select aria-label="Build" onChange={(event) => put("block", event.target.value, true)} value={params().get("block") ?? "level"}>
        {BUILDS.map(([id, name]) => (
          <option key={id} value={id}>{name}</option>
        ))}
      </select>
    </div>
  );
}
