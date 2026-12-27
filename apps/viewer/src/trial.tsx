// The trial's own strip over each page: which version, project and place. Not part of the viewer.
import { setBackground, setLook, setWays, useBackground, useWays, type Ways } from "@orbe/viewer";
import { type ReactNode, useEffect } from "react";
import "./trial.css";

const params = () => new URLSearchParams(window.location.search);
if (!params().has("look")) setLook({ id: "made" });

// The site's window is dark on any page.
if (!window.location.pathname.endsWith("viewer.html") && !params().has("background")) setBackground("bench");

// The page around a frame passes its switches on, so the frame's circuit runs on.
window.addEventListener("message", ({ data, origin }) => {
  if (origin === window.location.origin && data?.trialWays !== undefined) setWays(data.trialWays as Partial<Ways>);
});

export const PLACES = [
  ["viewer.html", "orbe open"],
  ["block.html", "A Block's page"],
  ["host.html", "Somebody else's page"],
] as const;

export const PROJECTS = [
  ["level", "Marble game"],
  ["reach", "Distance bar"],
] as const;
export type ProjectId = (typeof PROJECTS)[number][0];
export const projectNow = (): ProjectId => (params().get("project") === "reach" ? "reach" : "level");

/** Keeps `next` in the page's address, for a reload and for the way to the next page. */
export function note(next: Readonly<Record<string, string | null>>): string {
  const all = params();
  for (const [key, value] of Object.entries(next)) {
    if (value === null) all.delete(key);
    else all.set(key, value);
  }
  const query = `?${all}`;
  window.history.replaceState(window.history.state, "", query);
  return query;
}

export function Strip({ place, project, setProject, children }: { place: (typeof PLACES)[number][0]; project: ProjectId; setProject?: (project: ProjectId) => void; children?: ReactNode }) {
  const { theme } = useBackground();
  const { views, opens } = useWays();
  useEffect(() => {
    if (place === "viewer.html") document.documentElement.dataset.lookTheme = theme;
  }, [place, theme]);
  if (params().has("bare")) return null;
  const change = (next: Partial<Ways>) => {
    note(next as Record<string, string>);
    setWays(next);
    for (const frame of document.querySelectorAll("iframe")) frame.contentWindow?.postMessage({ trialWays: next }, window.location.origin);
  };
  return (
    <div className="trial" data-testid="trial">
      <a href="index.html">Trial</a>
      <span className="ab" role="group">
        <button aria-pressed={views === "together"} data-testid="way-together" onClick={() => change({ views: "together" })} type="button">
          A <i>Together</i>
        </button>
        <button aria-pressed={views === "separate"} data-testid="way-separate" onClick={() => change({ views: "separate" })} type="button">
          B <i>Separate</i>
        </button>
      </span>
      <select
        aria-label="Project"
        data-testid="project-pick"
        onChange={(event) => {
          note({ project: event.target.value, moment: null });
          if (setProject === undefined) window.location.reload();
          else setProject(event.target.value as ProjectId);
        }}
        value={project}
      >
        {PROJECTS.map(([id, name]) => (
          <option key={id} value={id}>
            {name}
          </option>
        ))}
      </select>
      <select aria-label="Place" onChange={(event) => window.location.assign(`${event.target.value}${note({ moment: null, view: null })}`)} value={place}>
        {PLACES.map(([page, name]) => (
          <option key={page} value={page}>
            {name}
          </option>
        ))}
      </select>
      {place === "viewer.html" || views === "together" ? null : (
        <select
          aria-label="Opens on"
          onChange={(event) => {
            note({ opens: event.target.value });
            window.location.reload();
          }}
          value={opens}
        >
          <option value="try">Opens on Try</option>
          <option value="look">Opens on Look</option>
        </select>
      )}
      {children}
    </div>
  );
}
