// The server as an app sees it: `node --test test/`. It needs the released `orbe` and the folders the
// trial writes.
import assert from "node:assert/strict";
import { get } from "node:http";
import { homedir } from "node:os";
import { join, resolve } from "node:path";
import { after, before, test } from "node:test";
import { type CallToolResult, Client } from "@modelcontextprotocol/client";
import { StdioClientTransport } from "@modelcontextprotocol/client/stdio";
import WebSocket from "ws";
import { Orbe } from "../server/orbe.ts";
import { prepare } from "../trial/projects.ts";

const BIN = join(homedir(), ".cache/orbe-release-1.1.0/bin/orbe");
const PROJECTS = resolve(import.meta.dirname, "../../../.scratch/mcp-test/projects");
const SESSION = "mcp-test";
const ORIGIN = "https://view.example";
const orbe = new Orbe({ bin: BIN, session: SESSION, projects: [PROJECTS] });
const circuit = { circuit: "button-led" };

async function app(draws: boolean): Promise<Client> {
  const client = new Client({ name: "test", version: "0" }, { capabilities: draws ? { extensions: { "io.modelcontextprotocol/ui": { mimeTypes: ["text/html;profile=mcp-app"] } } } : {} });
  await client.connect(new StdioClientTransport({ command: process.execPath, args: [resolve(import.meta.dirname, "../server/main.ts"), "--orbe", BIN, "--session", SESSION, "--projects", PROJECTS], stderr: "inherit" }));
  return client;
}
const call = async (client: Client, name: string, args: Record<string, unknown>) => (await client.callTool({ name, arguments: args })) as CallToolResult;
const said = (result: CallToolResult) => (result.content ?? []).map((each) => (each.type === "text" ? each.text : "")).join("\n");
/** Whether a page at `origin` gets a WebSocket for `view`. */
const joins = (direct: string, view: string, origin: string, headers: Record<string, string> = {}) =>
  new Promise<boolean>((done) => {
    const socket = new WebSocket(`${direct.replace("http", "ws")}/view?v=${view}`, { origin, headers });
    socket.on("open", () => {
      socket.close();
      done(true);
    });
    socket.on("error", () => done(false));
  });

let text: Client;
let page: Client;
before(async () => {
  prepare(PROJECTS);
  [text, page] = await Promise.all([app(false), app(true)]);
});
after(async () => {
  await Promise.all([text.close(), page.close()]);
  await orbe.close(orbe.circuit("button-led"));
});

test("an app that draws no page gets a link that opens once, and no tool ever says the token", async () => {
  const result = await call(text, "show_circuit", circuit);
  const address = await orbe.address(orbe.circuit("button-led"));
  assert(address !== null);
  const link = /http:\S+/.exec(said(result))?.[0] ?? "";
  assert.match(said(result), /led1 +led-5mm/);
  // `fetch` writes these headers itself.
  const follow = (headers: Record<string, string>) =>
    new Promise<{ status: number | undefined; to: string | undefined }>((done) => {
      get(link, { headers }, (response) => done({ status: response.resume().statusCode, to: response.headers.location }));
    });
  assert.equal((await follow({})).status, 410, "a script gets nothing");
  const person = { "sec-fetch-mode": "navigate", "sec-fetch-dest": "document" };
  const opened = await follow(person);
  assert(opened.to === `http://${address.host}/#t=${address.token}`, "it leads to orbe's page");
  assert.equal((await follow(person)).status, 410, "it opens once");
  const drawn = await call(page, "show_circuit", circuit);
  assert.doesNotMatch(said(drawn), /http/);
  const connected = await call(page, "viewer_connect", { ...circuit, origin: ORIGIN });
  for (const each of [result, drawn, connected]) assert(!JSON.stringify(each).includes(address.token));
});

test("only the page the app showed reaches the circuit", async () => {
  const { view, direct } = (await call(page, "viewer_connect", { ...circuit, origin: ORIGIN })).structuredContent as { view: string; direct: string };
  assert.equal(await joins(direct, view, "https://other.example"), false, "another page with the id");
  assert.equal(await joins(direct, "0".repeat(64), ORIGIN), false, "no id");
  assert.equal(await joins(direct, view, ORIGIN, { host: "orbe.example" }), false, "a name that points here");
  assert.equal((await fetch(`${direct}/model/${view}/parts/led-5mm/led-5mm.glb`, { headers: { origin: "https://other.example" } })).status, 403);
  assert.equal((await fetch(`${direct}/model/${view}/..%2f..%2fscene.jsonc`, { headers: { origin: ORIGIN } })).status, 404);
  assert.equal((await fetch(`${direct}/model/${view}/parts/led-5mm/part.jsonc`, { headers: { origin: ORIGIN } })).status, 404);
  assert.equal(await joins(direct, view, ORIGIN), true);
});

test("through tool calls a press reaches the circuit, and a view that goes away lets go", async () => {
  const { view } = (await call(page, "viewer_connect", { ...circuit, origin: ORIGIN })).structuredContent as { view: string };
  const pull = async (wait_ms: number) => ((await call(page, "viewer_pull", { view, wait_ms })).structuredContent as { messages: string[] }).messages;
  assert.match((await pull(2000))[0] ?? "", /"type":"scene"/);
  await call(page, "viewer_push", { view, commands: ['{"cmd":"press","ref":"@btn1","id":1}'] });
  const lit = async () => /led1 .*\blit\b/.test(said(await call(page, "read_circuit", circuit)));
  await new Promise((done) => setTimeout(done, 300));
  assert.equal(await lit(), true);
  await page.close();
  await new Promise((done) => setTimeout(done, 500));
  assert.match(await orbe.snapshot(orbe.circuit("button-led")), /led1 .*\boff\b/);
});
