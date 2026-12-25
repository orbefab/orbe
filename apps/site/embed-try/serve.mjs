// Serves the built site as orbefab.com would, and three pages of somebody else's that embed a circuit, each
// on an address of its own. The pages hold the line as a Block's Embed box gives it, and this server swaps
// orbefab.com in it for the site's address here. With LOG=1 it prints each answer's bytes. Run `node apps/site/embed-try/serve.mjs` after a build.
//
//   4400  the pages              4401  the site
//   4410  the pages, slow line   4411  the site, slow line: 1.6 Mbit/s for all requests together, 150 ms each
import { existsSync, readFileSync, statSync } from "node:fs";
import { createServer } from "node:http";
import { extname, join, normalize } from "node:path";
import { brotliCompressSync, constants } from "node:zlib";

const SITE = process.env.SITE ?? join(import.meta.dirname, "../dist/client");
const PAGES = import.meta.dirname;
const HOST = process.env.HOST ?? "localhost";
const SLOW = { bytesPerSecond: 200_000, delayMs: 150 };
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".json": "application/json", ".wasm": "application/wasm", ".webp": "image/webp", ".woff2": "font/woff2", ".svg": "image/svg+xml", ".md": "text/markdown", ".txt": "text/plain" };
if (!existsSync(join(SITE, "index.html"))) throw new Error(`${SITE} holds no build of the site`);

const packed = new Map();
/** The file as the live site sends it: text and WebAssembly in Brotli, the rest as it is. */
function body(file, type) {
  if (!/^text|json|javascript|wasm|svg/.test(type)) return { bytes: readFileSync(file) };
  if (!packed.has(file)) packed.set(file, brotliCompressSync(readFileSync(file), { params: { [constants.BROTLI_PARAM_QUALITY]: 5 } }));
  return { bytes: packed.get(file), encoding: "br" };
}

let free = 0;
/** Sends the answer, over one line that every slow request shares. */
async function send(response, bytes, slow) {
  const wait = (ms) => new Promise((done) => setTimeout(done, ms));
  if (slow) await wait(SLOW.delayMs);
  for (let at = 0; slow && at < bytes.length; at += 8192) {
    const piece = bytes.subarray(at, at + 8192);
    free = Math.max(free, performance.now()) + (piece.length / SLOW.bytesPerSecond) * 1000;
    await wait(free - performance.now());
    response.write(piece);
  }
  response.end(slow ? undefined : bytes);
}

function site(slow) {
  return (request, response) => {
    const path = decodeURIComponent(new URL(request.url, "http://site").pathname);
    let file = join(SITE, normalize(path.replace(/^\/orbe(?=\/|$)/, "")));
    if (existsSync(file) && statSync(file).isDirectory()) file = join(file, "index.html");
    const found = path.startsWith("/orbe") && existsSync(file);
    if (!found) file = join(SITE, "404.html");
    const type = TYPES[extname(file)] ?? "application/octet-stream";
    const { bytes, encoding } = body(file, type);
    const tag = `"${statSync(file).mtimeMs}-${bytes.length}"`;
    const forever = /^\/orbe\/(assets|r\/files)\//.test(path) && found;
    const headers = { "Content-Type": type, "X-Content-Type-Options": "nosniff", ETag: tag, "Cache-Control": forever ? "public, max-age=31536000, immutable" : "public, max-age=0, must-revalidate" };
    if (path.startsWith("/orbe/r/")) headers["Access-Control-Allow-Origin"] = "*";
    if (encoding) headers["Content-Encoding"] = encoding;
    const same = request.headers["if-none-match"] === tag;
    response.writeHead(same ? 304 : found ? 200 : 404, headers);
    if (process.env.LOG) console.log(same ? 0 : bytes.length, path);
    void send(response, same ? Buffer.alloc(0) : bytes, slow);
  };
}

function pages(sitePort) {
  return (request, response) => {
    const { pathname, searchParams } = new URL(request.url, "http://pages");
    const path = normalize(pathname);
    const file = join(PAGES, path === "/" ? "index.html" : path);
    if (!/\.(html|css)$/.test(file) || !existsSync(file)) return response.writeHead(404).end("Not here");
    response.writeHead(200, { "Content-Type": `${TYPES[extname(file)]}; charset=utf-8` });
    const page = readFileSync(file, "utf8").replaceAll('src="https://orbefab.com', `src="http://${HOST}:${sitePort}`);
    // blog.html?start=now is the same page with circuits that start by themselves, to compare.
    response.end(searchParams.get("start") === "now" ? page.replaceAll('/embed/"', '/embed/?start=now"') : page);
  };
}

createServer(site(false)).listen(4401);
createServer(site(true)).listen(4411);
createServer(pages(4401)).listen(4400);
createServer(pages(4411)).listen(4410, () => console.log(`Open http://${HOST}:4400/ and press Ctrl+C here when you are done.`));
