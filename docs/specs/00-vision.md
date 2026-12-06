# cftool — Vision & Product Spec

- Status: Shipped (0.1.0-beta.3)
- Date: 2026-12-05
- Depends on: nothing

These documents are cftool's internal design specs. The authoritative
user-facing documentation is the guides under `docs/`, published at
<https://mahyartdb.github.io/cftool/>; the spec set's index and reading
order live in `docs/specs/README.md`.

## 1. One-line definition

cftool is a modular Cloudflare network toolkit: pluggable scanner modules (the WARP endpoint scanner, the CDN edge-IP scanner), one shared probe engine, and two frontends — a CLI and a Tauri 2 + Svelte 5 GUI — built on the same core.

## 2. Why this exists

Cloudflare's WARP endpoints and CDN edge IPs vary enormously in latency and reliability depending on where you are — especially from networks where Cloudflare traffic is deprioritized or throttled. The communities that live with this daily (Iran, Russia, China) have built excellent single-purpose tools (bepass-org's WARP tools, XIU2/CloudflareSpeedTest, wgcf). Each is standalone, each reinvents scanning, none share an engine or a UI.

cftool consolidates the *techniques* those tools pioneered into one clean, modular Rust toolkit that we own and can extend: find the fastest healthy WARP endpoint; find the fastest healthy CDN edge IP for your network; export the winners.

## 3. Product principles

1. **Modules are citizens, not plugins-as-afterthought.** Adding a scanner module requires zero edits to core and a minimum of frontend edits: a new crate, one `.register(...)` line per frontend, and the manifest entries that crate needs — plus, today, one per-module `match` arm per frontend (`01-architecture.md` §5.1, a known deviation from the zero-frontend-edit bar). Removing a module must leave the rest fully functional.
2. **One engine, every scanner.** Concurrency, timeouts, cancellation, output, and progress live in core. A module writes *what to probe and how to judge it*, never *how to run the loop*.
3. **Honest numbers.** Latency figures must mean what they say (TCP handshake time, UDP handshake RTT, TTFB, download rate). No silent retries inflating results; loss rates reported, not hidden.
4. **Legal & polite by construction.** The tool scans only Cloudflare's own published/known service ranges, at the capped volume in §3.1. No arbitrary-internet scanning, no rate-limit evasion, no abuse features. This is a hard product boundary, not a suggestion.
5. **CLI-first ergonomics, GUI-first experience.** The CLI is scriptable and composable (JSON/CSV out, exit codes). The GUI (Tauri 2 + Svelte 5) makes the same capability feel native and fast. Same core, same results.
6. **The user's machine is the limit.** Defaults must work on ordinary hardware/networks; heavy sweeps are opt-in.

### 3.1 Volume budget (normative)

This table is normative for module defaults. A module may choose lower values, never higher; a module that needs more is a change to this document first. The 4,096 concurrency cap is the only overridable ceiling — every other row is a fixed limit.

| Budget | Limit |
| --- | --- |
| Concurrent outbound probes | module default ≤ 512; a user override may raise it up to the engine's hard ceiling of 4,096 (`HARD_CONCURRENCY_CEILING`, `01-architecture.md` §9) — a module may enforce a stricter ceiling (cdn: 512 tcp / 200 http) |
| Packets emitted per scan | ≤ 250,000 — the charged packet count is endpoints × (attempts per probe + warm-ups per probe + noise datagrams per probe) |
| Attempts per probe | 1..4 measurement tries of one endpoint; the retry-vs-fixed choice is module policy (cdn fixes 4 tries per endpoint in tcp mode and 1 in http mode; warp makes 1) |
| Endpoints per address | the ports the module tries for that address — warp: discovery (primary four, then up to the 54-port list, stopping at the first answer) / 1 pinned / 4 standard / 54 full; cdn: 1 |
| Scans per process | 1 at a time |
| HTTP-mode concurrency | ≤ 200 — higher rates have been observed to trigger temporary Cloudflare-side rate limiting |
| Download/throughput phase | ≤ 512 MB **per candidate** (`speed-max-bytes`, 1–512 MB per download), ≤ 10 candidates — the cap is applied to each candidate's download (`crates/modules/cdn/src/finding.rs`), so N candidates can together transfer up to N × 512 MB; a per-scan budget does not exist |
| Target space | Cloudflare-owned ranges only, enforced at runtime (`01-architecture.md` §3, §6) |

An **address** is a network address the module tests. An **endpoint** is an (address, port) pair — the unit the engine probes. A **probe** is one endpoint's measurement, made as 1..4 **attempts**: the first try plus up to 3 retries, counted and reported in `ProbeOutcome.attempts` (core never retries; the module's probe does). The **charged packet count** is the total packets a scan may emit — endpoints × (attempts + warm-up connections + noise datagrams) — so the 250,000 ceiling bounds emitted packets, not merely measurements. Shipped defaults:

- cdn tcp: 5,956 × (4 + 1 + 0) = 29,780 packets.
- warp discovery/light (the default): 112 addresses × 54 ports = 6,048 endpoints × (1 + 1 + 5) = 42,336 packets.
- warp `full` over whole /24s (`sample-per-subnet 256`): 3,584 × 54 = 193,536 endpoints charging 387,072 packets even with noise off (1,354,752 at the default `light`, 10,063,872 at `heavy`) — rejected by the ceiling.

`port-mode full` is therefore not a loophole. The packet ceiling is also what makes principle 4 concrete: the same 250,000 is the scan's emission budget, checked at plan time (`01-architecture.md` §9) before any socket opens.

## 4. Goals

- G1: Cargo workspace with `core`, two scanner module crates (`warp`, `cdn`), `cli`, `gui`.
- G2: `warp-scan` finds alive WARP endpoints by performing real WireGuard Noise_IKpsk2 handshakes with a registered WARP identity (naive UDP probes are silently dropped by WARP servers — see research §2.3), over the community-proven endpoint pools and port set, with port discovery as the default (`02-warp-scan.md`).
- G3: `cdn-scan` measures Cloudflare CDN edge latency (TCP handshake + optional HTTP TTFB + optional speed test) over Cloudflare's published IP ranges (`03-cdn-scan.md`).
- G4: CLI binary `cftool` with per-module subcommands, module-declared commands (`cftool warp identity …`, `cftool warp export`), table/JSON/CSV output, and clean Ctrl-C. The CLI renders no live progress: nothing is printed between start and the final table.
- G5: Tauri 2 + Svelte 5 GUI with sidebar module navigation, per-module option forms rendered from each module's declaration, a live progress bar with Cancel, and a results table. Rows render once, after finalize; a per-row button exports a WARP client config. The GUI has no CSV/JSON export of findings.
- G6: All scanner results share one result model, so export/copy/parsing is identical in both frontends.

## 5. Non-goals

- N1: Not a VPN/proxy client. cftool finds endpoints; it does not tunnel through them as a data path. The warp module's tier-2 in-tunnel validation (`--validate`) is a measurement harness — a userspace WireGuard tunnel that measures, then tears down (`02-warp-scan.md` §9) — never a general transport.
- N2: No MASQUE/CONNECT-IP transport, and no AmneziaWG obfuscation on the probe path. The former "no config export" non-goal was lifted: `cftool warp export` ships and renders `wg`, `awg` and `mihomo` configs for the stored identity; usque-style MASQUE configs are deliberately absent, because no honest one can be rendered from a WireGuard identity (`02-warp-scan.md` §7, §10.1). The warp module's *identity bootstrap* (registering a WARP identity via the official client API so handshake probes are accepted) remains in scope because the scanner cannot work without it (research §2.3, §2.7).
- N3: No scanning outside Cloudflare-owned space. Two tiers. **Global gate:** every plan is validated at runtime against the module's declared Cloudflare-owned policy and rejected otherwise, whatever the module (`01-architecture.md` §3, §6). **Per-module policy:** inside that gate each module applies a stricter policy, and a module's policy only ever narrows the gate, never widens it — `cdn-scan` scans only Cloudflare's published CDN ranges and accepts no custom input (`03-cdn-scan.md` §2.2); `warp-scan` accepts custom CIDRs only from the WARP endpoint-pool superset (`02-warp-scan.md` §2.2). Full arbitrary-range scanning is out of scope.
- N4: No dynamic plugin loading (.dll/.so). Modules are compile-time crates (see `01-architecture.md` §5 for the decision and the future path).
- N5: No DNS-over-HTTPS resolver module, no proxy-protocol testing.

## 6. Users

- Primary: a technical user who wants working Cloudflare endpoints/edges fast — a desktop GUI for the run, a CLI for scripting. The Windows desktop is the platform that gets the most attention; the code stays portable (CI builds Linux, Windows and macOS).
- Secondary: technical users on throttled or deprioritized networks (the IR/RU/CN contexts §2 describes) who today juggle single-purpose tools with no shared engine.

## 7. Success criteria

| # | Criterion | Load config | Check |
| --- | --- | --- | --- |
| S1 | `cargo build --release` produces one CLI exe and one GUI exe | release profile, clean checkout | build output lists `cftool` and `cftool-gui`; exercised by the Release workflow on every tag |
| S2 | The default warp scan completes well inside the 90 s default ceiling on a consumer connection. Coverage against warp-plus is observed, not gated: the tools are stochastic and a gap is written up as a finding, never a build failure | the default plan: 112 addresses (8 per /24) in discovery mode, 6,048 endpoints, 42,336 charged packets, concurrency 512; the plan's feasibility floor is ≈ 83 s, inside the ceiling | the live `#[ignore]` tests in `02-warp-scan.md` §11 and the acceptance record (`docs/qa/acceptance-v1.md`, measured 17.3 s / 17.9 s end-to-end through the GUI) |
| S3 | A cdn latency scan of Cloudflare's published v4 ranges completes inside the 180 s default ceiling, warm-up included | cdn-scan tcp at module defaults (5,956 targets, concurrency 200, 4 attempts + 1 warm-up per target); the plan's floor is 150 s | `03-cdn-scan.md` §7 T4 (ignored-live) |
| S4 | Module-removal job: delete one module crate, its manifest entries and its frontend wiring — both frontends build and the remaining module runs a scan. The real edit set is larger than one registration line per frontend (per-module `match` arms, `01-architecture.md` §5.1) | one run per module | scripted removal + `cargo build --release` for both frontends + the surviving module's scan |
| S5 | Cancelling a scan halts it within 500 ms of the token firing, with partial results kept and `totals.cancelled = true` | any scan | core test C4 (`01-architecture.md` §11). The design's other half — a finished probe's result visible within 1 s — is **not shipped**: the CLI prints nothing during a scan and the GUI renders rows once, after finalize. Known defect, tracked separately |

## 8. Name and license

- Crate/binary prefix: `cftool` (workspace crates `cftool-core`, `cftool-warp`, `cftool-cdn`, `cftool` with lib `cftool_cli`, and `cftool-gui`; binaries `cftool` and `cftool-gui`).
- License: MIT for all workspace crates.

## 9. Decisions

- **Name: `cftool`.** Settled — the workspace, binaries and crates.io packages all carry it; a rename is no longer mechanical, so it would be a deliberate major decision, not an open question.
- **Distribution: GitHub Releases plus crates.io.** The `Release` workflow builds Windows x86_64, macOS arm64 and Linux x86_64 archives (with `SHA256SUMS` and build-provenance attestation) for every valid `v*` tag, and publishes the CLI crates (`cftool-core`, `cftool-warp`, `cftool-cdn`, `cftool`) to crates.io when the repository's `PUBLISH_TO_CRATES_IO` variable is true. `cftool-gui` is not published to crates.io — it is a Tauri binary whose frontend must be built at package time, not a library.
