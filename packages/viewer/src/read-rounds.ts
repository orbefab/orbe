// When the cards read `get` again. A session sends a frame only when something it shows changed:
// its time, a `set` that landed while paused, a press, a state. So every frame and every new
// scene is a reason to read, and a round that began before a new scene never shows.

import type { FrameState, Ref } from "./protocol";
import type { Got } from "./readings";
import type { SessionSource } from "./session";

/** Reads one ref with `get`. */
export type ReadOne = (ref: Ref) => Promise<Got>;

/** Reads `refs` in rounds, one round in flight at a time. A round starts on every frame or scene
 * that arrived since the last round began, at most one each `period` ms of wall time while the
 * session plays. A new scene calls `reset` at once, so nothing from the old one shows, and a
 * round that began before it is dropped and read again. The scene a source sends each new
 * listener is the one it already shows, so it resets nothing. `start` returns the stop. */
export class ReadRounds {
  /** Frames and scenes seen, and how many of them the round in flight or last read follows. */
  private seen = 0;
  private readAt = -1;
  private scenes = 0;
  private state: FrameState | null = null;
  private busy = false;
  private alive = true;
  private wait: ReturnType<typeof setTimeout> | undefined;

  constructor(
    private readonly source: SessionSource,
    private readonly refs: readonly Ref[],
    private readonly period: number,
    private readonly readOne: ReadOne,
    private readonly onRound: (got: ReadonlyMap<Ref, Got>) => void,
    private readonly reset: () => void,
  ) {}

  start(): () => void {
    let joining = true;
    const off = this.source.subscribe((message) => {
      if (message.type === "scene") {
        this.state = null;
        if (!joining) {
          this.scenes += 1;
          this.reset();
        }
      } else if (message.type === "frame") {
        this.state = message.state;
      } else {
        return;
      }
      this.seen += 1;
      if (!this.busy) this.read();
    });
    joining = false;
    if (!this.busy) this.read();
    return () => {
      this.alive = false;
      off();
      clearTimeout(this.wait);
    };
  }

  private read(): void {
    if (!this.alive || this.refs.length === 0) return;
    this.busy = true;
    this.readAt = this.seen;
    const scene = this.scenes;
    void Promise.all(this.refs.map((ref) => this.readOne(ref).then((reading) => [ref, reading] as const))).then((entries) => {
      if (!this.alive) return;
      // A scene arrived while this round was out: its replies may be the old circuit's.
      if (scene !== this.scenes) {
        this.busy = false;
        this.read();
        return;
      }
      this.onRound(new Map(entries));
      this.wait = setTimeout(
        () => {
          this.busy = false;
          if (this.seen !== this.readAt) this.read();
        },
        this.state === "playing" ? this.period : 0,
      );
    });
  }
}
