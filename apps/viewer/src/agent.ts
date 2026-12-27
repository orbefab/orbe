// Stands in for the agent and for what orbe would do with its work: it opens a circuit, sends the
// building steps, and changes the circuit later. A new circuit waits while the person is in the
// middle of something. It is the trial's, not the viewer's.
import { type Command, type Guide, loadBlock, type Reply, type SessionSource, type ToViewer, workerSource } from "@orbe/viewer";

export interface Stands {
  readonly guide: Guide | undefined;
  readonly held: { readonly guide: Guide | undefined; readonly take: () => void } | null;
}

const base = (path: string) => new URL(path, document.baseURI);

export class Agent implements SessionSource {
  private inner: SessionSource | null = null;
  private next: SessionSource | null = null;
  private readonly listeners = new Map<(message: ToViewer) => void, () => void>();
  private busy = false;
  private closed = false;
  private stands: Stands = { guide: undefined, held: null };

  constructor(private readonly tell: (stands: Stands) => void) {}

  private put(stands: Partial<Stands>) {
    this.stands = { ...this.stands, ...stands };
    if (!this.closed) this.tell(this.stands);
  }

  /** `orbe open`: the circuit `block`, with its steps when it has some. */
  open(block: string, guide: Guide | undefined): void {
    this.next?.close();
    const made = workerSource(
      () => new Worker(base("orbe-wasm/worker.js"), { type: "module" }),
      () => loadBlock(base("registry/index.json"), block),
    );
    this.next = made;
    let here = false;
    const off = made.subscribe((message) => {
      if (message.type !== "scene" || here) return;
      here = true;
      queueMicrotask(() => {
        off();
        if (this.next !== made) return;
        if (this.busy && this.inner !== null) this.put({ held: { guide, take: () => this.swap(made, guide) } });
        else this.swap(made, guide);
      });
    });
  }

  /** The steps come for the circuit that is there, or for the one that waits. */
  write(guide: Guide): void {
    const { held } = this.stands;
    if (held === null) this.put({ guide });
    else {
      const made = this.next as SessionSource;
      this.put({ held: { guide, take: () => this.swap(made, guide) } });
    }
  }

  private swap(made: SessionSource, guide: Guide | undefined): void {
    if (this.next !== made) return;
    const first = this.inner === null;
    this.inner?.close();
    this.inner = made;
    this.next = null;
    // Without new steps the ones before stay, and the viewer sees that they do not fit.
    this.put({ guide: guide ?? this.stands.guide, held: null });
    for (const [listener, off] of this.listeners) {
      off();
      this.listeners.set(listener, made.subscribe(listener));
    }
    if (first) void made.send({ cmd: "play" }).catch(() => {});
  }

  setBusy = (busy: boolean): void => {
    this.busy = busy;
    if (!busy) this.stands.held?.take();
  };

  subscribe(listener: (message: ToViewer) => void): () => void {
    this.listeners.set(listener, this.inner?.subscribe(listener) ?? (() => {}));
    return () => {
      this.listeners.get(listener)?.();
      this.listeners.delete(listener);
    };
  }

  send(command: Command): Promise<Reply> {
    return this.inner?.send(command) ?? Promise.reject(new Error("no circuit yet"));
  }

  close(): void {
    this.closed = true;
    this.next?.close();
    this.inner?.close();
    this.listeners.clear();
  }
}
