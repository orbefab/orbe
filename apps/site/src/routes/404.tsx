import { createFileRoute } from "@tanstack/react-router";
import { head } from "../head";
import { NotFoundPage } from "../pages/not-found";
import { BASE } from "../paths";

// The page Workers static assets serve, as 404.html, for a path that holds no file. The
// orbe-not-found marker tells the client this document is that render. See router.tsx.
/** In the frame of a Block that is not here, one line in place of the page. It stops the rest from loading. */
const IN_A_FRAME = `if (/\\/embed\\/?$/.test(location.pathname)) {
  stop();
  document.documentElement.innerHTML = '<head><meta name="viewport" content="width=device-width"><title>No circuit</title></head><body style="margin:0;height:100vh;display:grid;place-items:center;background:#111216;color:#a4a7b0;font:15px system-ui,sans-serif"><p style="margin:0;padding:0 16px;text-align:center">There is no circuit at this address.</p></body>';
}`;

export const Route = createFileRoute("/404")({
  head: () => {
    const page = head({ title: "Page not found", description: "Page not found.", path: `${BASE}404.html` });
    return { ...page, meta: [...page.meta, { name: "orbe-not-found", content: "1" }], scripts: [{ children: IN_A_FRAME }] };
  },
  component: NotFoundPage,
});
