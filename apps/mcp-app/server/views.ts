// One open view of a circuit: its own WebSocket to the session, as a browser tab has, so a view that
// goes away lets go of what it held. What it receives goes straight on to the page's own WebSocket,
// or waits here for the page to collect through the app's tool calls.
import { randomBytes } from "node:crypto";
import { get as httpGet } from "node:http";
import WebSocket from "ws";
import type { Address, Circuit } from "./orbe.ts";

/** A view nobody has read from for this long is gone. */
const GONE_MS = 30_000;

interface Frame {
  readonly type: "frame";
  readonly screens?: readonly (object | null)[];
  readonly serial?: unknown;
  readonly network?: unknown;
}

/** `next` in place of the frame that waits, with each screen `next` does not carry. */
function newest(waiting: string, next: string): string {
  if (!waiting.includes('"screens":')) return next;
  const older = (JSON.parse(waiting) as Frame).screens ?? [];
  const frame = JSON.parse(next) as Frame;
  const newer = frame.screens ?? older.map(() => null);
  return JSON.stringify({ ...frame, screens: newer.map((screen, k) => screen ?? older[k] ?? null) });
}

const isFrame = (text: string) => text.includes('"type":"frame"') && !text.startsWith('{"built"');
const hasLines = (text: string) => text.includes('"serial":') || text.includes('"network":');

export class View {
  readonly id = randomBytes(32).toString("hex");
  readonly circuit: Circuit;
  /** The page's own origin, as the app that shows it told this server. */
  readonly origin: string;
  /** Counts what each road carried, for the trial. */
  frames = 0;
  readonly #address: Address;
  readonly #ended: () => void;
  #session: WebSocket | null = null;
  #out: ((text: string) => void) | null = null;
  #queue: string[] = [];
  #wake: (() => void) | null = null;
  #timer: NodeJS.Timeout | undefined;

  constructor(circuit: Circuit, address: Address, origin: string, ended: () => void) {
    this.circuit = circuit;
    this.origin = origin;
    this.#address = address;
    this.#ended = ended;
    this.#touch();
  }

  /** Opens the way to the session. The same call again starts over, as a page that reconnects does. */
  join(out: ((text: string) => void) | null): void {
    this.#session?.removeAllListeners();
    this.#session?.on("error", () => {});
    this.#session?.close();
    this.#queue = [];
    this.#out = out;
    const { host, token } = this.#address;
    const session = new WebSocket(`ws://${host}/session?t=${token}`, { origin: `http://${host}`, maxPayload: 64 << 20 });
    this.#session = session;
    session.on("message", (data) => this.#deliver(String(data)));
    let told = false;
    const closed = () => {
      if (told) return;
      told = true;
      this.#deliver(JSON.stringify({ type: "closed", reason: "It stopped." }));
    };
    session.on("error", closed);
    session.on("close", closed);
    this.#touch();
  }

  get joined(): boolean {
    return this.#session !== null;
  }

  #deliver(text: string): void {
    if (isFrame(text)) this.frames += 1;
    if (this.#out !== null) {
      this.#out(text);
      return;
    }
    const last = this.#queue.length - 1;
    const waiting = this.#queue[last];
    if (waiting !== undefined && isFrame(text) && isFrame(waiting) && !hasLines(waiting)) {
      this.#queue[last] = newest(waiting, text);
    } else {
      this.#queue.push(text);
    }
    this.#wake?.();
  }

  send(text: string): void {
    this.#touch();
    const session = this.#session;
    if (session === null) return;
    if (session.readyState === WebSocket.OPEN) session.send(text);
    else if (session.readyState === WebSocket.CONNECTING) session.once("open", () => session.send(text));
  }

  /** What arrived since the last call, waiting up to `ms` for something to. */
  async collect(ms: number): Promise<string[]> {
    this.#touch();
    if (this.#session === null) this.join(null);
    if (this.#queue.length === 0 && ms > 0) {
      await new Promise<void>((resolve) => {
        const timer = setTimeout(resolve, ms);
        this.#wake = () => {
          clearTimeout(timer);
          resolve();
        };
      });
      this.#wake = null;
    }
    this.#touch();
    return this.#queue.splice(0);
  }

  /** A part's model, from the listener that serves the session's page. It serves only what the scene names. */
  model(path: string): Promise<Buffer | null> {
    this.#touch();
    const [hostname, port] = this.#address.host.split(":");
    return new Promise((resolve, reject) => {
      httpGet({ hostname, port, path, headers: { host: this.#address.host } }, (response) => {
        const parts: Buffer[] = [];
        response.on("data", (part: Buffer) => parts.push(part));
        response.on("end", () => resolve(response.statusCode === 200 ? Buffer.concat(parts) : null));
      }).on("error", reject);
    });
  }

  #touch(): void {
    clearTimeout(this.#timer);
    this.#timer = setTimeout(() => (this.#out === null ? this.end() : this.#touch()), GONE_MS);
    this.#timer.unref();
  }

  /** The page's WebSocket closed. It may come back within the time a view is kept. */
  leave(): void {
    this.#session?.removeAllListeners();
    this.#session?.on("error", () => {});
    this.#session?.close();
    this.#session = null;
    this.#out = null;
    this.#touch();
  }

  end(): void {
    clearTimeout(this.#timer);
    this.leave();
    clearTimeout(this.#timer);
    this.#wake?.();
    this.#ended();
  }
}
