import type { ClosedMessage, Command, FrameMessage, FromSession, SceneMessage, ScreenImage, TestedMessage, ToViewer } from "./protocol";
import { applyNetwork, EMPTY_NETWORK, type NetworkView, networkReplay } from "./network";
import { applyPorts, EMPTY_VIEWS, serialReplay, type SerialViews } from "./serial";
import type { Answer, SessionSource } from "./session";

/** What a channel to a session tells its source. */
export interface Inbox {
  /** One message from the session. */
  message(message: FromSession): void;
  /** The channel broke and is being opened again: the commands it left unanswered reject.
   * False once the session closed, when there is nothing to open again. */
  lost(): boolean;
  /** The channel ended without the session's own `closed`, with why. */
  drop(reason: string): void;
}

/** An open channel: how to send one command's JSON text on it, and how to free it. */
export interface Channel {
  send(text: string): void;
  close(): void;
}

/** Parses one message's JSON text from a session, or drops the channel with why. A message is
 * a JSON object with a string `type`. */
export function receive(inbox: Inbox, text: string, from: string): void {
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch (error) {
    inbox.drop(`${from} sent text that is not JSON: ${error instanceof Error ? error.message : String(error)}`);
    return;
  }
  if (typeof parsed !== "object" || parsed === null || typeof (parsed as { type?: unknown }).type !== "string") {
    inbox.drop(`${from} sent JSON that is not a message: ${text.slice(0, 80)}`);
    return;
  }
  inbox.message(parsed as FromSession);
}

/** The latest frame, with the serial text and the network lines this page still holds in place
 * of that frame's own, and the last glass of each screen, which a frame carries only when it
 * changed. */
function replayFrame(frame: FrameMessage, views: SerialViews, lines: NetworkView, screens: readonly (ScreenImage | null)[]): FrameMessage {
  const serial = serialReplay(views);
  const network = networkReplay(lines);
  return {
    ...frame,
    ...(screens.some((image) => image !== null) ? { screens } : {}),
    ...(serial === undefined ? {} : { serial }),
    ...(network === undefined ? {} : { network }),
  };
}

/** `held` with each screen a frame carries in place of the one before. */
function heldScreens(held: readonly (ScreenImage | null)[], frame: FrameMessage): (ScreenImage | null)[] {
  const next = [...held];
  for (const [channel, image] of (frame.screens ?? []).entries()) {
    if (image !== null) next[channel] = image;
  }
  return Array.from(next, (image) => image ?? null);
}

/** A session over a channel that carries its messages: `connect` opens the channel. A new
 * listener gets the current scene, then the last test result, then the latest frame. That frame carries the serial text
 * already delivered, bounded to 4096 bytes a port, with `trimmed` when earlier bytes were dropped, the
 * network lines already delivered, bounded to 256, and each screen's last glass.
 * Once the session closes or the channel drops, every listener gets a `closed` message,
 * commands reject, and listeners get nothing more. A drop also frees the channel, as `close`
 * does. */
export function channelSource(connect: (inbox: Inbox) => Channel): SessionSource {
  const listeners = new Set<(message: ToViewer) => void>();
  const waiting = new Map<number, { resolve: (answer: Answer) => void; reject: (error: Error) => void }>();
  let scene: SceneMessage | null = null;
  let tested: TestedMessage | null = null;
  let frame: FrameMessage | null = null;
  let serialViews: SerialViews = EMPTY_VIEWS;
  let networkView: NetworkView = EMPTY_NETWORK;
  let screens: (ScreenImage | null)[] = [];
  let closed: ClosedMessage | null = null;
  let next = 1;

  const broadcast = (message: ToViewer) => {
    for (const listener of listeners) listener(message);
  };
  const rejectWaiting = (reason: string) => {
    for (const { reject } of waiting.values()) reject(new Error(reason));
    waiting.clear();
  };
  const end = (message: ClosedMessage) => {
    if (closed !== null) return;
    closed = message;
    rejectWaiting(message.reason);
    broadcast(message);
  };

  const channel: Channel = connect({
    message(message) {
      if (closed !== null) return;
      switch (message.type) {
        case "scene":
          scene = message;
          tested = null;
          frame = null;
          serialViews = EMPTY_VIEWS;
          networkView = EMPTY_NETWORK;
          screens = [];
          broadcast(message);
          break;
        case "frame":
          frame = message;
          if (message.serial !== undefined) serialViews = applyPorts(serialViews, message.serial);
          if (message.network !== undefined) networkView = applyNetwork(networkView, message.network);
          if (message.screens !== undefined) screens = heldScreens(screens, message);
          broadcast(message);
          break;
        case "tested":
          tested = message;
          broadcast(message);
          break;
        case "reply":
          if (message.id === null) break;
          waiting.get(message.id)?.resolve(message.currents === undefined ? message.reply : { ...message.reply, currents: message.currents });
          waiting.delete(message.id);
          break;
        case "closed":
          end(message);
          break;
      }
    },
    lost() {
      if (closed === null) rejectWaiting("the connection to the session broke");
      return closed === null;
    },
    drop(reason) {
      end({ type: "closed", reason });
      channel.close();
    },
  });

  return {
    subscribe(listener) {
      listeners.add(listener);
      if (scene !== null) listener(scene);
      if (tested !== null) listener(tested);
      if (frame !== null) listener(replayFrame(frame, serialViews, networkView, screens));
      if (closed !== null) listener(closed);
      return () => {
        listeners.delete(listener);
      };
    },
    send(command: Command) {
      if (closed !== null) return Promise.reject(new Error(closed.reason));
      const id = next++;
      const text = JSON.stringify({ ...command, id });
      return new Promise<Answer>((resolve, reject) => {
        waiting.set(id, { resolve, reject });
        channel.send(text);
      });
    },
    close() {
      listeners.clear();
      end({ type: "closed", reason: "the page closed the session" });
      channel.close();
    },
  };
}
