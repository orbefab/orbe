// The straight road: a listener on 127.0.0.1 that a page inside an AI app may talk to, when the app
// lets it. A page shows the id of a view this server made for it a moment ago and its own origin must
// be the one the app reported, so no other web page gets in. It gives a page less than the session's
// token would: one view of one circuit, for as long as the page is there.
import { randomBytes } from "node:crypto";
import { createServer, type IncomingMessage, type Server, type ServerResponse } from "node:http";
import { WebSocketServer } from "ws";
import type { Address } from "./orbe.ts";
import type { View } from "./views.ts";

/** A page names its hosts before it runs, so the port comes from a short list the page can name whole. */
export const PORTS = [4452, 4453, 4454, 4455, 4456, 4457] as const;
/** A link in the chat opens once, within this time. */
const LINK_MS = 10 * 60_000;

export class Gateway {
  readonly #views: ReadonlyMap<string, View>;
  readonly #links = new Map<string, { address: Address; until: number }>();
  readonly #server: Server;
  readonly #sockets = new WebSocketServer({ noServer: true, maxPayload: 64 * 1024 });
  #port = 0;

  constructor(views: ReadonlyMap<string, View>) {
    this.#views = views;
    this.#server = createServer((request, response) => {
      this.#serve(request, response).catch(() => response.writeHead(502).end());
    });
    this.#server.on("upgrade", (request, socket, head) => {
      const url = this.#url(request);
      const view = url?.pathname === "/view" ? this.#views.get(url.searchParams.get("v") ?? "") : undefined;
      if (view === undefined || request.headers.origin !== view.origin) {
        socket.end("HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\n");
        return;
      }
      this.#sockets.handleUpgrade(request, socket, head, (page) => {
        view.join((text) => page.send(text));
        page.on("message", (data) => view.send(String(data)));
        page.on("close", () => view.leave());
        page.on("error", () => page.terminate());
      });
    });
  }

  async listen(): Promise<void> {
    for (const port of PORTS) {
      const free = await new Promise<boolean>((resolve) => {
        this.#server.once("error", () => resolve(false));
        this.#server.listen(port, "127.0.0.1", () => resolve(true));
      });
      if (!free) continue;
      this.#port = port;
      return;
    }
    // Every port is taken, so each view takes the other road.
  }

  /** Where a page may reach this listener, or null when it has no port. */
  get origin(): string | null {
    return this.#port === 0 ? null : `http://127.0.0.1:${this.#port}`;
  }

  /** The request's address, when it asks for this listener by name, which turns away DNS rebinding. */
  #url(request: IncomingMessage): URL | null {
    if (request.headers.host !== `127.0.0.1:${this.#port}`) return null;
    return new URL(request.url ?? "/", `http://${request.headers.host}`);
  }

  /** A link to the circuit's own page in a browser. It opens once and holds no token, so a chat that
   * keeps it keeps nothing. */
  link(address: Address): string | null {
    if (this.origin === null) return null;
    const now = Date.now();
    for (const [code, { until }] of this.#links) if (until < now) this.#links.delete(code);
    const code = randomBytes(16).toString("base64url");
    this.#links.set(code, { address, until: now + LINK_MS });
    return `${this.origin}/open/${code}`;
  }

  async #serve(request: IncomingMessage, response: ServerResponse): Promise<void> {
    const url = this.#url(request);
    response.setHeader("Cache-Control", "no-store");
    response.setHeader("Referrer-Policy", "no-referrer");
    response.setHeader("X-Content-Type-Options", "nosniff");
    if (url === null || request.method !== "GET") {
      response.writeHead(403).end();
      return;
    }
    const code = /^\/open\/([\w-]+)$/.exec(url.pathname)?.[1];
    if (code !== undefined) {
      const link = this.#links.get(code);
      // Only a person who follows it in a browser: not a script, a frame or an app that looks ahead.
      const followed = request.headers["sec-fetch-mode"] === "navigate" && request.headers["sec-fetch-dest"] === "document" && request.headers["sec-purpose"] === undefined;
      if (link === undefined || link.until < Date.now() || !followed) {
        response.writeHead(410, { "Content-Type": "text/plain; charset=utf-8" }).end("This link opened once already, or it is too old. Ask for the circuit again.\n");
        return;
      }
      this.#links.delete(code);
      response.writeHead(302, { Location: `http://${link.address.host}/#t=${link.address.token}` }).end();
      return;
    }
    const model = /^\/model\/([0-9a-f]{64})(\/.+)$/.exec(url.pathname);
    const view = model?.[1] === undefined ? undefined : this.#views.get(model[1]);
    if (model?.[2] === undefined || view === undefined || request.headers.origin !== view.origin) {
      response.writeHead(403).end();
      return;
    }
    const bytes = await view.model(model[2]);
    response.setHeader("Access-Control-Allow-Origin", view.origin);
    if (bytes === null) response.writeHead(404).end();
    else response.writeHead(200, { "Content-Type": "model/gltf-binary", "Content-Length": bytes.length }).end(bytes);
  }

  close(): void {
    this.#server.close();
    this.#server.closeAllConnections();
  }
}
