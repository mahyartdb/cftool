# cftool — CLI Spec

- Status: Shipped (0.1.0-beta.3)
- Date: 2026-12-05
- Depends on: `00-vision.md`, `01-architecture.md`; module specs for option semantics

## 1. Binary

`cftool` — one native executable (crates/cli), built from a `[[bin]]` and a `[lib]` target in the same package. Windows is the platform that gets the most attention; the code is `std`/tokio portable and CI builds and tests it on Windows, macOS and Linux (`06-qa.md` §1). Subcommands mirror the module registry: help, flag parsing and the per-module command groups are generated from each module's `OptionsSpec` and `SubcommandSpec`, so a module's command surface cannot be declared by hand. The `[lib]` target (`cftool_cli`) exists so exports, configuration and exit codes can be exercised without a terminal.

## 2. Command surface

```text
cftool <module-scan> [options]        # one subcommand per registered module (naming rule below)
  cftool warp-scan [opts]
  cftool cdn-scan [opts]
cftool modules                        # list registered modules + version + description
cftool config init                    # write a commented cftool.toml template
cftool config path                    # print the resolved config file path
cftool ranges refresh                 # no-op: ranges are compiled in
cftool warp export                    # client config for one endpoint (warp spec §6)
cftool warp identity register         # declared by the module, rendered (warp spec §5)
  cftool warp identity import --file <FILE>  # WGCF-format profile import
  cftool warp identity save           # store an identity from its four keys
  cftool warp identity show           # existence check only (see §7)
```

Naming — the module id, the CLI name, and the config key are three different things, one rule each:

| Artifact | Rule | Example |
| --- | --- | --- |
| module id | `ModuleMeta.id`; also the config key and the group prefix | `warp` |
| CLI subcommand | `<id>-scan` by default; `ModuleMeta.cli_name: Option<&'static str>` overrides it when `Some` | `warp-scan` |
| subcommand group | `cftool <id> <group> <cmd>` — always the module id, never the CLI name | `cftool warp identity register` |
| config table | `[modules.<id>]` | `[modules.warp]` |

- The identifiers are independent: `cli_name` changes only the CLI subcommand — never the module id, config table, or group prefix. Both shipped modules leave `cli_name` at `None`.
- `--help` at top level lists module subcommands with their descriptions (from `ModuleMeta`) plus `config`, `ranges`, and module subcommand groups. Per-subcommand `--help` renders the module's `OptionsSpec` (arch §5) — one source of truth, no hand-maintained help duplication. The help text carries no non-affiliation or Terms-of-Service notice.
- Module-owned subcommand groups (like `warp identity`) come from the module's `ScannerModule::subcommands()` accessor (arch §5 — the trait method is the single source; there is no copy on `ModuleMeta`). Each `SubcommandSpec` declares the command's name, description and args (`subcommands()` returns `&[SubcommandSpec]` with `args: &'static [OptionSpec]`), so the CLI renders the group, each command's flags and each command's `--help` from that metadata: the concrete spellings in the surface block above (`register`, `--force`, `import --file`, `save`, `show`, `export`) are what warp's declaration renders to and belong to `02-warp-scan.md` §5 and §6, never to a fixed list in this document. `identity import` takes its profile as `--file <FILE>`, not a positional. Parsed values enter the module's option map by declared key, and dispatch is the trait's `run_command(id, args, cancel)` on the declared name alone. The CLI names no module command or arg in its own code, so a module's command surface can change with no CLI edit. Only warp declares a group; cdn declares none.
- `config init` / `config path` are core facilities, not module subcommands; `config path` prints the same path `--config` overrides (§5). `ranges refresh` prints `cftool uses the compiled Cloudflare snapshot; no refresh is needed.` and exits 0 — the ranges are compiled constants (arch §6).
- Global flags: `--config <PATH>` (override config file), `--json` (machine output), `--csv <PATH>` (write CSV; `-` = stdout), `--show-filtered` (include filtered findings in table/CSV, §3), `--quiet` (accepted, never read — §7), `--verbose` (Log events to stderr after the scan), `--timeout <SECONDS>`, `-h`/`--help`, `-V`/`--version`. None of them carries a help string of its own in the generated `--help`; only the module options do.
- `--mock <SCRIPT>` is a global flag, compiled only when the CLI crate's `mock` feature is enabled — that feature forwards `cftool-core`'s script loader and `cftool-warp`'s scripted identity (`01-architecture.md` §5.2), and a release build never carries flag or loader. `<SCRIPT>` is a JSON file path; the grammar is `01-architecture.md` §5.2 and `06-qa.md` §4 — `{ targets: [{ ip, port, verdict, rtt_ms }] }`, one entry per scripted target in probe order, where `verdict` is `alive` | `cookie` | `dead` and `rtt_ms` is required only for `alive` (a cookie reply has no timing, so it carries none). The scripted probe consumes wall-clock `rtt_ms` per target before returning its verdict, so a scripted scan can be made to outlast a ceiling on purpose. When supplied, the script REPLACES the plan's target set, after plan validation has run: the scan probes exactly its `targets`, so `totals.probed` equals the script's target count. Plan validation itself still runs over the plan's own target set before any probe. A script that cannot be read or parsed fails with exit 1 before any probe.
- `--timeout <SECONDS>` is a wall-clock ceiling for the whole scan (engine `total_budget`, arch §3). Resolution is exactly three steps, first match wins (`crates/cli/src/main.rs`):
  1. the `--timeout` flag, when given;
  2. the module's `scan-timeout` option, read from `ModuleOptions` after the command line was parsed — which is the static default unless `--scan-timeout` was given (`warp` 90, `cdn` 180; `02-warp-scan.md` §6, `03-cdn-scan.md` §5);
  3. a hardcoded per-module default: `warp` → 90, anything else → 180.

  `--timeout` therefore overrides `--scan-timeout` when both are given, and the config file's `[engine] scan-timeout` is **never read** (§5). Whatever the chain resolves, the frontend writes that ceiling into the module's `scan-timeout` option value inside `ModuleOptions` before calling `plan()` — it is the same number the engine enforces as `total_budget`. Every module declares `scan-timeout` in its `OptionsSpec`, statically defaulted so the key is always present in `ModuleOptions` (`01-architecture.md` §5 has no absent-key case for it), so the module's declared default is the chain's floor and no branch of the chain can fall through to a ceiling-less scan.
- The module's own feasibility floor is validated against that written value (`02-warp-scan.md` §6.1 for warp, `03-cdn-scan.md` §5 for cdn; the floor formula belongs to the module — this document states no generic one): if the resolved ceiling is below the floor, `plan()` returns `InvalidPlan` and the command exits 3 before any probe starts — never a silent clamp. Observed: `cftool warp-scan --scan-timeout 5` prints `error: invalid plan: warp plan needs at least 83s scan_timeout: ceil(112 addresses / 512) = 1 waves * 54 ports * 1525ms per probe; configured scan_timeout is 5s` and exits 3; `cftool cdn-scan --scan-timeout 0` names the 150 s floor, and the same command with `--speed` names 250 s and the remedy `--scan-timeout 250`.

## 3. Output

- **One writer, core-owned:** the CLI formats no CSV or JSON itself. `--csv` and `--json` both go through core's shared writer — `core::output::write_csv(columns: &[ColumnSpec], rows: &[FindingRow], out: &mut impl Write)` and `core::output::write_json(summary: &ScanSummary, out: &mut impl Write)` (arch §4.1) — reached through the `cftool_cli::export_csv` / `export_json` wrappers in `crates/cli/src/lib.rs`, which format nothing. The CLI picks the rows (the filtering rule below); every cell, header and separator comes from core. The rendering rules live in core: a `CellValue::Number` renders with at most 3 decimals and trailing zeros trimmed (`12`, `12.5`, `12.125`), text renders as-is, and the line terminator is `"\n"` on every platform — never CRLF. The CLI's export path is a function in `crates/cli`'s `[lib]` target (`01-architecture.md` §1); the writer checks live in `crates/gui`, which dev-depends on that library and calls the function, so the CLI's own manifest names no frontend dependency.
- **Nothing is printed until the scan ends.** The CLI subscribes to neither lane while the scan runs: the progress `watch` receiver is dropped at creation and the result lane is drained into a buffer only after `run` returns (`main.rs`). There is no status line and no interim list; stdout receives its first byte after the final table, CSV or JSON document is complete, so it stays pure for piping. Errors are printed as they happen (§6).
- **Default (table):** a Markdown-style table built with `tabled`'s `Style::markdown()`, using the module's declared `ColumnSpec` (arch §5) — it fixes order, headers, and which finding fields render; this document names no module columns. `cell_text` formats each cell: numbers at ≤ 3 decimals with trailing zeros trimmed, `Bool` as `true`/`false`, `Null` as empty. A missing cell renders empty. Rows are best-first in ascending `sort_rank`: `Some(rank)` rows rank ascending, `None` rows are unranked and listed after every ranked row, and no row is ever dropped from `findings` — filtered rows are hidden from table/CSV only by the `--show-filtered` rule below. There is no colour and no TTY detection.
- **Filtered findings:** the default table and CSV show every finding except the filtered ones; `--show-filtered` adds them; `--json` always includes them. "Filtered" is core's `ModuleFinding::is_filtered()` flag (arch §4) — the finding responded but the module's filter dropped it (over max-rtt, under min-rtt, over max-loss, colo mismatch) or it fell outside the retained top-N — so the frontend asks the finding for that flag and never parses the module's own `status` column, whose vocabulary stays the module's. Filtered findings stay in `findings` and so remain in JSON. An endpoint whose verdict is `Dead` is not a finding (including one cancelled after a successful try) and never appears as a row in any output — not the table, not the CSV, not the JSON `findings` list; it is visible only through the totals, where `probed` counts it and `alive` does not.
- **`--json`:** one JSON document on stdout: `{ module, started_at, wall_time, totals { probed, alive, filtered, cancelled }, findings: [...] }` — core's `ScanSummary` serde form (arch §4): the serialized summary key is `module` (Rust field `module_id`, renamed in the hand-written `Serialize` impl), `started_at` is RFC 3339, `wall_time` is an integer number of MILLISECONDS (the impl converts the `Duration`, so serde's `{secs, nanos}` default never reaches the document), and `totals` is exactly `{probed, alive, filtered, cancelled}` — `probed` counts ENDPOINTS attempted, `alive` is the number of findings — endpoints whose verdict is `Alive` — and `dead` (`probed − alive`) is a core-internal counter that is not serialized. An endpoint is `(address, port)`: for cdn an address and an endpoint coincide, while for warp in `standard` mode one address yields up to four endpoints. `filtered ⊆ alive`, counting findings whose `is_filtered()` is true. Finding fields are the module's (02 §7, 03 §6), each finding an object keyed by its column keys, followed by one newline.
- **`--csv <PATH>`:** the module's `ColumnSpec` headers plus each finding's `to_row()` cells (arch §4), one row per finding, same filtered-finding rule as the table. `--csv -` writes stdout. It is not mutually exclusive with `--json`: when both are given, JSON is written and CSV is ignored — not an error.

## 4. Progress & cancellation

- Nothing is printed during the scan (§3); the table, CSV or JSON appears only when the scan ends, whether it completed, was cancelled, or hit its budget.
- Ctrl-C, first press: cancel gracefully (`CancellationToken`) — the engine stops starting probes, in-flight probes are aborted at their next await (not drained to completion), and the partial `ScanSummary` is emitted and rendered per §3 with `totals.cancelled: true`; then exit 5. "Aborted at the next await" is the engine's committed semantics: the token is observed at every await, so the scan stops within 500 ms of the token firing (`01-architecture.md` §3.1, `06-qa.md` §2) even when a probe's per-attempt timeout is 1 s.
- Ctrl-C, second press: hard exit — no summary, no partial output; exit 130. There is no `windows`-crate console handler: a second `tokio::signal::ctrl_c().await` resolving in the same spawned task calls `std::process::exit(130)` (`main.rs`). The first press still exits 5 with the partial summary.
- **Budget exhaustion:** reaching the resolved wall-clock ceiling mid-scan stops the scan the same way — the runner cancels the token when the deadline passes, in-flight probes are aborted at their next await, the partial `ScanSummary` is emitted and rendered per §3 with `totals.cancelled: true`, a `Log` line names the reason (`scan budget ceiling <duration> exhausted; finalizing partial results`), and the command exits 5. That is the same code as a user cancel; the two are distinguished by the `Log` reason, not the exit code. The plan-time floor (§2) normally makes this rare.
- Both lanes exist but are consumed only after the run: the progress `watch` receiver is dropped immediately (`let (_progress_tx, _progress_rx) = watch::channel(..)`), and the ordered `mpsc` result lane is drained with `try_recv` into a local buffer once `run` returns (arch §3.1). Core still publishes a progress snapshot at most every 50 ms; the CLI simply never reads it. The result lane must still be drained — but only after the run: its capacity is 65,536 events against a plan cap of 64,512 endpoints, so a plan that fits cannot overflow it mid-run.

## 5. Config file

- `cftool.toml` in the platform config dir — `dirs::config_dir()` joined with `cftool` (arch §7). `--config <PATH>` overrides the location; `cftool config path` prints the resolved path. The file is never auto-generated: `cftool config init` writes a commented template and prints `wrote <path>`. (Explicit > magic.)
- A missing file is not an error; defaults apply. An unreadable or malformed file fails with one `error:` line naming the path and the fix, exit 1. Only TOML validity is checked.
- The file is parsed into `CftoolConfig` — three `BTreeMap<String, serde_json::Value>` tables holding raw JSON values (`crates/cli/src/lib.rs`) — and only one of them is read:
  - `[modules.<id>]` — per-module option values, keyed by option key. While preparing a scan, the CLI copies a value into the scan's options **only when the option is currently unset** in `ModuleOptions` and the value parses against the option's `OptionKind` (`parse_option`). A CLI flag therefore always wins. Because every `Static` default is seeded into `ModuleOptions` before this step, a statically-defaulted option (`concurrency`, `scan-timeout`, `results`, `max-rtt`, …) can **never** be set from the file — only `ModuleResolved` keys can (warp's `pool`, `cidr`, `port-mode`, `port`, `sweep-ports`, `noise`, `node`, `country`, …; cdn's `mode`, `cfcolo`, `speed-url`). A value must be a TOML string: the copy step reads `value.as_str()`, so a bare number or boolean in the file is skipped.
  - `[engine]` and `[gui]` — parsed and **never read**. `[engine] scan-timeout` / `concurrency` take no part in §2's timeout or concurrency resolution (both fall back to hardcoded defaults), and the GUI declares no config command and writes no file.
- Unknown keys are **not** errors. A key that is not an option, a value that fails to parse, a `[modules.<id>]` table for a module id the build does not register, and anything under `[engine]` or `[gui]` all load without complaint — there is no warning and no stale-module notice.
- **Known defect:** the intended validation layer is not wired. `core::config::validate_config` (`crates/core/src/config.rs`) — unknown key in `[engine]`, `[gui]` or a registered module → `ConfigError::UnknownKey`; a `[modules.<id>]` table for an unregistered id → a warning string — exists and is unit-tested (`06-qa.md` §2), but **no frontend calls it**. The intended layering (compiled defaults → config file → frontend overrides, with `[engine]` as the fallback) is likewise not wired.
- **Known defect:** `config init`'s template names keys that are mostly not options. `config_template()` writes `[engine] scan-timeout = 30` / `concurrency = 4`, `[modules.warp] enabled` / `threads`, `[modules.cdn] enabled` / `provider`, and `[gui] theme` / `window` / `last_module`. Only the `[engine]` keys name real concepts (and are not read); `enabled`, `threads` and `provider` are not option keys of any module, so a user who follows the template changes nothing.

## 6. Exit codes

| Code | Meaning |
| --- | --- |
| 0 | success |
| 1 | invalid options or config |
| 2 | usage / argument-parse error (clap's own default) |
| 3 | plan or validation error (allowlist violation, invariant breach) |
| 4 | network or runtime error (no route, DNS failure, registration failure) |
| 5 | scan cancelled by the user, or the wall-clock budget exhausted (partial results still emitted) |
| 6 | internal error |
| 130 | hard exit (second Ctrl-C) |

- `ScanError` mapping (arch §8): `OptionsInvalid { .. }` → 1; `InvalidPlan` / `AllowlistViolation` / `IdentityMissing` → 3; `Network` / `Busy` / `RegistrationRejected { status, api_version }` → 4; `Cancelled` / `BudgetExhausted` → 5; `ResultLaneOverflow` / `Internal` → 6 (`cftool_cli::exit_code`, `crates/cli/src/lib.rs`).
- **Module ceiling vs core's backstop:** a value above the module's own declared ceiling is `OptionsInvalid` from `plan()`'s option-validation step — the first of `01-architecture.md` §3's four checks — so it exits 1: `cftool cdn-scan --concurrency 9999` prints ``error: invalid option `concurrency`: 9999 is outside 1..=512`` and exits 1 (the value never reaches core). Core's 4,096 backstop returns `InvalidPlan` → exit 3, and is exercised only by a test constructing the runner directly (`01-architecture.md` §5, `06-qa.md` §2) — no CLI invocation through a correctly declared module can reach it.
- **Exit 5: the summary flag first, the error as fallback:** a graceful stop produces a summary with `totals.cancelled = true` — a user cancel and a budget exhaustion both end with `Ok(ScanSummary { totals.cancelled: true, .. })` — and the CLI derives exit 5 from that flag (`if summary.totals.cancelled { 5 } else { 0 }`). Only when no summary could be produced at all does the `ScanError` decide the code: the result-lane receiver was dropped before `Done` could be enqueued (`Err(Cancelled)`), or the budget was zero (`Err(BudgetExhausted)`) — the CLI maps those two to exit 5 as the no-summary fallback. So the variant mapping above is a fallback, never the graceful stop's code path. `Failed` is emitted only for a hard failure with no usable summary (`01-architecture.md` §3.1).
- Budget exhaustion (§4) exits with the same code as `Cancelled` (5) and the same derivation, with partial results; the `Log` line naming the resolved ceiling — visible with `--verbose` — is what distinguishes it from a user cancel, never the exit code. A resolved ceiling below the plan's floor exits 3 instead (plan error, §2).
- A failure writing an output file (`--csv` to an unwritable path) is a runtime error, not a `ScanError`: exit 4, printed as `error: could not write <path> - <cause>`. A failure writing the JSON document or a stdout CSV is the same code with `error: could not write output - <cause>`. `config init` failing to write its template is exit 4 with `error: could not write <path>: <cause>`.
- 2 is clap's own parse/usage exit; the CLI does not remap it. An unrecognized subcommand (`error: unrecognized subcommand 'bogus'`), an unknown flag, bare `cftool`, and bare `cftool config` all exit 2 — the last is the CLI's own `_ => 2` arm, not clap. An enum value clap can reject (`warp export --format nope`) is also exit 2; a value only the module can judge (`--endpoint nope`, or a missing `--endpoint`) is exit 1. 0 means the command completed — findings may be empty.
- 130 only on the second Ctrl-C (§4); the first press is always 5.
- **Error output:** every failure is one line on stderr, `error: <thiserror Display>` — there is no separate hint line, no stack trace and no error-chain printing. `--verbose` does not change that: it replays the scan's buffered `Log` events to stderr as `[<Level>] <message>`, **after** the scan ends. A failed config load is the one exception in shape only: its message names the path and the fix on the same line.

## 7. UX details

- Registration (`warp identity register`) is non-interactive and prints nothing on success — no progress, no path. A refused registration prints the `RegistrationRejected` line, which carries the HTTP status and API version; the per-status cause text (`registration_hint`) is a library function that no frontend prints. `identity import` and `identity save` likewise print nothing on success.
- `identity show` prints nothing: it loads the stored identity and exits 0 when one exists, 3 (`IdentityMissing`) when none. **Known defect:** it is an existence check only — it does not display the identity, masked or otherwise, and no CLI path does.
- `warp export` prints the rendered client config to stdout, or writes it to `--out <FILE>`; the text contains the private key, by design.
- **Known defect:** `--quiet` is accepted on every command and never read — no code path consults the flag, and there is no progress output to suppress (§3).
- Windows console: no UTF-8 output or virtual-terminal setup exists — no `#[cfg(windows)]` code in the CLI, and no workspace crate depends on the `windows` crate (arch §10). Output is plain UTF-8 text with no colour or escape sequences, so there is nothing to degrade.
- `cftool modules` prints one tab-separated line per module: id, version, description.

## 8. Testing

The tests that exist are in `crates/cli/tests/cli_t.rs` — nine tests, none of which needs a network:

| Test | What it pins |
| --- | --- |
| `number_flag_reaches_the_module` | `--concurrency 64` on `warp-scan` and `--port 8443` on `cdn-scan` arrive as `OptionValue::Number`. |
| `bool_flag_reaches_the_module` | `cdn-scan --v6` arrives as `OptionValue::Bool(true)`. |
| `enum_and_list_flags_reach_the_module` | `--port-mode standard` arrives as `Text`; a comma-separated `--cidr` arrives as a `List`. |
| `unset_options_fall_back_to_static_defaults` | `concurrency` is seeded with its static default; a `ModuleResolved` key (`cidr`) stays unset. |
| `static_defaults_are_overridden` | `--concurrency 64` replaces the default, and an untouched option (`results`) keeps the default read from its declaration. |
| `invalid_enum_is_rejected_by_clap` | an unrecognized subcommand (`warp-snon`) fails with clap's own `unrecognized subcommand` error. |
| `ops_subcommand_args_reach_the_module` | `warp identity import --file a.conf` reaches the module as the `file` option. |
| `binary_carries_ops_args_to_the_module` | runs the real binary: `identity import --file does-not-exist.conf` makes the module fail reading the path (`identity file unreadable` on stderr), not the CLI's own `needs a file path`, and never a panic. It asserts on stderr text, not the exit code. |
| `binary_accepts_numeric_flags` | runs the real binary: `cdn-scan --concurrency 9999` exits 1, names the option and the range, and does not panic. |

The `parse` helper drives `build_cli` + `options_from_matches` in-process; two tests spawn `CARGO_BIN_EXE_cftool`. The first seven exercise parsing only — no plan is built, no network is touched. There is **no CLI test** for Ctrl-C, the config file, timeout resolution, output rendering (table/CSV/JSON), `--mock`, `identity show`, or exit codes 3–6; those behaviours were observed only by the manual runs recorded in `docs/qa/acceptance-v1.md` (`06-qa.md` §5). The graceful-cancel half of Ctrl-C is core's test (`c4_cancel_stops_within_500ms`, `06-qa.md` §2). How the gates run is `06-qa.md`'s subject.
