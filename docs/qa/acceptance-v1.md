# Acceptance record

This file records what was actually observed when the gates were run, so that
a claim of "it works" has evidence behind it. It is updated when a release is
cut. It does not replace CI: anything written here was seen on one machine, on
one network, on the date shown.

## 2026-12-05 — 0.1.0-beta.3 (`main` at `0f2840a`, before the beta.4 docs work)

Machine: Windows x64. Toolchain: `rustc`/`cargo` 1.97.1 (the declared
`rust-version = "1.97"` floor). Node 26.12.1.

### Gates

Every command CI runs, run locally in the same configuration. The frontend was
built first (`npm ci --prefix crates/gui/ui && npm run build --prefix
crates/gui/ui`), as every CI job does.

| Gate | Command | Result |
| --- | --- | --- |
| Format | `cargo fmt --all -- --check` | clean |
| Lint | `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` | clean |
| Tests | `cargo nextest run --workspace --all-features --locked` | **108 run: 108 passed, 0 failed, 2 skipped** |
| Doctests | `cargo test --doc --workspace --all-features --locked` | pass (the workspace declares no doctests) |
| Rustdoc | `cargo doc --workspace --no-deps --all-features --locked` with `RUSTDOCFLAGS=-D warnings` | clean |
| Dependencies | `cargo deny check` | pass; warnings only for duplicate crate versions, which `deny.toml` sets to `warn` |
| Frontend | `npm run build` (Vite) | built; bundle 480 kB JS, 84 kB CSS |
| Frontend | `npm run check` (`svelte-check`) | 0 errors, 0 warnings |

The two skipped tests are the `#[ignore]` live tests in `cftool-warp`; see
[Live tests](#live-tests).

### Known failure: `npm run typecheck`

`tsc --noEmit` exits 2 with three `TS2614` errors in the vendored shadcn-svelte
re-export files (`components/ui/button/index.ts`, `components/ui/tabs/index.ts`).
This predates this record — it was introduced with the Tauri rebuild in
`cdfa4db` — and is **not a CI gate**: CI builds the frontend with Vite, which
does not type-check, and runs `svelte-check` nowhere. `svelte-check` itself
reports the frontend clean. The `typecheck` script is therefore not evidence of
anything today; treat it as a known broken check until the re-exports are fixed.

### Behaviour checked by running the CLI

Each row is a command that was run and its observed exit code and output.

| Command | Observed |
| --- | --- |
| `cftool --version` | `cftool 0.1.0-beta.3`, exit 0 |
| `cftool modules` | lists `warp` and `cdn`, exit 0 |
| `cftool bogus` | `error: unrecognized subcommand 'bogus'`, exit 2 |
| `cftool modules --nope` | `error: unexpected argument '--nope' found`, exit 2 |
| `cftool` (no arguments) | usage, exit 2 |
| `cftool ranges refresh` | prints the compiled-snapshot line, exit 0 |
| `cftool warp identity show` | prints nothing, exit 0 |
| `cftool warp-scan --cidr 192.0.2.0/31` | `allowlist violation: custom CIDR … is outside the WARP endpoint pools`, exit 3 |
| `cftool warp-scan --pool custom` | ``invalid option `cidr`: pool custom requires at least one CIDR``, exit 1 |
| `cftool warp-scan --scan-timeout 5` | `warp plan needs at least 83s scan_timeout: ceil(112 addresses / 512) = 1 waves * 54 ports * 1525ms per probe`, exit 3 |
| `cftool warp-scan --enable-v6 --v6-samples 10` | `enable_v6 requires v6_samples >= 64 (got 10)`, exit 3 |
| `cftool cdn-scan --concurrency 9999` | ``invalid option `concurrency`: 9999 is outside 1..=512``, exit 1 |
| `cftool cdn-scan --all-ips` | `--all-ips plans 1,524,736 targets and 7,623,680 charged packets, over the 250,000 charged-packet ceiling; use --sample-per-subnet 2 --scan-timeout 300`, exit 3 |
| `cftool cdn-scan --scan-timeout 0` | `scan timeout 0s is below the 150s floor (30 waves x 5000ms per probe)`, exit 3 |
| `cftool cdn-scan --mode http` | ``invalid option `attempts`: http mode fixes attempts at 1``, exit 1 |
| `cftool cdn-scan --mode http --attempts 1` | runs |
| `cftool cdn-scan --cfcolo FRA` | ``invalid option `cfcolo`: colo pinning requires mode 'http'``, exit 1 |
| `cftool cdn-scan --speed --scan-timeout 1` | floor message names 250 s, exit 3 |
| `cftool warp export --endpoint nope` | ``invalid option `endpoint`: expected ip:port``, exit 1 |
| `cftool warp export --endpoint 1.2.3.4:1 --format nope` | clap value error, exit 2 |
| `--json` with `--csv -` | JSON is written; CSV is ignored |

A scripted scan (`--features mock`, `--mock script.json`) was used for the
output-format checks so that no network traffic was sent: `--json` produced the
document with `module`, `started_at`, `wall_time` (integer ms), the four-field
`totals` and per-column `findings`; `--csv -` produced the declared headers and
one row per finding; the table is a Markdown-style table.

### Behaviour checked by running the desktop app

The release binary (`cargo build --release --locked -p cftool-gui --features
cftool-gui/custom-protocol`) was launched and driven through the Windows
accessibility tree.

- A default WARP scan against the live network completed in 17.3 s with
  `5461 probed · 410 alive · 360 filtered`; 50 rows were visible and 360 hidden
  behind **Show filtered**, matching the `results` default of 50. A second run
  on a later launch reported `5765 probed · 482 alive · 432 filtered` in 17.9 s.
- The per-row **Export config** button opened the dialog for that endpoint. The
  preview showed the private key masked and the peer public key in clear.
- Switching from the WARP scanner to the CDN scanner and back **discarded the
  scan results**; the table reported `0 rows`.
- The window resizes correctly from its 1100×760 default; the options form and
  the results table scroll independently.

Not exercised: the **Identity…** dialog, **Register identity**, the **Cancel**
button, a CDN scan from the GUI, the **Show filtered** toggle, and the **Copy**
and **Save…** buttons.

### Live tests

The two `#[ignore]` tests were **not run**:

- `cftool_warp::probe::tests::live_handshake_against_engage_endpoint`
- `cftool_warp::tunnel::tests::live_tier2_against_engage_endpoint`

They need a registered identity and contact Cloudflare; run them with
`cargo test -p cftool-warp -- --ignored`. The live WARP scan driven through the
GUI above exercises the same handshake path end to end, but is not a substitute
for running the tests.

### Product defects observed, not fixed

These are tracked as GitHub issues. None is a regression from this record; all
were present in `0f2840a`.

1. `cftool warp identity show` prints nothing.
2. `cftool cdn-scan --mode http` is refused at its defaults; it needs
   `--attempts 1`. The intended per-mode default for `attempts` and
   `timeout-per-probe` is not implemented.
3. `--quiet` is accepted and never read.
4. The CLI prints no progress during a scan.
5. Config files are not validated: unknown keys are silently ignored,
   statically-defaulted options cannot be set from the file, and the
   `config init` template names keys that are not options.
6. `--speed-max-bytes` limits each download, not the whole scan.
7. The desktop app discards results when the scanner is switched, has no
   CSV/JSON export of findings, and shows no rows until a scan ends.
8. The desktop app's identity dialog closes on a rejected key instead of
   showing the error beside the form. `runCommand` in `bridge.ts` swallows the
   failure with `Effect.catch`, so the dialog's own `catch` never runs and
   `confirm()` falls through to `onClose()`; the reason appears only in the
   notice line behind the closed dialog.
9. `npm run typecheck` fails (see above).
10. `anyhow` is declared as a dependency in four of the five crates (all but
    `cftool-gui`) and used in none;
    `cftool_core::result::GenerationId` is dead code. Neither is a defect in
    behaviour; both are leftovers.

## Historical: 2026-11-19 — v1 acceptance (pre-release)

The original v1 acceptance run, kept for the record. It describes a GUI that
has since been replaced and reports gaps that have since been closed.

- Toolchain: rustc/cargo 1.97.1. Workspace crates: `cftool-core`,
  `cftool-warp`, `cftool-cdn`, `cftool` (CLI) and `cftool-gui`.
- Gates observed then: `cargo fmt`, `cargo clippy -- -D warnings`,
  `cargo check --features mock` clean; `cargo test --workspace --features mock`
  61 passed, 0 failed.
- A scripted end-to-end scan produced a `ScanSummary` with `probed: 3`,
  `alive: 2` and a cookie finding carrying a null RTT.
- Gaps recorded then: the live tests were not run; the registration TLS path
  was unverified against the live API; the CDN download phase was not wired
  into `finalize`; the GUI had not been manually exercised; WARP tier 2 was
  not implemented.

Since then the download phase and tier 2 ship, registration parses Cloudflare's
current response, and the GUI has been rebuilt and driven live (above).
