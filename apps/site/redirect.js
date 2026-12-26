// orbe 0.2.0 fetches /embedded/r/, and the install line fetches /embedded/install.sh.
// Response.redirect drops a trailing slash, so /embedded/ would send people to /orbe.
// Only r/files/<sha256> is named by its bytes, so only those 200s keep for a year.
// A name@version.json record keeps its bytes from 1.0.0 on. It revalidates like the index, since a
// catalog before 1.0.0 could write its URL anew: a year-long immutable cache then kept the old
// bytes, and the Block page refused them. A path with @ is fetched already percent-encoded, so
// the asset server's 307 to %40 never happens.
const IMMUTABLE = /^\/orbe\/r\/files\/[0-9a-f]{64}$/;
// A hash has no extension, so the asset server gives these files no type, and Cloudflare compresses
// an answer only when its type is on a list. No type for a 3D model is on it, and this one is. Most
// of the files are text. The rest are read as bytes by their readers, and nosniff keeps a browser
// from guessing another type. https://developers.cloudflare.com/speed/optimization/content/compression/
const FILE_TYPE = "text/plain";

// Each /orbe/r/ request writes one data point to REGISTRY_COUNT, the Analytics Engine dataset
// wrangler.jsonc binds. Its index is the kind. Its blobs are the path kind, the record name, the
// agent, and the os, arch, cmd, ci and agent orbe sends in X-Orbe-Env. Its doubles are the status
// and the week's count from X-Orbe-Count. A record's name is kept only when the registry holds
// it, so a mistyped or local name is never stored. The agent is the User-Agent when it is
// exactly `orbe/<version>`, as orbe sends it, `browser` for a browser, such as the site's own
// Block page, and `other` for anything else. Each X-Orbe-Env value is kept only when it is on
// its list in ENV, and is `other` otherwise, or "" when the header is missing. The count is 1 to
// 4, and 0 when the header is missing or is anything else. The count reads no other header and
// not request.cf, so no IP, place or network reaches it. writeDataPoint returns at once, and a
// missing binding, a bad header or a failed write is ignored, so the count never fails or slows
// a request.
const RECORD = /^\/orbe\/r\/([a-z][a-z0-9-]{0,63})(?:(?:@|%40)[0-9A-Za-z.+-]{1,64})?\.json$/;
const ORBE_AGENT = /^orbe\/[0-9A-Za-z.+-]{1,32}$/;
// The values orbe's apps/orbe/src/count.rs sends, in the order the blobs keep them.
const ENV = [
  ["os", ["linux", "macos", "windows", "other"]],
  ["arch", ["x86_64", "aarch64", "other"]],
  ["cmd", ["add", "search", "part", "blocks", "other"]],
  ["ci", ["0", "1"]],
  ["agent", ["claude", "codex", "gemini", "cursor", "copilot", "opencode", "other", "none"]],
];
const ENV_MAX = 128;
const WEEK_COUNT = /^[1-4]$/;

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

// The X-Orbe-Env values, each from its list. A header that is too long, a key given twice or a
// value off its list makes that value `other`.
function envOf(header) {
  if (header === null) return ENV.map(() => "");
  if (header.length > ENV_MAX) return ENV.map(() => "other");
  const given = new Map();
  for (const pair of header.split(" ")) {
    const cut = pair.indexOf("=");
    if (cut < 0) continue;
    const key = pair.slice(0, cut);
    given.set(key, given.has(key) ? null : pair.slice(cut + 1));
  }
  return ENV.map(([key, values]) => {
    const value = given.get(key);
    return typeof value === "string" && values.includes(value) ? value : "other";
  });
}

function weekCountOf(header) {
  return header !== null && WEEK_COUNT.test(header) ? Number(header) : 0;
}

function count(env, request, pathname, status) {
  try {
    const dataset = env.REGISTRY_COUNT;
    if (!dataset) return;
    const { kind, name } = registryPath(pathname);
    const found = status === 200 || status === 304;
    const headers = request.headers;
    const written = dataset.writeDataPoint({
      indexes: [kind],
      blobs: [kind, found ? name : "", agentOf(headers.get("User-Agent")), ...envOf(headers.get("X-Orbe-Env"))],
      doubles: [status, weekCountOf(headers.get("X-Orbe-Count"))],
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
    headers.set("Content-Type", FILE_TYPE);
    return new Response(response.body, { status: 200, headers });
  },
};
