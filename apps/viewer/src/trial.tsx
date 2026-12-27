// The trial's own strip over each page: which version, project and place. Not part of the viewer.
import { sensesOf, setBackground, setLook, setSenses, useBackground } from "@orbe/viewer";
import { type ReactNode, useEffect } from "react";
import "./trial.css";

const params = () => new URLSearchParams(window.location.search);
if (!params().has("look")) setLook({ id: "made" });

// The site's window is dark on any page.
if (!window.location.pathname.endsWith("viewer.html") && !params().has("background")) setBackground("bench");

// What each part senses in the room. A part file would say it itself.
setSenses(sensesOf(await fetch("senses.jsonc").then((response) => response.text())));

export const PLACES = [
  ["viewer.html", "orbe open"],
  ["block.html", "A Block's page"],
  ["host.html", "Somebody else's page"],
] as const;

/** A build in this folder. try/registry.mjs and try/add-project.py write the list. */
export interface Project {
  readonly id: string;
  readonly title: string;
  readonly says: string;
  /** It has building steps. */
  readonly guide: boolean;
}
export const PROJECTS = (await fetch("projects.json").then((response) => response.json())) as readonly Project[];
export const projectNow = (): Project => PROJECTS.find(({ id }) => id === params().get("project")) ?? (PROJECTS[0] as Project);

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

export function Strip({ place, project, setProject, children }: { place: (typeof PLACES)[number][0]; project: Project; setProject?: (project: Project) => void; children?: ReactNode }) {
  const { theme } = useBackground();
  useEffect(() => {
    if (place === "viewer.html") document.documentElement.dataset.lookTheme = theme;
  }, [place, theme]);
  if (params().has("bare")) return null;
  return (
    <div className="trial" data-testid="trial">
      <a href="index.html">Trial</a>
      <select
        aria-label="Project"
        data-testid="project-pick"
        onChange={(event) => {
          note({ project: event.target.value, moment: null });
          if (setProject === undefined) window.location.reload();
          else setProject(projectNow());
        }}
        value={project.id}
      >
        {PROJECTS.map(({ id, title }) => (
          <option key={id} value={id}>
            {title}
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
      {children}
    </div>
  );
}
