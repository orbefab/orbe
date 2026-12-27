import "./no-eval";
import "./fonts";
import "./index.css";
import { App, type McpUiHostContext } from "@modelcontextprotocol/ext-apps";
import { type Ref, type SceneMessage, type SessionSource, Viewer, type ViewerHost } from "@orbe/viewer";
import { instanceAt } from "@orbe/viewer/refs";
import { type ReactNode, useCallback, useEffect, useMemo, useState } from "react";
import { createRoot } from "react-dom/client";
import { connect, pageLink, straight, throughApp } from "./roads";
import { roadSource } from "./source";

/** How tall the card is for its width, in CSS px. It shows a whole breadboard and the bar. */
const cardHeight = (width: number) => Math.round(Math.min(480, Math.max(380, width * 0.6)));
/** How often a view whose circuit stopped looks for it, so it comes back when an agent opens it again. */
const LOOK_MS = 2000;

const app = new App({ name: "orbe viewer", version: "0.0.0-trial" }, { availableDisplayModes: ["inline", "fullscreen"] }, { autoResize: false });

let inSight = true;
new IntersectionObserver(([entry]) => {
  inSight = entry?.isIntersecting ?? true;
}).observe(document.documentElement);

interface Shown {
  readonly circuit: string;
  readonly name: string;
}

function useHost(): McpUiHostContext {
  const [context, setContext] = useState<McpUiHostContext>(() => app.getHostContext() ?? {});
  useEffect(() => {
    const follow = () => setContext({ ...app.getHostContext() });
    app.addEventListener("hostcontextchanged", follow);
    return () => app.removeEventListener("hostcontextchanged", follow);
  }, []);
  return context;
}

/** The part as the model reads it, such as `@r1 (resistor-axial)`. */
function named(scene: SceneMessage | null, ref: Ref): string {
  const type = scene === null ? undefined : instanceAt(scene, ref.slice(1).split("."))?.instance.part;
  return type === undefined ? ref : `${ref} (${type})`;
}

const Said = ({ children }: { children: ReactNode }) => <p className="m-0 grid h-full place-items-center whitespace-pre-wrap p-6 text-center font-orbe text-(--app-muted) text-sm">{children}</p>;

function Circuit({ circuit, name }: Shown) {
  const host = useHost();
  const [session, setSession] = useState<{ source: SessionSource; key: number } | null>(null);
  const [gone, setGone] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const join = useCallback(
    async (running: boolean) => {
      const connected = await connect(app, circuit, running);
      if (connected === null) return;
      const road = (await straight(connected, app)) ?? throughApp(connected, app, () => inSight && !document.hidden);
      const source = roadSource(road, (now) => void app.sendLog({ level: "info", logger: "orbe viewer", data: now }).catch(() => {}));
      source.subscribe((message) => {
        if (message.type === "closed") setGone(true);
      });
      setGone(false);
      setError(null);
      setSession((was) => ({ source, key: (was?.key ?? 0) + 1 }));
    },
    [circuit],
  );
  useEffect(() => {
    join(false).catch((failed: unknown) => setError(failed instanceof Error ? failed.message : String(failed)));
  }, [join]);
  useEffect(() => {
    if (session === null) return;
    app.onteardown = () => {
      session.source.close();
      return {};
    };
    return () => session.source.close();
  }, [session]);
  useEffect(() => {
    if (!gone) return;
    let busy = false;
    const timer = setInterval(() => {
      if (busy || !inSight || document.hidden) return;
      busy = true;
      join(true)
        .catch(() => {})
        .finally(() => {
          busy = false;
        });
    }, LOOK_MS);
    return () => clearInterval(timer);
  }, [gone, join]);

  const roomy = host.displayMode === "fullscreen";
  const canGrow = host.availableDisplayModes?.includes("fullscreen") === true;
  const viewer = useMemo<ViewerHost>(() => {
    let scene: SceneMessage | null = null;
    let told = false;
    session?.source.subscribe((message) => {
      if (message.type === "scene") scene = message;
    });
    const can = app.getHostCapabilities();
    return {
      full: canGrow ? { on: roomy, toggle: () => void app.requestDisplayMode({ mode: roomy ? "inline" : "fullscreen" }).catch(() => {}) } : null,
      openPage:
        can?.openLinks === undefined
          ? null
          : () =>
              void pageLink(app, circuit)
                .then((url) => (url === null ? undefined : app.openLink({ url })))
                .catch(() => {}),
      onSelect: (part) => {
        if (can?.updateModelContext === undefined || (part === null && !told)) return;
        told = part !== null;
        const content = part === null ? [] : [{ type: "text" as const, text: `In orbe's view of the circuit ${name}, the person has selected ${named(scene, part)}. "This" or "this part" means it.` }];
        app.updateModelContext({ content }).catch(() => {});
      },
    };
  }, [canGrow, circuit, name, roomy, session]);

  if (error !== null) return <Said>{error}</Said>;
  if (session === null) return <Said>Opening {name}…</Said>;
  return (
    <>
      <Viewer host={viewer} key={session.key} source={session.source} />
      {gone ? (
        <button
          className="-translate-x-1/2 fixed bottom-4 left-1/2 z-50 min-h-10 rounded-full bg-orbe-accent px-5 font-orbe font-semibold text-black text-sm"
          onClick={() => void join(false).catch(() => {})}
          type="button"
        >
          Start it again
        </button>
      ) : null}
    </>
  );
}

function theme(): void {
  const wanted = app.getHostContext()?.theme;
  if (wanted === undefined) return;
  document.documentElement.classList.toggle("light", wanted === "light");
  document.documentElement.classList.toggle("dark", wanted === "dark");
}

let short = false;
/** Asks for the card's height, again when the card's width changes. In full screen the app decides. */
function fit(): void {
  if (app.getHostContext()?.displayMode === "fullscreen") return;
  void app.sendSizeChanged({ height: short ? 120 : cardHeight(window.innerWidth) }).catch(() => {});
}

const box = document.getElementById("root");
if (box === null) throw new Error("the page has no #root");
const root = createRoot(box);
app.addEventListener("hostcontextchanged", () => {
  theme();
  fit();
});
app.addEventListener("toolresult", (result) => {
  const shown = result.structuredContent as unknown as Shown | undefined;
  short = result.isError === true || typeof shown?.circuit !== "string";
  fit();
  if (short || shown === undefined) {
    const said = result.content?.find((each) => each.type === "text");
    root.render(<Said>{said?.type === "text" ? said.text : "The circuit did not open."}</Said>);
    return;
  }
  root.render(<Circuit circuit={shown.circuit} name={shown.name} />);
});
await app.connect();
theme();
fit();
