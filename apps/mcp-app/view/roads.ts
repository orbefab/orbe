// The two ways from this page to the circuit. Straight: a WebSocket to orbe's own listener on this
// computer, where the app lets a page do that. Through the app: tool calls the app passes on to orbe,
// which every app that shows MCP Apps has.
import type { App } from "@modelcontextprotocol/ext-apps";

export interface Connected {
  readonly view: string;
  /** Where orbe listens, or null when it could not. */
  readonly direct: string | null;
}

export interface Road {
  readonly kind: "straight" | "through the app";
  /** Starts the messages. `ended` hears once when they stop for good. */
  start(message: (text: string) => void, ended: () => void): void;
  send(text: string): void;
  model(path: string): Promise<ArrayBuffer>;
  close(): void;
}

/** How long the straight road has to open before the page takes the other. */
const OPEN_MS = 1500;
const RETRY_MS = 500;
const RETRIES = 6;
/** The page asks for news at most this often while the circuit plays. A press never waits for it. */
const PULL_MS = 1000 / 30;
/** Out of sight, it asks this often. */
const HIDDEN_MS = 1000;
/** How long a call waits for news: long where the app passes on calls side by side, short where a
 * waiting call would hold up a press. */
const WAIT_MS = { apart: 8000, inTurn: 100 } as const;

async function call<T>(app: App, name: string, args: Record<string, unknown>): Promise<T> {
  const result = await app.callServerTool({ name, arguments: args });
  if (result.isError === true) {
    const said = result.content?.find((each) => each.type === "text");
    throw new Error(said?.type === "text" ? said.text : `${name} failed`);
  }
  return (result.structuredContent ?? {}) as T;
}

/** Asks orbe for a view of `circuit`, or null when `running` is asked for and it does not run. */
export async function connect(app: App, circuit: string, running: boolean): Promise<Connected | null> {
  const got = await call<{ running: boolean } & Connected>(app, "viewer_connect", { circuit, origin: window.origin, running });
  return got.running ? got : null;
}

export const pageLink = async (app: App, circuit: string) => (await call<{ link: string | null }>(app, "viewer_link", { circuit })).link;

/** The straight road, or null when the app or the browser is in the way. */
export async function straight({ view, direct }: Connected, app: App): Promise<Road | null> {
  if (direct === null) return null;
  // An app that says which addresses it allows spares the page a refused try.
  const allowed = app.getHostCapabilities()?.sandbox?.csp;
  if (allowed !== undefined && allowed.connectDomains?.some((each) => each.startsWith(direct)) !== true) return null;
  const open = () => new WebSocket(`${direct.replace("http", "ws")}/view?v=${view}`);
  let socket: WebSocket;
  try {
    socket = open();
  } catch {
    return null;
  }
  const early: string[] = [];
  socket.onmessage = ({ data }) => early.push(String(data));
  const opened = await new Promise<boolean>((resolve) => {
    const timer = setTimeout(() => resolve(false), OPEN_MS);
    socket.onopen = () => {
      clearTimeout(timer);
      resolve(true);
    };
    socket.onclose = () => {
      clearTimeout(timer);
      resolve(false);
    };
  });
  if (!opened) {
    socket.onmessage = null;
    socket.close();
    return null;
  }
  let over = false;
  return {
    kind: "straight",
    start(message, ended) {
      let left = RETRIES;
      const follow = () => {
        socket.onmessage = ({ data }) => {
          left = RETRIES;
          message(String(data));
        };
        socket.onclose = () => {
          if (over) return;
          if (left === 0) {
            ended();
            return;
          }
          left -= 1;
          setTimeout(() => {
            if (over) return;
            socket = open();
            follow();
          }, RETRY_MS);
        };
      };
      follow();
      for (const text of early.splice(0)) message(text);
    },
    send(text) {
      if (socket.readyState === WebSocket.OPEN) socket.send(text);
    },
    async model(path) {
      const response = await fetch(`${direct}/model/${view}${path}`);
      if (!response.ok) throw new Error(`${path}: ${response.status}`);
      return response.arrayBuffer();
    },
    close() {
      over = true;
      socket.close();
    },
  };
}

async function unpacked(pieces: readonly string[]): Promise<ArrayBuffer> {
  const blob = new Blob(pieces.map((piece) => Uint8Array.from(atob(piece), (c) => c.charCodeAt(0))));
  return new Response(blob.stream().pipeThrough(new DecompressionStream("gzip"))).arrayBuffer();
}

/** The road through the app. `seen` says whether the page is in sight. */
export function throughApp({ view }: Connected, app: App, seen: () => boolean): Road {
  let over = false;
  let apart: boolean | undefined;
  let rest: (() => void) | null = null;
  const pull = (wait_ms: number) => call<{ messages: string[] }>(app, "viewer_pull", { view, wait_ms });
  const push = (commands: readonly string[]) => call(app, "viewer_push", { view, commands });
  /** Whether a short call comes back while a long one waits. */
  const probe = async (hear: (messages: readonly string[]) => void) => {
    let waiting = true;
    const long = pull(400).then(({ messages }) => {
      waiting = false;
      hear(messages);
      return messages.length > 0;
    });
    await push([]);
    const overtook = waiting;
    // News that cut the wait short proves nothing.
    if (overtook || !(await long)) apart = overtook;
    await long;
  };
  return {
    kind: "through the app",
    start(message, ended) {
      const run = async () => {
        let failed = 0;
        let idle = false;
        while (!over) {
          const from = performance.now();
          try {
            const hear = (messages: readonly string[]) => {
              idle = messages.length === 0;
              if (!over) for (const text of messages) message(text);
            };
            if (idle && apart === undefined) await probe(hear);
            else hear((await pull(apart === true ? WAIT_MS.apart : WAIT_MS.inTurn)).messages);
            failed = 0;
          } catch {
            failed += 1;
            if (failed > RETRIES) {
              if (!over) ended();
              return;
            }
            await new Promise((resolve) => setTimeout(resolve, RETRY_MS));
          }
          const left = (seen() ? PULL_MS : HIDDEN_MS) - (performance.now() - from);
          if (left > 0) {
            await new Promise<void>((resolve) => {
              rest = resolve;
              setTimeout(resolve, left);
            });
            rest = null;
          }
        }
      };
      void run();
    },
    send(text) {
      push([text]).then(
        () => rest?.(),
        () => {},
      );
    },
    async model(path) {
      const piece = (k: number) => call<{ pieces: number; gzip: string }>(app, "viewer_model", { view, path, piece: k });
      const first = await piece(0);
      const others = await Promise.all(Array.from({ length: first.pieces - 1 }, (_, k) => piece(k + 1)));
      return unpacked([first, ...others].map(({ gzip }) => gzip));
    },
    close() {
      over = true;
      rest?.();
    },
  };
}
