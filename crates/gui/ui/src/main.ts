import { mount } from "svelte";
import "./app.css";
import App from "./App.svelte";

async function boot() {
  // `vite dev` in a plain browser has no Tauri IPC. Stand one in so the real
  // components can be exercised; gated on DEV so this never reaches a build.
  if (import.meta.env.DEV && !("__TAURI_INTERNALS__" in window)) {
    const { installMock } = await import("$dev/mock-ipc");
    const { currentDataset, mountToggle } = await import("$dev/toggle");
    installMock({ dataset: currentDataset() });
    mountToggle();
  }
  const app = mount(App, { target: document.getElementById("app")! });
  return app;
}

void boot();
