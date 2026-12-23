import { cloudflare } from "@cloudflare/vite-plugin";
import tailwindcss from "@tailwindcss/vite";
import { tanstackStart } from "@tanstack/react-start/plugin/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";
import { PUBLIC, writePublic } from "./build/public.ts";

export default defineConfig(({ isPreview }) => {
  if (!isPreview) writePublic();
  return {
    publicDir: PUBLIC,
    plugins: [cloudflare({ viteEnvironment: { name: "ssr" } }), tailwindcss(), tanstackStart(), react()],
  };
});
