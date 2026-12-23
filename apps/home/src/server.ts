import handler, { createServerEntry } from "@tanstack/react-start/server-entry";
import { HOME_MARKDOWN } from "./lib/home-markdown";

/** Where an address that has no page leads. The docs are orbe's own site. */
function movedTo(path: string): string | undefined {
  if (/^\/docs(\/|$)/.test(path)) return "/orbe/";
  if (/^\/brand\/?$/.test(path)) return "https://github.com/orbefab/orbe/tree/main/packages/brand";
  return undefined;
}

/** What an agent finds from the home page (RFC 8288). */
const LINKS = [
  '</>; rel="alternate"; type="text/markdown"',
  '</llms.txt>; rel="describedby"; type="text/plain"',
  '</orbe/llms.txt>; rel="describedby"; type="text/plain"',
  '</sitemap.xml>; rel="sitemap"',
].join(", ");

/**
 * Whether an Accept header names Markdown and wants it over HTML. The higher q wins. At the same q,
 * the one named first wins, and a named type beats a wildcard.
 */
function prefersMarkdown(accept: string): boolean {
  const ranges = accept
    .toLowerCase()
    .split(",")
    .map((range) => {
      const [type = "", ...params] = range.split(";").map((part) => part.trim());
      const q = params.find((param) => param.startsWith("q="));
      return { type, q: q ? Number.parseFloat(q.slice(2)) || 0 : 1 };
    });
  const place = (type: string) => ranges.findIndex((range) => range.type === type);

  const markdown = place("text/markdown");
  const html = place("text/html");
  const wanted = ranges[markdown]?.q ?? 0;
  const instead = (ranges[html] ?? ranges[place("text/*")] ?? ranges[place("*/*")])?.q ?? 0;
  return wanted > instead || (wanted > 0 && wanted === instead && (html < 0 || markdown < html));
}

/** The app answers 406 unless a request takes HTML, so every request also takes anything. */
function takesAnything(request: Request): Request {
  const accept = request.headers.get("Accept");
  if (!accept) return request;
  const headers = new Headers(request.headers);
  headers.set("Accept", `${accept}, */*;q=0.1`);
  return new Request(request, { headers });
}

export default createServerEntry({
  async fetch(request) {
    const { pathname } = new URL(request.url);
    const location = movedTo(pathname);
    if (location !== undefined) return new Response(null, { status: 302, headers: { Location: location } });
    if (pathname !== "/" || !["GET", "HEAD"].includes(request.method)) return handler.fetch(takesAnything(request));

    // The home page also comes in Markdown, at the same address.
    const answer = prefersMarkdown(request.headers.get("Accept") ?? "")
      ? new Response(request.method === "HEAD" ? null : HOME_MARKDOWN, {
          headers: { "Content-Type": "text/markdown; charset=utf-8" },
        })
      : await handler.fetch(takesAnything(request));
    const response = new Response(answer.body, answer);
    response.headers.append("Vary", "Accept");
    response.headers.append("Link", LINKS);
    return response;
  },
});
