// A road as the session the viewer watches. It loads each part's model before the viewer hears of the
// scene, so the viewer loads nothing itself.
import type { Command, Reply, SceneMessage, SessionSource } from "@orbe/viewer";
import { Cache } from "three";
import { channelSource, receive } from "../../../packages/viewer/src/channel-source";
import type { Road } from "./roads";

/** What the road did in the last second. */
export interface Pace {
  readonly road: Road["kind"];
  /** Pictures of the circuit that came. */
  readonly frames: number;
  /** From a press to the session's answer, and to the first picture after it, in ms. */
  readonly answer?: number;
  readonly picture?: number;
}

const modelUrls = (scene: SceneMessage) => [...new Set(Object.values(scene.parts).flatMap(({ model }) => (model === null ? [] : [model])))];

const loaded = new Map<string, Promise<void>>();

function load(road: Road, url: string): Promise<void> {
  const going = loaded.get(url);
  if (going !== undefined) return going;
  const bytes = road.model(url).then((model) => Cache.add(`file:${url}`, model));
  loaded.set(url, bytes);
  bytes.catch(() => loaded.delete(url));
  return bytes;
}

export function roadSource(road: Road, pace: (now: Pace) => void): SessionSource {
  Cache.enabled = true;
  let frames = 0;
  let sent: { at: number; answer?: number } | null = null;
  let last: Pick<Pace, "answer" | "picture"> = {};
  const second = setInterval(() => {
    pace({ road: road.kind, frames, ...last });
    frames = 0;
  }, 1000);
  const source = channelSource((inbox) => {
    let chain = Promise.resolve();
    let queued = 0;
    const take = (text: string) => receive(inbox, text, "the session");
    const hear = async (text: string) => {
      const scene = JSON.parse(text) as SceneMessage;
      // A model that does not come leaves its part undrawn, and the viewer says which.
      await Promise.allSettled(modelUrls(scene).map((url) => load(road, url)));
      take(text);
    };
    road.start(
      (text) => {
        const frame = text.includes('"type":"frame"');
        if (frame) {
          frames += 1;
          if (sent?.answer !== undefined) {
            last = { answer: sent.answer, picture: performance.now() - sent.at };
            sent = null;
          }
        } else if (sent !== null && text.includes('"type":"reply"')) sent.answer ??= performance.now() - sent.at;
        if (queued === 0 && !text.includes('"type":"scene"')) {
          take(text);
          return;
        }
        // What follows a scene waits for its models.
        queued += 1;
        chain = chain
          .then(() => (text.includes('"type":"scene"') ? hear(text) : take(text)))
          .finally(() => {
            queued -= 1;
          });
      },
      () => inbox.drop("It stopped unexpectedly."),
    );
    return {
      send: (text) => road.send(text),
      close: () => road.close(),
    };
  });
  return {
    subscribe: (listener) => source.subscribe(listener),
    send(command: Command): Promise<Reply> {
      if (command.cmd === "press" || command.cmd === "set") sent = { at: performance.now() };
      return source.send(command);
    },
    close() {
      clearInterval(second);
      source.close();
    },
  };
}
