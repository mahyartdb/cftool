// Dev-only dataset switch for driving the UI with worst-case data. Plain
// chrome on purpose: it is not part of the design under test.
import { DATASETS, type Dataset } from "./mock-ipc";

const KEYS: Record<Dataset, string> = {
  demo: "Demo",
  worst: "Worst case",
  empty: "Empty",
  one: "One",
  thousand: "1,000 rows",
};

export function currentDataset(): Dataset {
  const v = new URLSearchParams(location.search).get("data");
  return (DATASETS as string[]).includes(v ?? "") ? (v as Dataset) : "demo";
}

/** Fixed bottom-center segmented control; selecting writes `?data=` and reloads. */
export function mountToggle() {
  const bar = document.createElement("div");
  bar.setAttribute("role", "group");
  bar.setAttribute("aria-label", "Demo data switch (dev only)");
  bar.style.cssText =
    "position:fixed;bottom:12px;left:50%;transform:translateX(-50%);z-index:9999;" +
    "display:flex;gap:2px;padding:3px;border-radius:8px;background:#e5e5e5;border:1px solid #c4c4c4;" +
    "font:12px/1 system-ui,sans-serif;color:#222";

  const active = currentDataset();
  for (const ds of DATASETS) {
    const b = document.createElement("button");
    b.type = "button";
    b.textContent = KEYS[ds];
    b.style.cssText =
      "border:0;border-radius:6px;padding:5px 9px;cursor:pointer;font:inherit;" +
      (ds === active ? "background:#fff;color:#000;box-shadow:0 1px 2px rgba(0,0,0,.2);" : "background:transparent;color:#444;");
    b.onclick = () => {
      const url = new URL(location.href);
      url.searchParams.set("data", ds);
      location.replace(url);
    };
    bar.append(b);
  }
  document.body.append(bar);
}
