// Serves the trial: a page that looks and works like an AI app's chat, with no AI. It starts orbe's MCP
// server over stdin and stdout, as an AI app does, and shows its view in a sandboxed frame.
//
//   node trial/main.ts [--orbe <program>] [--port 4450] [--session mcp-trial]
//
// It listens on 127.0.0.1 only: the page on the port, and the frames on the next one, so a frame has
// another origin than the page.
import { spawn } from "node:child_process";
import { readFileSync } from "node:fs";
import { createServer, type IncomingMessage } from "node:http";
import { homedir } from "node:os";
import { extname, join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { parseArgs } from "node:util";
import { WebSocketServer } from "ws";
import { Orbe } from "../server/orbe.ts";
import { edit, prepare, TRIALS } from "./projects.ts";
import { sandbox } from "./sandbox.ts";

const { values } = parseArgs({
  options: { orbe: { type: "string", default: join(homedir(), ".cache/orbe-release-1.1.0/bin/orbe") }, port: { type: "string", default: "4450" }, session: { type: "string", default: "mcp-trial" } },
});
const HERE = import.meta.dirname;
const SESSION = values.session;
const PROJECTS = resolve(HERE, "../../../.scratch", SESSION, "projects");
const PORT = Number(values.port);
const ORIGIN = `http://127.0.0.1:${PORT}`;
process.env.DO_NOT_TRACK = "1";
process.env.ORBE_NO_COUNT = "1";

prepare(PROJECTS);
const orbe = new Orbe({ bin: values.orbe, session: SESSION, projects: [PROJECTS] });

const TYPES: Readonly<Record<string, string>> = { ".html": "text/html; charset=utf-8", ".js": "text/javascript; charset=utf-8", ".css": "text/css; charset=utf-8" };
const ours = (request: IncomingMessage) => request.headers.host === `127.0.0.1:${PORT}`;

const page = createServer((request, response) => {
  const url = new URL(request.url ?? "/", ORIGIN);
  const change = /^\/edit\/([a-z-]+)(\/back)?$/.exec(url.pathname);
  if (!ours(request)) response.writeHead(403).end();
  else if (change?.[1] !== undefined) {
    if (request.method !== "POST" || request.headers.origin !== ORIGIN || TRIALS[change[1]] === undefined) {
      response.writeHead(403).end();
      return;
    }
    edit(PROJECTS, change[1], change[2] !== undefined);
    response.writeHead(204).end();
  } else {
    const file = url.pathname === "/" ? "/index.html" : url.pathname;
    try {
      if (!/^\/(assets\/)?[\w.-]+$/.test(file)) throw new Error("not a file of the page");
      const body = readFileSync(join(HERE, "../dist/trial", file));
      response.writeHead(200, { "Content-Type": TYPES[extname(file)] ?? "application/octet-stream", "Cache-Control": "no-store" }).end(body);
    } catch {
      response.writeHead(404).end();
    }
  }
});

const sockets = new WebSocketServer({ noServer: true });
page.on("upgrade", (request, socket, head) => {
  if (!ours(request) || request.headers.origin !== ORIGIN || request.url !== "/mcp") {
    socket.end("HTTP/1.1 403 Forbidden\r\nConnection: close\r\n\r\n");
    return;
  }
  sockets.handleUpgrade(request, socket, head, (chat) => {
    const server = spawn(process.execPath, [join(HERE, "../server/main.ts"), "--orbe", values.orbe, "--session", SESSION, "--projects", PROJECTS], { stdio: ["pipe", "pipe", "inherit"] });
    createInterface({ input: server.stdout }).on("line", (line) => chat.send(line));
    chat.on("message", (message) => server.stdin.write(`${String(message)}\n`));
    chat.on("close", () => server.stdin.end());
    server.on("exit", () => chat.close());
  });
});

const frames = createServer((request, response) => {
  const url = new URL(request.url ?? "/", `http://127.0.0.1:${PORT + 1}`);
  if (request.headers.host !== url.host || url.pathname !== "/sandbox.html") response.writeHead(404).end();
  else {
    const { html, policy } = sandbox(url.searchParams, ORIGIN);
    response.writeHead(200, { "Content-Type": "text/html; charset=utf-8", "Content-Security-Policy": policy, "Cache-Control": "no-store" }).end(html);
  }
});

let stopping = false;
async function stop(): Promise<void> {
  if (stopping) return;
  stopping = true;
  // Only the sessions of the trial's own folders, by their name.
  await Promise.allSettled(Object.keys(TRIALS).map((name) => orbe.close(orbe.circuit(name))));
  process.exit(0);
}
process.on("SIGINT", () => void stop());
process.on("SIGTERM", () => void stop());

frames.listen(PORT + 1, "127.0.0.1");
page.listen(PORT, "127.0.0.1", () => console.log(`Open ${ORIGIN} on this computer. Ctrl+C ends it and closes its circuits.`));
