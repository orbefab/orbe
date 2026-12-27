import "../../view/no-eval";
import "./index.css";
import type { McpUiDisplayMode, McpUiHostContext } from "@modelcontextprotocol/ext-apps/app-bridge";
import type { CallToolResult, Client } from "@modelcontextprotocol/client";
import { ArrowDownToLine, ArrowUp, Check, ChevronRight, Expand, Moon, Plus, Sun, Wrench } from "lucide-react";
import { type ReactNode, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import type { Pace } from "../../view/source";
import { type Line, TALKS, type Talk } from "./chat";
import { type Page, readPage, type Settings, show, type Shown, startServer, type Theme } from "./host";

/** Where a view is. An app reports both the side and the whole window as `fullscreen`. */
type Place = "card" | "side" | "full";
/** Narrower than this, there is no room for a view beside the chat. */
const SIDE_PX = 900;

type Item =
  | { readonly kind: "asks" | "says"; readonly text: string }
  | { readonly kind: "ran"; readonly name: string; readonly input: string; readonly said: string | null; readonly failed?: boolean }
  | { readonly kind: "view"; readonly circuit: string; readonly title: string; readonly page: Page; readonly input: Record<string, unknown>; readonly result: CallToolResult };

const query = new URLSearchParams(location.search);
const START: Settings = {
  rules: (["may-reach", "strict", "through-app"] as const).find((each) => each === query.get("rules")) ?? "may-reach",
  lag: Number(query.get("lag") ?? 0),
  inTurn: query.has("in-turn"),
  tells: !query.has("silent"),
};

const ICON = "grid size-8 shrink-0 place-items-center rounded-lg text-quiet hover:bg-soft hover:text-ink";

function IconButton({ name, act, children }: { name: string; act: () => void; children: ReactNode }) {
  return (
    <button aria-label={name} className={ICON} onClick={act} title={name} type="button">
      {children}
    </button>
  );
}

const ThemeButton = ({ theme, setTheme }: { theme: Theme; setTheme: (theme: Theme) => void }) => (
  <IconButton act={() => setTheme(theme === "dark" ? "light" : "dark")} name={theme === "dark" ? "Light" : "Dark"}>
    {theme === "dark" ? <Sun className="size-4" /> : <Moon className="size-4" />}
  </IconButton>
);

interface FrameProps {
  readonly client: Client;
  readonly item: Extract<Item, { kind: "view" }>;
  readonly settings: Settings;
  readonly theme: Theme;
  readonly setTheme: (theme: Theme) => void;
  readonly place: Place;
  readonly setPlace: (place: Place) => void;
  readonly onSelected: (text: string | null) => void;
  readonly onPace: (pace: Pace) => void;
}

/** The view in its frame. It moves between the card, the side and the whole window by style alone,
 * since a frame that changes its place in the page loads again. */
function ViewFrame({ client, item, settings, theme, setTheme, place, setPlace, onSelected, onPace }: FrameProps) {
  const frame = useRef<HTMLIFrameElement>(null);
  const box = useRef<HTMLDivElement>(null);
  const shown = useRef<Shown | null>(null);
  const [height, setHeight] = useState(400);
  const now = useRef({ place, setPlace, onSelected, onPace });
  now.current = { place, setPlace, onSelected, onPace };

  const context = useCallback((): McpUiHostContext => {
    const { clientWidth = 0, clientHeight = 0 } = box.current ?? {};
    const mode: McpUiDisplayMode = place === "card" ? "inline" : "fullscreen";
    return {
      theme,
      displayMode: mode,
      availableDisplayModes: ["inline", "fullscreen"],
      containerDimensions: mode === "inline" ? { width: clientWidth, maxHeight: 2000 } : { width: clientWidth, height: clientHeight },
      platform: "web",
      locale: navigator.language,
    };
  }, [place, theme]);
  const first = useRef(context);
  first.current = context;

  useEffect(() => {
    const at = frame.current;
    if (at === null) return;
    let left = false;
    void show(at, client, item.page, settings, first.current(), item.input, item.result, {
      size: setHeight,
      mode: (wanted) => {
        now.current.setPlace(wanted === "inline" ? "card" : window.innerWidth < SIDE_PX ? "full" : "side");
        return wanted;
      },
      selected: (text) => now.current.onSelected(text),
      pace: (data) => now.current.onPace(data as Pace),
    }).then((view) => {
      if (left) view.close();
      else {
        shown.current = view;
        view.update(first.current());
      }
    });
    return () => {
      left = true;
      shown.current?.close();
    };
  }, [client, item, settings]);
  useLayoutEffect(() => {
    const tell = () => shown.current?.update(context());
    tell();
    const observer = new ResizeObserver(tell);
    if (box.current !== null) observer.observe(box.current);
    return () => observer.disconnect();
  }, [context]);

  const apart = place !== "card";
  return (
    <div className="my-1" data-testid="card" style={{ height: apart ? 96 : height }}>
      {apart ? (
        <button className="flex h-full w-full flex-col items-center justify-center gap-2 rounded-2xl border border-line border-dashed text-quiet text-sm hover:bg-soft" onClick={() => setPlace("card")} type="button">
          <ArrowDownToLine className="size-5" />
          {item.title} is open {place === "side" ? "beside the chat" : "in full"}. Bring it back here.
        </button>
      ) : null}
      <div
        className={
          place === "card"
            ? "h-full overflow-hidden rounded-2xl border border-line"
            : `fixed top-0 right-0 bottom-0 z-40 flex flex-col border-line bg-page ${place === "side" ? "w-[46vw] border-l" : "left-0"}`
        }
        data-place={place}
        data-testid="view"
      >
        {apart ? (
          <div className="flex h-12 shrink-0 items-center gap-1 border-line border-b px-3">
            <span className="mr-auto truncate font-medium text-sm">{item.title}</span>
            <ThemeButton setTheme={setTheme} theme={theme} />
            {window.innerWidth < SIDE_PX ? null : (
              <IconButton act={() => setPlace(place === "side" ? "full" : "side")} name={place === "side" ? "Fill the window" : "Beside the chat"}>
                <Expand className="size-4" />
              </IconButton>
            )}
            <IconButton act={() => setPlace("card")} name="Back to the chat">
              <ArrowDownToLine className="size-4" />
            </IconButton>
          </div>
        ) : null}
        <div className={apart ? "min-h-0 flex-1" : "h-full"} ref={box}>
          <iframe className="block size-full border-0" ref={frame} title={`${item.title}, live`} />
        </div>
      </div>
    </div>
  );
}

function Ran({ item }: { item: Extract<Item, { kind: "ran" }> }) {
  return (
    <details className="group text-quiet text-sm" data-testid="ran">
      <summary className="flex w-fit cursor-pointer list-none items-center gap-2 rounded-lg py-1 hover:text-ink">
        {item.said === null ? <span className="size-4 animate-spin rounded-full border-2 border-line border-t-quiet" /> : item.failed === true ? <Wrench className="size-4" /> : <Check className="size-4" />}
        <span>{item.name}</span>
        <ChevronRight className="size-3.5 transition-transform group-open:rotate-90" />
      </summary>
      <pre className="mt-1 max-h-60 overflow-auto whitespace-pre-wrap rounded-xl bg-soft p-3 font-mono text-xs leading-relaxed">
        {item.input}
        {item.said === null ? "" : `\n\n${item.said}`}
      </pre>
    </details>
  );
}

const textOf = (result: CallToolResult) => (result.content ?? []).flatMap((each) => (each.type === "text" ? [each.text] : [])).join("\n");

function Chat({ talk, client, settings, theme, setTheme, onPace }: { talk: Talk; client: Client; settings: Settings; theme: Theme; setTheme: (theme: Theme) => void; onPace: (pace: Pace) => void }) {
  const [items, setItems] = useState<readonly Item[]>([]);
  const [said, setSaid] = useState<ReadonlySet<string>>(new Set());
  const [busy, setBusy] = useState(false);
  const [selected, setSelected] = useState<string | null>(null);
  const [place, setPlace] = useState<Place>("card");
  const end = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (items.length > 0) end.current?.scrollIntoView({ block: "end", behavior: "smooth" });
  }, [items]);

  const say = async (line: Line) => {
    setBusy(true);
    setSaid((was) => new Set(was).add(line.id));
    const add = (item: Item) => setItems((was) => [...was, item]);
    const swap = (item: Item) => setItems((was) => [...was.slice(0, -1), item]);
    const pause = () => new Promise((resolve) => setTimeout(resolve, 350));
    add({ kind: "asks", text: line.asks });
    await pause();
    if (line.first !== undefined) add({ kind: "says", text: line.first });
    let last = "";
    try {
      for (const run of line.runs) {
        if ("edit" in run) {
          await fetch(`/edit/${talk.circuit}`, { method: "POST" });
          add({ kind: "ran", name: `Edited ${run.edit}`, input: "The trial changes the file here, as an AI would with its own tools.", said: "" });
          await pause();
          continue;
        }
        const input = { circuit: talk.circuit };
        const ran = { kind: "ran" as const, name: `orbe: ${run.tool}`, input: JSON.stringify(input) };
        add({ ...ran, said: null });
        const result = (await client.callTool({ name: run.tool, arguments: input })) as CallToolResult;
        last = textOf(result);
        swap({ ...ran, said: last, failed: result.isError === true });
        if (run.tool === "show_circuit" && result.isError !== true) add({ kind: "view", circuit: talk.circuit, title: talk.title, page: await readPage(client, run.tool), input, result });
      }
      add({ kind: "says", text: line.says(last, selected) });
    } catch (error) {
      add({ kind: "says", text: `The trial stopped here: ${error instanceof Error ? error.message : String(error)}` });
    }
    setBusy(false);
  };

  const offered = talk.lines.filter(({ id, after, needsSelection }) => (after === undefined ? !said.has(id) : said.has(after)) && (needsSelection !== true || selected !== null) && !(id === "change" && said.has(id)));
  return (
    <main className={`flex min-h-0 flex-1 flex-col ${place === "side" ? "mr-[46vw]" : ""}`}>
      <div className="min-h-0 flex-1 overflow-y-auto">
        <div className="mx-auto flex min-h-full max-w-3xl flex-col gap-4 px-4 py-6">
          {items.length === 0 ? (
            <div className="m-auto max-w-md text-center">
              <h1 className="m-0 font-medium text-2xl">{talk.title}</h1>
              <p className="mt-2 mb-0 text-quiet">Pick the first line below. The circuit that opens in the chat is real and runs on this computer.</p>
            </div>
          ) : null}
          {items.map((item, k) => {
            const key = `${talk.circuit}-${k}`;
            if (item.kind === "ran") return <Ran item={item} key={key} />;
            if (item.kind === "view")
              return <ViewFrame client={client} item={item} key={key} onPace={onPace} onSelected={setSelected} place={place} setPlace={setPlace} settings={settings} setTheme={setTheme} theme={theme} />;
            if (item.kind === "asks")
              return (
                <p className="m-0 max-w-[80%] self-end rounded-2xl bg-soft px-4 py-2.5" key={key}>
                  {item.text}
                </p>
              );
            return (
              <p className="m-0 whitespace-pre-wrap leading-relaxed" data-testid="says" key={key}>
                {item.text}
              </p>
            );
          })}
          <div ref={end} />
        </div>
      </div>
      <div className="mx-auto w-full max-w-3xl shrink-0 px-4 pb-4">
        <div className="rounded-2xl border border-line bg-panel p-3 shadow-sm">
          {selected === null ? null : (
            <p className="m-0 mb-2 w-fit max-w-full truncate rounded-lg bg-soft px-2.5 py-1 text-xs" data-testid="selected" title={selected}>
              From the view: {/has selected (.+?)\. /.exec(selected)?.[1] ?? selected}
            </p>
          )}
          <div className="flex flex-col gap-1.5">
            {offered.map((line) => (
              <button className="group flex items-center gap-2 rounded-xl px-3 py-2 text-left text-sm hover:bg-soft disabled:opacity-50" data-testid={`say-${line.id}`} disabled={busy} key={line.id} onClick={() => void say(line)} type="button">
                <span className="mr-auto">{line.asks}</span>
                <ArrowUp className="size-4 shrink-0 text-quiet group-hover:text-ink" />
              </button>
            ))}
          </div>
          <p className="m-0 mt-2 px-3 text-quiet text-xs">No AI is connected. These lines and the answers are written beforehand. The tools and the circuit are real.</p>
        </div>
      </div>
    </main>
  );
}

/** Puts the circuit back as it was before a chat changed it. */
async function fresh(client: Client, circuit: string): Promise<void> {
  await fetch(`/edit/${circuit}/back`, { method: "POST" });
  await client.callTool({ name: "reopen_circuit", arguments: { circuit } });
}

function Trial() {
  const [client, setClient] = useState<Client | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const [talk, setTalk] = useState<Talk>(() => TALKS.find(({ circuit }) => circuit === query.get("circuit")) ?? (TALKS[0] as Talk));
  const start = useRef(talk);
  const [run, setRun] = useState(0);
  const [settings, setSettings] = useState<Settings>(START);
  const [theme, setTheme] = useState<Theme>(() => (query.get("theme") as Theme | null) ?? (matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light"));
  const [pace, setPace] = useState<Pace | null>(null);
  useLayoutEffect(() => {
    document.documentElement.classList.toggle("dark", theme === "dark");
  }, [theme]);
  useEffect(() => {
    startServer()
      .then(async (server) => {
        await fresh(server, start.current.circuit);
        setClient(server);
      })
      .catch((error: Error) => setFailed(error.message));
  }, []);
  const again = (next: Talk) => {
    if (client === null) return;
    void fresh(client, next.circuit).then(() => {
      setPace(null);
      setTalk(next);
      setRun((was) => was + 1);
    });
  };
  const through = settings.rules === "through-app";
  return (
    <div className="flex h-full flex-col">
      <header className="flex h-12 shrink-0 items-center gap-2 border-line border-b px-3 text-sm">
        <nav aria-label="Circuits" className="flex min-w-0 gap-1 overflow-x-auto">
          {TALKS.map((each) => (
            <button aria-pressed={each === talk} className="shrink-0 rounded-lg px-2.5 py-1.5 text-quiet hover:bg-soft aria-pressed:bg-soft aria-pressed:text-ink" data-testid={`talk-${each.circuit}`} key={each.circuit} onClick={() => again(each)} type="button">
              {each.title}
            </button>
          ))}
        </nav>
        <IconButton act={() => again(talk)} name="Start this chat again">
          <Plus className="size-4" />
        </IconButton>
        <span className="ml-auto hidden text-quiet text-xs tabular-nums md:inline" data-testid="pace">
          {pace === null ? "" : `${pace.frames} pictures a second${pace.picture === undefined ? "" : `, ${Math.round(pace.picture)} ms from press to picture`}`}
        </span>
        <button
          aria-pressed={through}
          className="hidden shrink-0 rounded-lg border border-line px-2.5 py-1 text-xs hover:bg-soft sm:block"
          data-testid="road"
          onClick={() => {
            setSettings((was) => ({ ...was, rules: through ? "may-reach" : "through-app" }));
            again(talk);
          }}
          title="Some apps let a view talk to this computer. The others pass everything on as tool calls. Press to try the other kind."
          type="button"
        >
          {through ? "App passes everything on" : "View may reach this computer"}
        </button>
        <ThemeButton setTheme={setTheme} theme={theme} />
      </header>
      {client === null ? <p className="m-auto text-quiet">{failed ?? "Starting orbe…"}</p> : <Chat client={client} key={`${talk.circuit}-${run}`} onPace={setPace} settings={settings} setTheme={setTheme} talk={talk} theme={theme} />}
    </div>
  );
}

const root = document.getElementById("root");
if (root === null) throw new Error("the page has no #root");
createRoot(root).render(<Trial />);
