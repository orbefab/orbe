import { channelSource, receive } from "./channel-source";
import type { SessionSource } from "./session";

/** The address of the session's WebSocket for the page `orbe show` served, from the token in
 * its fragment, `#t=<token>`. `null` when the page has no token. */
export function sessionUrl(location: {
  readonly host: string;
  readonly protocol: string;
  readonly hash: string;
}): string | null {
  const token = new URLSearchParams(location.hash.slice(1)).get("t");
  if (token === null || token === "") return null;
  const scheme = location.protocol === "https:" ? "wss:" : "ws:";
  return `${scheme}//${location.host}/session?t=${encodeURIComponent(token)}`;
}

/** How often a page tries to get back to a session whose connection broke, and how many times. A
 * session outlives a broken connection, such as the one of a tab the browser froze. */
const RETRY_MS = 500;
const RETRIES = 6;

/** A live session, over the WebSocket `orbe show` serves. Commands sent while the socket is not
 * open wait for it. Once the session closes or its connection does not come back, every listener
 * gets a `closed` message, and commands reject. */
export function websocketSource(open: () => WebSocket): SessionSource {
  return channelSource((inbox) => {
    const queued: string[] = [];
    let left = RETRIES;
    const lost = () => {
      queued.length = 0;
      return inbox.lost();
    };
    const connect = () => {
      const socket = open();
      socket.onopen = () => {
        left = RETRIES;
        for (const text of queued) socket.send(text);
        queued.length = 0;
      };
      socket.onmessage = (event) => {
        if (typeof event.data === "string") receive(inbox, event.data, "the session");
      };
      socket.onclose = () => {
        if (!lost()) return;
        if (left === 0) {
          inbox.drop("It stopped unexpectedly.");
          return;
        }
        left -= 1;
        setTimeout(() => {
          if (lost()) now = connect();
        }, RETRY_MS);
      };
      return socket;
    };
    let now = connect();
    return {
      send(text) {
        if (now.readyState === WebSocket.OPEN) now.send(text);
        else queued.push(text);
      },
      close: () => now.close(),
    };
  });
}
