// The app's side of a view, on the official host library: it starts the MCP server, passes on what the
// view asks for, and tells the view its size, its mode and its colours.
import { AppBridge, buildAllowAttribute, type McpUiDisplayMode, type McpUiHostContext, type McpUiResourceMeta, PostMessageTransport, RESOURCE_MIME_TYPE } from "@modelcontextprotocol/ext-apps/app-bridge";
import { type CallToolResult, Client, type JSONRPCMessage, type Transport } from "@modelcontextprotocol/client";
import type { Rules } from "../sandbox";

export type Theme = "light" | "dark";

export interface Settings {
  readonly rules: Rules;
  /** Added to each call that goes through the app, in ms, as a slower app would. */
  readonly lag: number;
  /** The app passes on one call at a time. */
  readonly inTurn: boolean;
  /** The app says which addresses it lets a view reach. */
  readonly tells: boolean;
}

/** The server's stdin and stdout, which the trial's own server relays. */
class Pipe implements Transport {
  onclose?: () => void;
  onerror?: (error: Error) => void;
  onmessage?: <T extends JSONRPCMessage>(message: T) => void;
  #socket = new WebSocket(`ws://${location.host}/mcp`);
  async start(): Promise<void> {
    this.#socket.onmessage = ({ data }) => this.onmessage?.(JSON.parse(String(data)) as JSONRPCMessage);
    this.#socket.onclose = () => this.onclose?.();
    if (this.#socket.readyState === WebSocket.OPEN) return;
    await new Promise<void>((resolve, reject) => {
      this.#socket.onopen = () => resolve();
      this.#socket.onerror = () => reject(new Error("the trial's server does not answer"));
    });
  }
  async send(message: JSONRPCMessage): Promise<void> {
    this.#socket.send(JSON.stringify(message));
  }
  async close(): Promise<void> {
    this.#socket.close();
  }
}

export async function startServer(): Promise<Client> {
  const client = new Client(
    { name: "orbe-trial-chat", version: "0.0.0" },
    { capabilities: { extensions: { "io.modelcontextprotocol/ui": { mimeTypes: [RESOURCE_MIME_TYPE] } } } },
  );
  await client.connect(new Pipe());
  return client;
}

/** Only the tools an AI would see. */
export async function modelTools(client: Client): Promise<string[]> {
  const { tools } = await client.listTools();
  return tools.filter(({ _meta }) => (_meta?.ui as { visibility?: string[] } | undefined)?.visibility?.includes("model") !== false).map(({ name }) => name);
}

export interface Page {
  readonly html: string;
  readonly meta: McpUiResourceMeta;
}

export async function readPage(client: Client, tool: string): Promise<Page> {
  const { tools } = await client.listTools();
  const uri = (tools.find(({ name }) => name === tool)?._meta?.ui as { resourceUri?: string } | undefined)?.resourceUri;
  if (uri === undefined) throw new Error(`${tool} shows no page`);
  const content = (await client.readResource({ uri })).contents[0];
  if (content === undefined || !("text" in content)) throw new Error(`${uri} is empty`);
  return { html: content.text, meta: (content._meta?.ui ?? {}) as McpUiResourceMeta };
}

const VARIABLES = {
  "--color-background-primary": "light-dark(#ffffff, #1f1f1e)",
  "--color-text-primary": "light-dark(#1b1b1a, #f2f1ed)",
} as McpUiHostContext["styles"] extends infer S ? (S extends { variables?: infer V } ? V : never) : never;

export interface Told {
  size(height: number): void;
  mode(wanted: McpUiDisplayMode): McpUiDisplayMode;
  selected(text: string | null): void;
  pace(data: unknown): void;
}

export interface Shown {
  update(context: McpUiHostContext): void;
  close(): void;
}

export async function show(frame: HTMLIFrameElement, client: Client, page: Page, settings: Settings, context: McpUiHostContext, input: Record<string, unknown>, result: CallToolResult, told: Told): Promise<Shown> {
  const csp = settings.rules === "through-app" ? {} : page.meta.csp;
  // Given the client, the bridge passes tool calls on by itself, without the delay below.
  const bridge = new AppBridge(
    null,
    { name: "orbe-trial-chat", version: "0.0.0" },
    { openLinks: {}, serverTools: {}, logging: {}, updateModelContext: { text: {} }, ...(settings.tells ? { sandbox: { csp } } : {}) },
    { hostContext: { ...context, styles: { variables: VARIABLES } } },
  );
  const ready = new Promise<void>((resolve) => {
    bridge.onsandboxready = () => resolve();
  });
  const started = new Promise<void>((resolve) => {
    bridge.oninitialized = () => resolve();
  });
  let turn: Promise<unknown> = Promise.resolve();
  bridge.oncalltool = (params) => {
    const pass = async () => {
      if (settings.lag > 0) await new Promise((resolve) => setTimeout(resolve, settings.lag));
      return (await client.callTool(params)) as CallToolResult;
    };
    if (!settings.inTurn) return pass();
    const mine = turn.then(pass, pass);
    turn = mine;
    return mine;
  };
  bridge.onsizechange = ({ height }) => {
    if (height !== undefined) told.size(height);
  };
  bridge.onrequestdisplaymode = async ({ mode }) => ({ mode: told.mode(mode) });
  bridge.onopenlink = async ({ url }) => {
    window.open(url, "_blank", "noopener,noreferrer");
    return {};
  };
  bridge.onupdatemodelcontext = async ({ content }) => {
    const text = content?.find((each) => each.type === "text");
    told.selected(text?.type === "text" ? text.text : null);
    return {};
  };
  bridge.onloggingmessage = ({ data }) => told.pace(data);

  frame.setAttribute("sandbox", "allow-scripts allow-same-origin allow-forms");
  frame.setAttribute("allow", buildAllowAttribute(page.meta.permissions));
  const target = frame.contentWindow;
  if (target === null) throw new Error("the frame has no window");
  await bridge.connect(new PostMessageTransport(target, target));
  const query = new URLSearchParams({ rules: settings.rules, connect: JSON.stringify(page.meta.csp?.connectDomains ?? []) });
  frame.src = `http://${location.hostname}:${Number(location.port) + 1}/sandbox.html?${query}`;
  await ready;
  await bridge.sendSandboxResourceReady({ html: page.html });
  await started;
  await bridge.sendToolInput({ arguments: input });
  await bridge.sendToolResult(result);
  let now = context;
  return {
    update(next) {
      now = { ...now, ...next };
      bridge.setHostContext({ ...now, styles: { variables: VARIABLES } });
    },
    close: () => void bridge.teardownResource({}).catch(() => {}).finally(() => bridge.close()),
  };
}
