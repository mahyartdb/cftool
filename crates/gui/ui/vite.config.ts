import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import tailwindcss from "@tailwindcss/vite";
import path from "node:path";

// Tauri expects a fixed port in dev; the window loads from this URL.
const host = process.env.TAURI_DEV_HOST;

export default defineConfig({
  plugins: [tailwindcss(), svelte()],
  resolve: {
    alias: { $lib: path.resolve("./src/lib"), $dev: path.resolve("./src/dev") },
  },
  // Tauri loads the frontend from the binary in production; relative paths
  // keep it working wherever the app is installed.
  base: "./",
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host ? { protocol: "ws", host, port: 1421 } : undefined,
    watch: { ignored: ["**/src-tauri/**"] },
  },
  envPrefix: ["VITE_", "TAURI_ENV_*"],
  build: {
    // WebView2 is evergreen Chromium; Tauri's defaults per platform suffice.
    target: process.env.TAURI_ENV_PLATFORM === "windows" ? "chrome130" : "safari15",
    // Vite 8 minifies with Oxc; esbuild is no longer bundled.
    minify: !process.env.TAURI_ENV_DEBUG ? "oxc" : false,
    sourcemap: !!process.env.TAURI_ENV_DEBUG,
  },
});
