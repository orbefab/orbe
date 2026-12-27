import { type Guide, type SessionSource, sessionUrl, setWays, type Story, useWays, type View, Viewer, websocketSource } from "@orbe/viewer";
import { StrictMode, useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { Agent, type Stands } from "./agent";
import { note, type ProjectId, PROJECTS, projectNow, Strip } from "./trial";
import "./index.css";

const guideOf = (block: string): Promise<Guide> => fetch(`guides/${block}.json`).then((response) => response.json() as Promise<Guide>);
const [STEPS, NEXT, REACH] = await Promise.all([guideOf("level"), guideOf("level-button"), guideOf("reach")]);
const storyOf = (block: string): Promise<Story | undefined> => fetch(`stories/${block}.json`).then(async (response) => (response.ok ? ((await response.json()) as Story) : undefined));
const STORIES = Object.fromEntries(await Promise.all(PROJECTS.map(async ([id]) => [id, await storyOf(id)] as const)));
const keep = (step: number) => window.localStorage.setItem(`orbe-guide:${STEPS.title}`, String(step));

interface Moment {
  readonly name: string;
  readonly empty?: "hide" | "say";
  readonly view?: View;
  /** The step the person was on. */
  readonly step?: number;
  readonly first: (agent: Agent) => void;
  /** What the agent does later, by the second. */
  readonly then?: readonly (readonly [seconds: number, says: string, act: (agent: Agent) => void])[];
}

const MOMENTS: Readonly<Record<string, Moment>> = {
  all: { name: "All is there", first: (agent) => agent.open("level", STEPS) },
  none: { name: "1 No circuit yet", first: () => {} },
  bare: { name: "2 No steps yet, Build says so", first: (agent) => agent.open("level", undefined) },
  hidden: { name: "2 No steps yet, no Build", empty: "hide", first: (agent) => agent.open("level", undefined) },
  arrive: { name: "3 The steps arrive", step: 0, first: (agent) => agent.open("level", undefined), then: [[7, "The steps come", (agent) => agent.write(STEPS)]] },
  stale: { name: "4 The steps no longer fit", step: 5, first: (agent) => agent.open("level-button", STEPS) },
  building: {
    name: "5 It changes while you build",
    view: "build",
    step: 5,
    first: (agent) => agent.open("level", STEPS),
    then: [
      [8, "The circuit changes", (agent) => agent.open("level-button", undefined)],
      [20, "New steps come", (agent) => agent.write(NEXT)],
    ],
  },
  trying: { name: "5 It changes while you try", view: "try", first: (agent) => agent.open("level", STEPS), then: [[10, "The circuit changes", (agent) => agent.open("level-button", NEXT)]] },
  whole: {
    name: "1, 2 and 3 in a row",
    step: 0,
    first: () => {},
    then: [
      [6, "The circuit comes", (agent) => agent.open("level", undefined)],
      [20, "The steps come", (agent) => agent.write(STEPS)],
    ],
  },
};

const OPENED: Readonly<Record<Exclude<ProjectId, "level">, Moment>> = {
  reach: { name: "All is there", first: (agent) => agent.open("reach", REACH) },
  lamp: { name: "All is there", empty: "hide", first: (agent) => agent.open("lamp", undefined) },
  "lamp-perf": { name: "All is there", empty: "hide", first: (agent) => agent.open("lamp-perf", undefined) },
};

const expose = (state: { get: () => unknown }) => Object.assign(window, { orbeViewer: { get: state.get } });

/** One moment, played from its start. */
function Play({ moment, story, says }: { moment: Moment; story: Story | undefined; says: (text: string) => void }) {
  const [stands, setStands] = useState<Stands>({ guide: undefined, held: null });
  const [view, setView] = useState<View>(moment.view ?? "look");
  const [agent, setAgent] = useState<Agent | null>(null);
  useEffect(() => {
    if (moment.step !== undefined) keep(moment.step);
    const made = new Agent(setStands);
    Object.assign(window, { trialAgent: made });
    moment.first(made);
    setAgent(made);
    const from = performance.now();
    const left = [...(moment.then ?? [])];
    const tick = () => {
      const now = (performance.now() - from) / 1000;
      const [next] = left;
      if (next === undefined) return says("");
      if (now >= next[0]) {
        next[2](made);
        left.shift();
      } else says(`${next[1]} in ${Math.ceil(next[0] - now)} s`);
    };
    const timer = window.setInterval(tick, 250);
    return () => {
      window.clearInterval(timer);
      says("");
      made.close();
    };
  }, [moment, says]);
  return agent === null ? null : <Viewer guide={stands.guide} held={stands.held} onBusy={agent.setBusy} onCreated={expose} onView={setView} source={agent} story={story} view={view} />;
}

function App() {
  const [id, setId] = useState(() => {
    const asked = new URLSearchParams(window.location.search).get("moment") ?? "all";
    return asked in MOMENTS ? asked : "all";
  });
  const [project, setProject] = useState<ProjectId>(projectNow);
  const [round, setRound] = useState(0);
  const [says, setSays] = useState("");
  const { level } = useWays();
  const moment = project === "level" ? (MOMENTS[id] as Moment) : OPENED[project];
  setWays({ empty: moment.empty ?? "say" });
  return (
    <>
      <Strip
        place="viewer.html"
        project={project}
        setProject={(next) => {
          setProject(next);
          setId("all");
          setRound(round + 1);
        }}
      >
        {project !== "level" ? null : <select
          aria-label="Moment"
          onChange={(event) => {
            note({ moment: event.target.value });
            setId(event.target.value);
            setRound(round + 1);
          }}
          value={id}
        >
          {Object.entries(MOMENTS).map(([key, { name }]) => (
            <option key={key} value={key}>
              {name}
            </option>
          ))}
        </select>}
        <button onClick={() => setRound(round + 1)} title="Play this moment again" type="button">
          ↻
        </button>
        <span className="says">{says}</span>
      </Strip>
      <div style={{ flex: 1, minHeight: 0 }}>
        <Play key={`${id} ${round}`} moment={moment} says={setSays} story={level === "2" ? STORIES[project] : undefined} />
      </div>
    </>
  );
}

const url = sessionUrl(window.location);
const live: SessionSource | null = url === null ? null : websocketSource(() => new WebSocket(url));
createRoot(document.getElementById("root") as HTMLElement).render(<StrictMode>{live === null ? <App /> : <Viewer guide={STEPS} onCreated={expose} source={live} />}</StrictMode>);
