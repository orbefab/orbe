// `node server/main.ts [--orbe <program>] [--session <name>] [--projects <folder>]...`
// An AI app starts this and speaks MCP over its stdin and stdout.
import { parseArgs } from "node:util";
import { StdioServerTransport } from "@modelcontextprotocol/server/stdio";
import { createOrbeMcp } from "./mcp.ts";

const { values } = parseArgs({
  options: { orbe: { type: "string", default: "orbe" }, session: { type: "string" }, projects: { type: "string", multiple: true, default: [] } },
});

const orbe = createOrbeMcp({ bin: values.orbe, projects: values.projects, ...(values.session === undefined ? {} : { session: values.session }) });
await orbe.ready;
const stop = () => {
  orbe.close();
  process.exit(0);
};
process.stdin.on("end", stop);
process.on("SIGTERM", stop);
process.on("SIGINT", stop);
// The SDK adds a listener for each answer that waits to be written, and a view asks for its models at once.
process.stdout.setMaxListeners(0);
await orbe.server.connect(new StdioServerTransport());
