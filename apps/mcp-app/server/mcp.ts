// The MCP server: the tools a model sees, the page they show, and the tools only that page calls.
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { gzipSync } from "node:zlib";
import { getUiCapability, registerAppResource, registerAppTool, RESOURCE_MIME_TYPE } from "@modelcontextprotocol/ext-apps/server";
import { type CallToolResult, McpServer } from "@modelcontextprotocol/server";
import { z } from "zod";
import { Gateway, PORTS } from "./gateway.ts";
import { type Circuit, Orbe, OrbeError, type OrbeOptions } from "./orbe.ts";
import { View } from "./views.ts";

const PAGE = new URL("../dist/view.html", import.meta.url);
/** The most of a model one tool result carries, in bytes before base64. Some apps cut a long result. */
const PIECE = 90_000;
/** The longest a page's call waits for news. */
const WAIT_MS = 10_000;

const text = (said: string): CallToolResult["content"] => [{ type: "text", text: said }];

async function answered(act: () => Promise<CallToolResult>): Promise<CallToolResult> {
  try {
    return await act();
  } catch (error) {
    if (error instanceof OrbeError) return { isError: true, content: text(error.message) };
    throw error;
  }
}

const NAMED = z.string().describe("The full path of the project's folder, the one that holds scene.jsonc");

export function createOrbeMcp(options: OrbeOptions): { server: McpServer; ready: Promise<void>; close: () => void } {
  const orbe = new Orbe(options);
  const views = new Map<string, View>();
  const gateway = new Gateway(views);
  const ready = gateway.listen();
  const server = new McpServer({ name: "orbe", version: "0.0.0-trial" });

  const html = readFileSync(PAGE, "utf8");
  // An app may keep a page by its address, so a new page gets a new one.
  const uri = `ui://orbe/${createHash("sha256").update(html).digest("hex").slice(0, 12)}/viewer.html`;
  const shown = { ui: { resourceUri: uri } };
  const mine = { ui: { resourceUri: uri, visibility: ["app" as const] } };

  const viewOf = (id: string): View => {
    const view = views.get(id);
    if (view === undefined) throw new OrbeError("this view was away too long: connect again");
    return view;
  };

  registerAppTool(
    server,
    "show_circuit",
    {
      title: "Show circuit",
      description:
        "Shows an orbe circuit running, live in 3D: the person can turn it, press its buttons and turn its knobs. Opens the scene if it does not run yet. Call it once for each circuit. A view that is open follows later changes by itself, so after you edit the files call reopen_circuit, never this again.",
      inputSchema: z.object({ circuit: NAMED }),
      outputSchema: z.object({ circuit: z.string(), name: z.string() }),
      annotations: { readOnlyHint: false, destructiveHint: false, idempotentHint: true, openWorldHint: false },
      _meta: shown,
    },
    ({ circuit: named }) =>
      answered(async () => {
        const circuit = orbe.circuit(named);
        const address = await orbe.ensure(circuit);
        const now = await orbe.snapshot(circuit);
        const drawn = getUiCapability(server.server.getClientCapabilities())?.mimeTypes?.includes(RESOURCE_MIME_TYPE) === true;
        const link = drawn ? null : gateway.link(address);
        const where = drawn
          ? "The person sees it live in this chat."
          : link === null
            ? "This app cannot draw it here. Run `orbe open --headed` in its folder to see it."
            : `This app cannot draw it here. Give the person this link, which opens it live in their browser, on this computer, once: ${link}`;
        return { content: text(`${circuit.name} runs. ${where}\n\n${now}`), structuredContent: { circuit: circuit.folder, name: circuit.name } };
      }),
  );

  server.registerTool(
    "reopen_circuit",
    {
      title: "Reopen circuit",
      description: "Checks a circuit's files and starts it again from them, after you edited the scene or built its sketch. A view that is open shows the change by itself. When the files have a mistake it says where, and what runs stays as it was.",
      inputSchema: z.object({ circuit: NAMED }),
      annotations: { readOnlyHint: false, destructiveHint: false, idempotentHint: true, openWorldHint: false },
    },
    ({ circuit: named }) => answered(async () => ({ content: text(await orbe.open(orbe.circuit(named))) })),
  );

  server.registerTool(
    "read_circuit",
    {
      title: "Read circuit",
      description: "Reads what a running circuit does now: each part's state, the voltage or current it has, and any warning. What the person pressed or turned in the view shows here.",
      inputSchema: z.object({ circuit: NAMED }),
      annotations: { readOnlyHint: true, openWorldHint: false },
    },
    ({ circuit: named }) => answered(async () => ({ content: text(await orbe.snapshot(orbe.circuit(named))) })),
  );

  // From here on, the page's own tools. An app that follows the specification hides them from the model.

  registerAppTool(
    server,
    "viewer_connect",
    {
      title: "Connect the view",
      description: "For orbe's own view only.",
      inputSchema: z.object({ circuit: z.string(), origin: z.string().max(300), running: z.boolean().optional() }),
      annotations: { readOnlyHint: true, openWorldHint: false },
      _meta: mine,
    },
    ({ circuit: named, origin, running }) =>
      answered(async () => {
        const circuit: Circuit = orbe.circuit(named);
        const address = running === true ? await orbe.address(circuit) : await orbe.ensure(circuit);
        if (address === null) return { content: text("not running"), structuredContent: { running: false } };
        const view: View = new View(circuit, address, origin, () => views.delete(view.id));
        views.set(view.id, view);
        return { content: text("connected"), structuredContent: { running: true, view: view.id, direct: gateway.origin } };
      }),
  );

  registerAppTool(
    server,
    "viewer_pull",
    {
      title: "Follow the circuit",
      description: "For orbe's own view only.",
      inputSchema: z.object({ view: z.string(), wait_ms: z.number().min(0).max(WAIT_MS) }),
      annotations: { readOnlyHint: true, openWorldHint: false },
      _meta: mine,
    },
    ({ view, wait_ms }) => answered(async () => ({ content: [], structuredContent: { messages: await viewOf(view).collect(wait_ms) } })),
  );

  registerAppTool(
    server,
    "viewer_push",
    {
      title: "Use the circuit",
      description: "For orbe's own view only.",
      inputSchema: z.object({ view: z.string(), commands: z.array(z.string().max(2000)).max(64) }),
      annotations: { readOnlyHint: false, destructiveHint: false, openWorldHint: false },
      _meta: mine,
    },
    ({ view, commands }) =>
      answered(async () => {
        for (const command of commands) viewOf(view).send(command);
        return { content: [], structuredContent: {} };
      }),
  );

  registerAppTool(
    server,
    "viewer_model",
    {
      title: "Load a part's model",
      description: "For orbe's own view only.",
      inputSchema: z.object({ view: z.string(), path: z.string().max(300), piece: z.number().int().min(0) }),
      annotations: { readOnlyHint: true, openWorldHint: false },
      _meta: mine,
    },
    ({ view, path, piece }) =>
      answered(async () => {
        const bytes = await viewOf(view).model(path);
        if (bytes === null) throw new OrbeError(`no model at ${path}`);
        const packed = gzipSync(bytes, { level: 6 });
        const gzip = packed.subarray(piece * PIECE, (piece + 1) * PIECE).toString("base64");
        return { content: [], structuredContent: { pieces: Math.ceil(packed.length / PIECE), gzip } };
      }),
  );

  registerAppTool(
    server,
    "viewer_link",
    {
      title: "Open in the browser",
      description: "For orbe's own view only.",
      inputSchema: z.object({ circuit: z.string() }),
      annotations: { readOnlyHint: true, openWorldHint: false },
      _meta: mine,
    },
    ({ circuit }) => answered(async () => ({ content: [], structuredContent: { link: gateway.link(await orbe.ensure(orbe.circuit(circuit))) } })),
  );

  const hosts = PORTS.flatMap((port) => [`http://127.0.0.1:${port}`, `ws://127.0.0.1:${port}`]);
  registerAppResource(server, "orbe viewer", uri, { description: "The circuit, live in 3D" }, () => ({
    contents: [
      {
        uri,
        mimeType: RESOURCE_MIME_TYPE,
        text: html,
        _meta: {
          ui: { csp: { connectDomains: hosts }, permissions: { clipboardWrite: {} }, prefersBorder: false, availableDisplayModes: ["inline", "fullscreen"], preferredDisplayMode: "inline" },
          "openai/ui": { permissions: { loopbackNetwork: {} }, availableDisplayModes: ["inline", "fullscreen"], preferredDisplayMode: "inline" },
        },
      },
    ],
  }));

  return {
    server,
    ready,
    close: () => {
      for (const view of [...views.values()]) view.end();
      gateway.close();
    },
  };
}
