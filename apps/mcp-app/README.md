# orbe's viewer inside an AI chat (trial)

A throwaway trial. A local MCP server shows a running circuit as an [MCP App](https://github.com/modelcontextprotocol/ext-apps): the same live 3D view as orbe's page, inside the conversation. It is not part of orbe and nothing here ships.

## See it

It needs Node 24, the repo's packages (`pnpm install`), the tag `v1.1.0` in the clone, and the released `orbe` 1.1.0. It looks for the program in `~/.cache/orbe-release-1.1.0/bin/orbe`, or give `--orbe <program>`.

```
node apps/mcp-app/build.ts
node apps/mcp-app/trial/main.ts
```

Open <http://127.0.0.1:4450>. The page works like an AI app's chat, on the official host library. No AI is connected: the lines and the answers are written beforehand, and the tools and the circuits are real. Ctrl+C ends it and closes its circuits.

The button at the top switches between the two ways a view stays live. In one the view talks to a port on this computer. In the other the app passes every message on as a tool call.

## Use it from an AI app

The app starts `node <repo>/apps/mcp-app/server/main.ts`, with these if needed:

- `--orbe <program>`: the program, `orbe` on the PATH without it.
- `--projects <folder>`: a folder whose subfolders may be named without a path.
- `--session <name>`: the session's name in each project, orbe's default without it.

An app that can't show a view gets the circuit's state as text and a link that opens once.

## What keeps it private

- Everything listens on 127.0.0.1 only.
- The session's token stays in the server. No tool answers with it.
- A view gets an id of its own, which works only from the page that asked for it.

## Check it

```
node --test "apps/mcp-app/test/*.test.ts"
scripts/queue.sh --browser node apps/mcp-app/trial/play.ts
scripts/queue.sh --quiet node apps/mcp-app/trial/play.ts --measure
```
