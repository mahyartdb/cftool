// Dev-only stand-in for the Tauri backend: lets `vite dev` run in a plain
// browser so the real components can be driven with worst-case data. Never
// loaded outside `import.meta.env.DEV` (see main.ts), so it never ships.
import { mockIPC } from "@tauri-apps/api/mocks";
import type { ModuleDecl } from "$lib/schemas";

// The wire shape Rust sends: `Option<T>` is `null` when absent, before the
// bridge's schemas decode it. `ModuleDecl` is the decoded type, so this is
// declared structurally instead.
type WireModule = {
  id: string;
  name: string;
  description: string;
  options: { key: string; kind: string; variants: string[]; default: unknown; resolved_default: string | null; help: string }[];
  columns: { key: string; header: string }[];
  actions: { id: string; label: string; kind: string; target: string }[];
  dialogs: { id: string; title: string; fields: { key: string; secret: boolean; help: string }[]; confirm_command: string }[];
};

type Cell = { key: string; value: unknown };

const opt = (
  key: string,
  kind: string,
  def: unknown,
  resolved: string | null,
  help: string,
  variants: string[] = [],
): WireModule["options"][number] => ({ key, kind, variants, default: def, resolved_default: resolved, help });

export const WARP: WireModule = {
  id: "warp",
  name: "WARP endpoint scanner",
  description: "Probes Cloudflare WARP endpoint pools with WireGuard handshakes",
  options: [
    opt("pool", "enum", null, "default", "Pool to scan; a non-empty cidr selects custom.", ["default", "classic", "custom"]),
    opt("cidr", "list", null, null, "Explicit CIDR ranges to scan instead of the built-in pool."),
    opt("sample-per-subnet", "number", 8, null, "Addresses sampled per /24 subnet (1-256); 256 scans the whole /24."),
    opt("v6-samples", "number", 256, null, "IPv6 endpoints sampled (1-65535)."),
    opt("enable-v6", "bool", false, null, "Also probe IPv6 endpoints."),
    opt("port-mode", "enum", null, "discovery", "UDP ports per endpoint: discovery (primary four, then all 54, stop at first answer), pinned (2408), standard (4), or full (54).", ["discovery", "pinned", "standard", "full"]),
    opt("port", "number", null, null, "Pin every endpoint to one UDP port; overrides port-mode."),
    opt("sweep-ports", "enum", null, "first", "first: keep the first answering port per endpoint. open: report every answering port as its own row.", ["first", "open"]),
    opt("timeout-per-probe", "number", 1500, null, "Per-probe timeout in milliseconds (200-5000)."),
    opt("concurrency", "number", 512, null, "Maximum probes in flight (1-4096)."),
    opt("max-rtt", "number", 2000, null, "Drop endpoints slower than this many milliseconds (2000 keeps everything that answers on a slow network; lower it to rank a healthy one)."),
    opt("results", "number", 50, null, "Number of endpoints to report, best first; the rest are kept but hidden behind Show filtered."),
    opt("validate-count", "number", 10, null, "How many of the top endpoints tier 2 brings a tunnel up for (1-50)."),
    opt("noise", "enum", null, "light", "Masking noise per probe: off, light, or heavy.", ["off", "light", "heavy"]),
    opt("scan-timeout", "number", 90, null, "Overall scan budget in seconds."),
    opt("validate", "bool", false, null, "Bring up a real tunnel to the top results: measures in-tunnel ping and loss, detects torn-down endpoints, and reads the exit colo and country."),
    opt("tunnel-concurrency", "number", 10, null, "Concurrent tier-2 tunnels (1-64)."),
    opt("node", "list", null, null, "Keep only these colos (IATA codes, comma separated); empty keeps all."),
    opt("country", "list", null, null, "Keep only these exit countries (ISO codes, comma separated); empty keeps all."),
    opt("exclude-node", "list", null, null, "Drop these colos (IATA codes, comma separated); empty drops none."),
    opt("exclude-country", "list", null, null, "Drop these exit countries (ISO codes, comma separated); empty drops none."),
  ],
  columns: [
    { key: "endpoint", header: "Endpoint" },
    { key: "rtt_ms", header: "RTT (ms)" },
    { key: "tun_rtt_ms", header: "Tunnel RTT (ms)" },
    { key: "loss_pct", header: "Loss %" },
    { key: "status", header: "Status" },
    { key: "colo", header: "Colo" },
    { key: "exit_country", header: "Exit country" },
    { key: "node_location", header: "Node location" },
    { key: "noise_preset", header: "Noise preset" },
  ],
  actions: [
    { id: "identity", label: "Identity…", kind: "open-dialog", target: "identity" },
    { id: "register", label: "Register identity", kind: "run-command", target: "identity register" },
  ],
  dialogs: [
    {
      id: "identity",
      title: "WARP identity",
      fields: [
        { key: "private_key", secret: true, help: "WARP private key." },
        { key: "peer_public_key", secret: false, help: "Peer public key." },
        { key: "endpoint", secret: false, help: "Endpoint host and port." },
        { key: "reserved", secret: false, help: "Reserved bytes, comma separated." },
      ],
      confirm_command: "identity save",
    },
  ],
};

export const CDN: WireModule = {
  id: "cdn",
  name: "CDN edge IP scanner",
  description: "Measures Cloudflare published edge ranges (CFST methodology)",
  options: [
    opt("mode", "enum", null, "tcp", "Scan mode: tcp probes the Cloudflare edge directly, http resolves and pins colos.", ["tcp", "http"]),
    opt("port", "number", 443, null, "TCP port probed on each edge IP."),
    opt("attempts", "number", 4, null, "Probes per IP, fixed at 4 for tcp and 1 for http."),
    opt("v6", "bool", false, null, "Include IPv6 addresses in the scan."),
    opt("v6-samples", "number", 16, null, "Number of IPv6 addresses to sample."),
    opt("all-ips", "bool", false, null, "Scan every resolved IP instead of a sample."),
    opt("sample-per-subnet", "number", 1, null, "Addresses sampled per IPv6 /64 subnet."),
    opt("concurrency", "number", 200, null, "Maximum probes in flight, up to 512 for tcp and 200 for http."),
    opt("timeout-per-probe", "number", 1000, null, "Per-probe timeout in milliseconds."),
    opt("max-rtt", "number", 200, null, "Reject IPs whose best RTT exceeds this many milliseconds."),
    opt("min-rtt", "number", 0, null, "Reject IPs faster than this many milliseconds."),
    opt("max-loss", "number", 20, null, "Reject IPs whose packet loss exceeds this percentage."),
    opt("cfcolo", "list", null, null, "Preferred Cloudflare colos for http mode, such as FRA or AMS."),
    opt("speed", "bool", false, null, "Run a download speed test on the surviving IPs."),
    opt("speed-count", "number", 10, null, "Number of IPs included in the speed test."),
    opt("speed-time", "number", 10, null, "Seconds each speed test may run."),
    opt("speed-min", "number", 0, null, "Minimum MB/s an IP must reach to stay in the results."),
    opt("speed-max-bytes", "number", 512, null, "Download cap per speed test in megabytes."),
    opt("speed-url", "text", null, null, "HTTPS URL used for the speed test download."),
    opt("scan-timeout", "number", 180, null, "Overall scan budget in seconds."),
  ],
  columns: [
    { key: "ip", header: "IP" },
    { key: "rtt_ms", header: "RTT (ms)" },
    { key: "loss_pct", header: "Loss (%)" },
    { key: "attempts", header: "Attempts" },
    { key: "port", header: "Port" },
    { key: "colo", header: "Colo" },
    { key: "speed_mb_per_s", header: "Speed (MB/s)" },
    { key: "truncated", header: "Truncated" },
    { key: "status", header: "Status" },
  ],
  actions: [],
  dialogs: [],
};

export type Dataset = "demo" | "worst" | "empty" | "one" | "thousand";
export const DATASETS: Dataset[] = ["demo", "worst", "empty", "one", "thousand"];

const row = (cells: Cell[], filtered = false) => ({ cells, filtered });
const warpCols = ["endpoint", "rtt_ms", "tun_rtt_ms", "loss_pct", "status", "colo", "exit_country", "node_location", "noise_preset"] as const;
const cdnCols = ["ip", "rtt_ms", "loss_pct", "attempts", "port", "colo", "speed_mb_per_s", "truncated", "status"] as const;

function zip(keys: readonly string[], values: unknown[]): Cell[] {
  return keys.map((key, i) => ({ key, value: values[i] }));
}

const v6 = (n: number) => `[2606:4700:d0::a29f:c${(n % 10)}01]:2408`;

/** A believable mixed result set: the kind a real scan produces. */
export function demoRows(moduleId: string) {
  if (moduleId === "warp") {
    return [
      row(zip(warpCols, ["162.159.197.1:2408", 12.125, 38.5, 0, "alive", "FRA", "DE", "", "light"]), true),
      row(zip(warpCols, ["162.159.192.1:2408", 48.372, null, null, "alive", null, null, null, "light"])),
      row(zip(warpCols, ["162.159.195.1:2408", 61.9, 80.2, 0, "alive", "FRA", "DE", "", "light"])),
      row(zip(warpCols, ["188.114.96.1:2408", 74.1, null, null, "cookie", null, null, null, "light"])),
      row(zip(warpCols, ["[2606:4700:d0::a29f:c001]:2408", 93.44, 120.1, 10, "torn-down", "AMS", "NL", "", "heavy"])),
    ];
  }
  return [
    row(zip(cdnCols, ["104.16.0.1", 8.4, 0, 4, 443, null, null, false, "ok"]), true),
    row(zip(cdnCols, ["104.16.1.1", 9.75, 0, 4, 443, "FRA", 12.3, false, "ok"])),
    row(zip(cdnCols, ["172.64.0.1", 11.2, 25, 4, 443, "FRA", 8.9, true, "ok"])),
    row(zip(cdnCols, ["2606:4700::1", 14.3, 0, 4, 443, null, null, false, "ok"])),
    row(zip(cdnCols, ["104.16.2.1", 30.1, 50, 4, 443, null, null, false, "origin-suspect"])),
  ];
}

/** Real shapes at their worst, mixed across rows the way real data arrives. */
export function worstRows(moduleId: string) {
  if (moduleId === "warp") {
    return [
      // Row 1: validated row. node_location is always "" once meta lands, never null.
      row(zip(warpCols, ["[2606:4700:d0::a29f:c601]:2408", 123.456, 987.654, 33.333333333333336, "torn-down", "SJC", "US", "", "heavy"]), true),
      // Row 2: an unvalidated cookie row: every optional cell is null, shown as "—".
      row(zip(warpCols, ["[2606:4700:d0::a29f:c701]:2408", null, null, null, "cookie", null, null, null, "light"])),
      // Row 3: worst legitimate numbers.
      row(zip(warpCols, ["[2606:4700:d0::a29f:c801]:2408", 4294967.295, 4294967.295, 100, "alive", "DME", "RU", "", "off"])),
      // Row 4: ordinary v4 endpoint beside the monsters.
      row(zip(warpCols, ["162.159.192.1:2408", 12.1, 20, 0, "alive", "FRA", "DE", "", "light"])),
      // Row 5: loss with a float tail (1 of 3 probes lost).
      row(zip(warpCols, ["162.159.195.1:2408", 15.3, 22.7, 33.333333333333336, "alive", "ARN", "SE", "", "light"])),
    ];
  }
  return [
    // Row 1: IPv6 with speed, truncated, all optionals filled.
    row(zip(cdnCols, ["2606:4700:34c0::6810:1c2e", 4294967.295, 100, 4, 65535, "SJC", 12345.678, true, "ok"]), true),
    // Row  2: tcp mode: colo and speed are always null, so "—" twice.
    row(zip(cdnCols, ["2606:4700:34c0::6810:1c2f", 3.5, 25, 4, 443, null, null, false, "ok"])),
    // Row 3: origin-suspect with the float tail.
    row(zip(cdnCols, ["104.16.0.1", 9.1, 33.333333333333336, 4, 443, null, null, false, "origin-suspect"])),
    // Row 4: zero everywhere.
    row(zip(cdnCols, ["1.1.1.1", 0, 0, 1, 1, null, 0, false, "ok"])),
  ];
}

const n = (moduleId: string, i: number) => {
  const keys = moduleId === "warp" ? warpCols : cdnCols;
  const ip = i % 3 === 0 ? v6(i) : `162.159.${(i >> 8) & 255}.${i & 255}:2408`;
  return row(zip(keys, moduleId === "warp"
    ? [ip, 20 + i, 40 + i, 0, "alive", "FRA", "DE", "", "light"]
    : [ip, 20 + i, 0, 4, 443, "FRA", 10.5, false, "ok"]));
};

export function rowsFor(moduleId: string, dataset: Dataset) {
  if (dataset === "demo") return demoRows(moduleId);
  if (dataset === "worst") return worstRows(moduleId);
  if (dataset === "empty") return [];
  if (dataset === "one") return [worstRows(moduleId)[0]!];
  return Array.from({ length: 1000 }, (_, i) => n(moduleId, i));
}

/** Installs the mock backend. `state` is shared so the toggle can rewrite it. */
export function installMock(state: { dataset: Dataset }) {
  mockIPC(async (cmd, args) => {
    const moduleId = (args as { moduleId?: string } | undefined)?.moduleId;
    switch (cmd) {
      case "list_modules":
        return [WARP, CDN];
      case "identity_status":
        return { present: true };
      case "start_scan": {
        // Deliver rows and a summary the way the real runner does: as events.
        const rows = rowsFor(moduleId ?? "warp", state.dataset);
        setTimeout(() => {
          void emitRows(rows);
          void emitDone({ ok: true, error: null, probed: rows.length * 40, alive: rows.length, filtered: rows.filter((r) => r.filtered).length, cancelled: false, wall_ms: 1284_000 });
        }, 400);
        return null;
      }
      case "cancel_scan":
        return null;
      case "run_command":
        throw new Error("network failure for `api.cloudflareclient.com`: error sending request for url (https://api.cloudflareclient.com/v0a2158/reg): client error (Connect): tcp connect error: Due to restrictions in effect on this computer, a network connection cannot be established (os error 1231)");
      case "export_config":
        return "[Interface]\nPrivateKey = yK3XJw8PzQ2mR7tVb9nC4hL6dS1fG0aE5uT8iO3pZqN=\nAddress = 172.16.0.2/32\nAddress = 2606:4700:110:8f81:d551:cf35:96eb:f682/128\nDNS = 1.1.1.1\nMTU = 1280\n[Peer]\nPublicKey = bmXOC+F1FxEMF9dyiK2H5/1SUtzH0JuVo51h2wPfgyo=\nAllowedIPs = 0.0.0.0/0\nAllowedIPs = ::/0\nEndpoint = engage.cloudflareclient.com:2408\n";
      case "export_file":
        return false;
      default:
        return null;
    }
  }, { shouldMockEvents: true });
}

// `emit` goes through the same mocked IPC, so the listeners the bridge
// registered with `listen` receive these exactly as they would from Rust.
import { emit } from "@tauri-apps/api/event";
const emitRows = (rows: unknown) => emit("scan-rows", rows);
const emitDone = (payload: unknown) => emit("scan-done", payload);
