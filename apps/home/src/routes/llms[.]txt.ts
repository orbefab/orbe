import { createFileRoute } from "@tanstack/react-router";
import { LLMS } from "../lib/orbe";

export const Route = createFileRoute("/llms.txt")({
  server: {
    handlers: {
      GET: () => new Response(LLMS, { headers: { "Content-Type": "text/plain; charset=utf-8" } }),
    },
  },
});
