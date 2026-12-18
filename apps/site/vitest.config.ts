import { resolve } from "node:path";
import { defineConfig } from "vitest/config";

// The site's vite.config.ts starts the Cloudflare plugin and refuses an install flag other than
// "", "0" or "1". These tests import the catalog readers, the picture keys, the pages and the
// Worker's redirect.js, so they stay on this config. The brand's wordmark, which the pages' layout
// draws, imports `@/lib/cn`.
export default defineConfig({
  resolve: { alias: [{ find: /^@\//, replacement: `${resolve(import.meta.dirname, "../../packages/brand/website")}/src/` }] },
  test: { include: ["src/**/*.test.ts", "build/**/*.test.ts", "redirect.test.ts"] },
});
