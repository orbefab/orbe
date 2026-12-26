import { describe, expect, test } from "vitest";

// @ts-expect-error redirect.js is the Worker's plain JS module, with no types.
import worker from "./redirect.js";

type Point = { indexes: string[]; blobs: string[]; doubles: number[] };
type Env = { ASSETS: { fetch: (request: Request) => Promise<Response> }; REGISTRY_COUNT?: unknown };

const ORIGIN = "https://orbefab.com";
const SHA = "0123456789abcdef".repeat(4);
// The five X-Orbe-Env blobs of a request that sends no X-Orbe-Env.
const NO_ENV = ["", "", "", "", ""];
const BROWSER = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Safari/537.36";

// The asset server holds the index, the schemas, led-5mm's records and one file.
const HELD = new Set([
  "/orbe/r/index.json",
  "/orbe/r/index.schema.json",
  "/orbe/r/led-5mm.json",
  "/orbe/r/led-5mm%400.3.0.json",
  `/orbe/r/files/${SHA}`,
  "/orbe/parts/",
]);

function assets(): Env["ASSETS"] {
  return {
    fetch: async (request) => {
      const path = new URL(request.url).pathname;
      if (!HELD.has(path)) return new Response("not found", { status: 404 });
      if (request.headers.get("If-None-Match") === '"same"') return new Response(null, { status: 304 });
      return new Response(`body of ${path}`, { status: 200, headers: { ETag: '"same"' } });
    },
  };
}

function recorder(): { points: Point[]; dataset: { writeDataPoint: (point: Point) => void } } {
  const points: Point[] = [];
  return { points, dataset: { writeDataPoint: (point) => void points.push(point) } };
}

async function get(path: string, headers: Record<string, string>, env: Env): Promise<Response> {
  return worker.fetch(new Request(`${ORIGIN}${path}`, { headers }), env) as Promise<Response>;
}

async function pointFor(path: string, headers: Record<string, string> = {}): Promise<Point[]> {
  const { points, dataset } = recorder();
  const response = await get(path, headers, { ASSETS: assets(), REGISTRY_COUNT: dataset });
  await response.arrayBuffer();
  return points;
}

describe("a file named by its hash", () => {
  const FILE = `/orbe/r/files/${SHA}`;
  const MISSING = `/orbe/r/files/${"0".repeat(64)}`;
  // Bytes that are not UTF-8, as a model's are.
  const BYTES = new Uint8Array([0x67, 0x6c, 0x54, 0x46, 0x00, 0xff, 0xfe, 0x80, 0x0d, 0x0a]);
  // What the asset server answers, with the headers _headers adds. It answers a Range with the whole file.
  const REGISTRY = { "Access-Control-Allow-Origin": "*", "X-Content-Type-Options": "nosniff" };
  const REVALIDATE = "public, max-age=0, must-revalidate";
  const env: Env = {
    ASSETS: {
      fetch: async (request) => {
        const path = new URL(request.url).pathname;
        const headers = { ...REGISTRY, "Cache-Control": REVALIDATE };
        if (path === MISSING) return new Response("<!doctype html>", { status: 404, headers: { ...headers, "Content-Type": "text/html" } });
        if (path.endsWith(".json")) return new Response("{}", { headers: { ...headers, "Content-Type": "application/json" } });
        const tagged = { ...headers, ETag: '"model"' };
        if (request.headers.get("If-None-Match") === '"model"') return new Response(null, { status: 304, headers: tagged });
        return new Response(BYTES, { headers: tagged });
      },
    },
  };

  test("it has a type Cloudflare compresses, the bytes it is stored with, and its cache, ETag and CORS", async () => {
    const response = await get(FILE, { "Accept-Encoding": "gzip, br, zstd" }, env);
    expect(response.status).toBe(200);
    expect(Object.fromEntries(response.headers)).toEqual({
      "access-control-allow-origin": "*",
      "cache-control": "public, max-age=31536000, immutable",
      "content-type": "text/plain",
      etag: '"model"',
      "x-content-type-options": "nosniff",
    });
    expect(new Uint8Array(await response.arrayBuffer())).toEqual(BYTES);
  });

  test("a Range is answered as the asset server answers it, with the whole file", async () => {
    const response = await get(FILE, { Range: "bytes=0-3" }, env);
    expect(response.status).toBe(200);
    expect(response.headers.get("Content-Range")).toBeNull();
    expect(new Uint8Array(await response.arrayBuffer())).toEqual(BYTES);
  });

  test("a 304, a 404 and a record keep the type and cache the asset server gave them", async () => {
    const cases: [string, Record<string, string>, number, string | null][] = [
      [FILE, { "If-None-Match": '"model"' }, 304, null],
      [MISSING, {}, 404, "text/html"],
      ["/orbe/r/led-5mm.json", {}, 200, "application/json"],
    ];
    for (const [path, headers, status, type] of cases) {
      const response = await get(path, headers, env);
      expect(response.status, path).toBe(status);
      expect(response.headers.get("Content-Type"), path).toBe(type);
      expect(response.headers.get("Cache-Control"), path).toBe(REVALIDATE);
      expect(response.headers.get("Access-Control-Allow-Origin"), path).toBe("*");
    }
  });
});

describe("the registry count", () => {
  test("it reads only the User-Agent and orbe's two count headers, and no IP reaches the point", async () => {
    const { points, dataset } = recorder();
    const request = new Request(`${ORIGIN}/orbe/r/index.json`, {
      headers: {
        "User-Agent": "orbe/0.12.0",
        "CF-Connecting-IP": "203.0.113.7",
        "X-Forwarded-For": "203.0.113.7",
        "X-Real-IP": "203.0.113.7",
      },
    });
    const read: string[] = [];
    const headers = request.headers;
    const original = headers.get.bind(headers);
    headers.get = (name: string) => {
      read.push(name.toLowerCase());
      return original(name);
    };
    const response = (await worker.fetch(request, { ASSETS: assets(), REGISTRY_COUNT: dataset })) as Response;
    expect(response.status).toBe(200);
    expect(read).toEqual(["user-agent", "x-orbe-env", "x-orbe-count"]);
    expect(points).toHaveLength(1);
    expect(JSON.stringify(points)).not.toContain("203.0.113");
  });

  test("each path kind and its record name", async () => {
    const cases: [string, string, string, number][] = [
      ["/orbe/r/index.schema.json", "schema", "", 200],
      ["/orbe/r/item.schema.json", "schema", "", 404],
      ["/orbe/r/led-5mm.json", "record", "led-5mm", 200],
      ["/orbe/r/led-5mm@0.3.0.json", "record", "led-5mm", 200],
      ["/orbe/r/led-5mm%400.3.0.json", "record", "led-5mm", 200],
      [`/orbe/r/files/${SHA}`, "file", "", 200],
      ["/orbe/r/files/abc", "other", "", 404],
      ["/orbe/r/", "other", "", 404],
      ["/orbe/r/Bad_Name.json", "other", "", 404],
      ["/orbe/r/a/b.json", "other", "", 404],
    ];
    for (const [path, kind, name, status] of cases) {
      const points = await pointFor(path, { "User-Agent": "orbe/0.12.0" });
      expect(points, path).toEqual([{ indexes: [kind], blobs: [kind, name, "orbe/0.12.0", ...NO_ENV], doubles: [status, 0] }]);
    }
  });

  test("a record the registry does not hold keeps no name", async () => {
    const points = await pointFor("/orbe/r/my-local-part.json", { "User-Agent": "orbe/0.12.0" });
    expect(points).toEqual([{ indexes: ["record"], blobs: ["record", "", "orbe/0.12.0", ...NO_ENV], doubles: [404, 0] }]);
  });

  test("a revalidated record keeps its name", async () => {
    const points = await pointFor("/orbe/r/led-5mm.json", { "User-Agent": "orbe/0.12.0", "If-None-Match": '"same"' });
    expect(points).toEqual([{ indexes: ["record"], blobs: ["record", "led-5mm", "orbe/0.12.0", ...NO_ENV], doubles: [304, 0] }]);
  });

  test("a browser is counted apart from orbe, and any other agent as other", async () => {
    const cases: [Record<string, string>, string][] = [
      [{ "User-Agent": BROWSER }, "browser"],
      [{ "User-Agent": "orbe/0.13.0-dev" }, "orbe/0.13.0-dev"],
      [{ "User-Agent": "curl/8.5.0" }, "other"],
      [{ "User-Agent": "orbe/0.12.0 extra" }, "other"],
      [{ "User-Agent": `orbe/${"1".repeat(40)}` }, "other"],
      [{ "User-Agent": "" }, "other"],
      [{}, "other"],
    ];
    for (const [headers, agent] of cases) {
      const points = await pointFor("/orbe/r/led-5mm.json", headers);
      expect(points.map((point) => point.blobs[2]), JSON.stringify(headers)).toEqual([agent]);
    }
  });

  test("orbe's facts and week's count are kept", async () => {
    const points = await pointFor("/orbe/r/index.json", {
      "User-Agent": "orbe/0.13.0",
      "X-Orbe-Env": "os=linux arch=x86_64 cmd=add ci=0 agent=claude",
      "X-Orbe-Count": "2",
    });
    expect(points).toEqual([
      {
        indexes: ["index"],
        blobs: ["index", "", "orbe/0.13.0", "linux", "x86_64", "add", "0", "claude"],
        doubles: [200, 2],
      },
    ]);
  });

  test("every value on each list is kept, in any order", async () => {
    const lists: [string, string[]][] = [
      ["os", ["linux", "macos", "windows", "other"]],
      ["arch", ["x86_64", "aarch64", "other"]],
      ["cmd", ["add", "search", "part", "blocks", "other"]],
      ["ci", ["0", "1"]],
      ["agent", ["claude", "codex", "gemini", "cursor", "copilot", "opencode", "other", "none"]],
    ];
    for (const [slot, [key, values]] of lists.entries()) {
      for (const value of values) {
        const header = `agent=none ci=1 cmd=part arch=aarch64 os=macos ${key}=${value}`.replace(new RegExp(`${key}=\\S+ `), "");
        const points = await pointFor("/orbe/r/index.json", { "User-Agent": "orbe/0.13.0", "X-Orbe-Env": header });
        expect(points[0]?.blobs[3 + slot], header).toBe(value);
      }
    }
    for (const count of ["1", "2", "3", "4"]) {
      const points = await pointFor("/orbe/r/index.json", { "User-Agent": "orbe/0.13.0", "X-Orbe-Count": count });
      expect(points[0]?.doubles, count).toEqual([200, Number(count)]);
    }
  });

  test("an unknown, malformed, oversized or hostile header is kept as other, or as no count", async () => {
    const env: [string, string[]][] = [
      ["os=linux arch=x86_64 cmd=add ci=0 agent=claude-code", ["linux", "x86_64", "add", "0", "other"]],
      ["os=Linux arch=arm64 cmd=test ci=true agent=", ["other", "other", "other", "other", "other"]],
      ["os=linux", ["linux", "other", "other", "other", "other"]],
      ["", ["other", "other", "other", "other", "other"]],
      ["garbage", ["other", "other", "other", "other", "other"]],
      ["os=linux os=macos arch=x86_64 cmd=add ci=0 agent=none", ["other", "x86_64", "add", "0", "none"]],
      ["os=linux,arch=x86_64 cmd=add ci=0 agent=none", ["other", "other", "add", "0", "none"]],
      ["os=linux  arch=x86_64\tcmd=add ci=0 agent=none", ["linux", "other", "other", "0", "none"]],
      ["os==linux arch=x86_64 cmd=add ci=0 agent=none", ["other", "x86_64", "add", "0", "none"]],
      ["__proto__=x constructor=y os=toString arch=x86_64 cmd=add ci=0 agent=none", ["other", "x86_64", "add", "0", "none"]],
      ["os=<script>alert(1)</script> arch=../../etc cmd=add ci=0 agent=none", ["other", "other", "add", "0", "none"]],
      ["os=linux arch=x86_64 cmd=add ci=0 agent=none email=me@example.com ip=203.0.113.7", ["linux", "x86_64", "add", "0", "none"]],
      [`os=linux arch=x86_64 cmd=add ci=0 agent=none ${"x".repeat(200)}`, ["other", "other", "other", "other", "other"]],
      [`os=linux arch=x86_64 cmd=add ci=0 agent=none pad=${"x".repeat(90)}`, ["other", "other", "other", "other", "other"]],
    ];
    for (const [header, blobs] of env) {
      const points = await pointFor("/orbe/r/index.json", { "User-Agent": "orbe/0.13.0", "X-Orbe-Env": header });
      expect(points, header).toHaveLength(1);
      expect(points[0]?.blobs.slice(3), header).toEqual(blobs);
      expect(JSON.stringify(points), header).not.toMatch(/example|203\.0|script|etc|x{10}|proto|constructor/);
    }
    for (const count of ["0", "5", "-1", "1.0", "01", "one", "1,1", "4".repeat(1000), "Infinity", "NaN", ""]) {
      const points = await pointFor("/orbe/r/index.json", { "User-Agent": "orbe/0.13.0", "X-Orbe-Count": count });
      expect(points[0]?.doubles, count).toEqual([200, 0]);
    }
  });

  test("a path outside the registry and a redirect write nothing", async () => {
    expect(await pointFor("/orbe/parts/", { "User-Agent": "orbe/0.12.0" })).toEqual([]);
    expect(await pointFor("/embedded/r/index.json", { "User-Agent": "orbe/0.12.0" })).toEqual([]);
  });

  test("a missing binding or a failed write leaves the request as it was", async () => {
    const throwing = {
      writeDataPoint: () => {
        throw new Error("dataset down");
      },
    };
    const rejecting = { writeDataPoint: () => Promise.reject(new Error("dataset down")) };
    const unhandled: unknown[] = [];
    const onUnhandled = (reason: unknown) => void unhandled.push(reason);
    process.on("unhandledRejection", onUnhandled);
    try {
      for (const env of [
        { ASSETS: assets() },
        { ASSETS: assets(), REGISTRY_COUNT: throwing },
        { ASSETS: assets(), REGISTRY_COUNT: rejecting },
        { ASSETS: assets(), REGISTRY_COUNT: {} },
      ]) {
        const response = await get(`/orbe/r/files/${SHA}`, { "User-Agent": "orbe/0.12.0" }, env);
        expect(response.status).toBe(200);
        expect(response.headers.get("Cache-Control")).toBe("public, max-age=31536000, immutable");
        expect(await response.text()).toBe(`body of /orbe/r/files/${SHA}`);
      }
      await new Promise((resolve) => setTimeout(resolve, 10));
    } finally {
      process.off("unhandledRejection", onUnhandled);
    }
    expect(unhandled).toEqual([]);
  });
});
