// orbe 0.2.0 fetches /embedded/r/, and the install line fetches /embedded/install.sh.
// Response.redirect drops a trailing slash, so /embedded/ would send people to /orbe.
// Only r/files/<sha256> is named by its bytes, so only those 200s keep for a year.
// A name@version.json record is rebuilt in place when the renderer changes, so it
// revalidates like the index. A year-long immutable cache kept the old bytes, and
// the Block page refused them. A path with @ is fetched already percent-encoded, so
// the asset server's 307 to %40 never happens.
const IMMUTABLE = /^\/orbe\/r\/files\/[0-9a-f]{64}$/;

// Each /orbe/r/ request writes one data point to REGISTRY_COUNT, the Analytics Engine dataset
// wrangler.jsonc binds. Its blobs are the path kind, the record name and the agent, its index is
// the kind, and its double is the status. A record's name is kept only when the registry holds
// it, so a mistyped or local name is never stored. The agent is the User-Agent when it is
// exactly `orbe/<version>`, as orbe sends it, `browser` for a browser, such as the site's own
// Block page, and `other` for anything else. The count reads no other header and not
// request.cf, so no IP, place or network reaches it. writeDataPoint returns at once, and a
// missing binding or a failed write is ignored, so the count never fails or slows a request.
const RECORD = /^\/orbe\/r\/([a-z][a-z0-9-]{0,63})(?:(?:@|%40)[0-9A-Za-z.+-]{1,64})?\.json$/;
const ORBE_AGENT = /^orbe\/[0-9A-Za-z.+-]{1,32}$/;

function registryPath(pathname) {
  if (pathname === "/orbe/r/index.json") return { kind: "index", name: "" };
  if (pathname === "/orbe/r/index.schema.json" || pathname === "/orbe/r/item.schema.json") {
    return { kind: "schema", name: "" };
  }
  if (IMMUTABLE.test(pathname)) return { kind: "file", name: "" };
  const record = RECORD.exec(pathname);
  if (record) return { kind: "record", name: record[1] };
  return { kind: "other", name: "" };
}

function agentOf(userAgent) {
  if (userAgent === null) return "other";
  if (ORBE_AGENT.test(userAgent)) return userAgent;
  if (userAgent.startsWith("Mozilla/5.0 ")) return "browser";
  return "other";
}

function count(env, request, pathname, status) {
  try {
    const dataset = env.REGISTRY_COUNT;
    if (!dataset) return;
    const { kind, name } = registryPath(pathname);
    const found = status === 200 || status === 304;
    const written = dataset.writeDataPoint({
      indexes: [kind],
      blobs: [kind, found ? name : "", agentOf(request.headers.get("User-Agent"))],
      doubles: [status],
    });
    if (written && typeof written.catch === "function") written.catch(() => {});
  } catch {
    // The count is not worth a failed request.
  }
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    if (url.pathname === "/embedded" || url.pathname.startsWith("/embedded/")) {
      const rest = url.pathname.slice("/embedded".length);
      return new Response(null, {
        status: 301,
        headers: { Location: `${url.origin}/orbe${rest}${url.search}` },
      });
    }
    const assetUrl = request.url.replaceAll("@", "%40");
    const response = await env.ASSETS.fetch(new Request(assetUrl, request));
    if (url.pathname.startsWith("/orbe/r/")) count(env, request, url.pathname, response.status);
    if (response.status !== 200 || !IMMUTABLE.test(url.pathname)) return response;
    const headers = new Headers(response.headers);
    headers.set("Cache-Control", "public, max-age=31536000, immutable");
    return new Response(response.body, { status: 200, headers });
  },
};
