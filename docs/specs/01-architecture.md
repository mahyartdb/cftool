# cftool — Architecture Spec

- Status: Shipped (0.1.0-beta.3)
- Date: 2026-12-05
- Depends on: `00-vision.md`

## 1. Workspace layout

```
cloudflare-tool/
├── Cargo.toml                  # workspace manifest, shared deps, release profile
├── crates/
│   ├── core/                   # cftool-core: engine + shared types (no UI, no module logic)
│   ├── modules/
│   │   ├── warp/               # cftool-warp: WARP endpoint scanner module
│   │   └── cdn/                # cftool-cdn: CDN edge scanner module
│   ├── cli/                    # cftool: CLI frontend — [[bin]] and [lib] targets
│   └── gui/                    # cftool-gui: Tauri 2 frontend
│       └── ui/                 # Svelte 5 + shadcn-svelte web UI, embedded by Tauri
└── docs/
    ├── *.md                    # user guides (the published documentation)
    ├── specs/                  # this spec set
    ├── research/               # tool-landscape research notes
    ├── qa/                     # acceptance records
    └── site/                   # the static site that publishes the guides
```

Dependency rule (hard): `core` depends on nothing workspace-internal. A module depends only on `core`. Frontends depend on `core` + the modules they ship; `cftool-gui` additionally dev-depends on the `cftool` lib for the export-parity test only (below). Modules never depend on each other or on frontends. Violations fail review.

**`crates/cli` ships two targets.** The package is `cftool`: `[[bin]] name = "cftool"` (`src/main.rs` — argument parsing, registration and exit codes) plus `[lib] name = "cftool_cli"` (`src/lib.rs` — the frontend's export and config path, so an export can be called from a test). The lib exports `build_cli`, `options_from_matches`, `parse_option`, `export_csv`, `export_json`, `config_path`, `load_config`, `config_template` and `exit_code`; `export_csv` / `export_json` are thin wrappers over `core::output::write_csv` / `write_json` and format nothing themselves. `crates/gui` (package `cftool-gui`) declares `cftool = { workspace = true }` in `[dev-dependencies]`, and its export-parity tests (§11) call the CLI lib's `cftool_cli::export_*`. The GUI has no CSV/JSON export of findings today, so that test pins the writer's contract from the GUI crate rather than comparing two formatters. That dev-dependency is the workspace's one frontend→frontend edge: test-only, absent from both release builds, and it carries no UI code, no module logic and no second formatter.

## 2. The three layers

| Layer | Owns | Never contains |
| --- | --- | --- |
| core | probe runner, target planning, event stream, result model, range sources, config, output sinks | any scanner-specific knowledge, any UI types |
| module | target selection, probe judging, module options, module metadata | the probe loop and its in-flight endpoint slots, UI code, output formatting |
| frontend | CLI parsing, GUI views, module registration, table rendering and output file handling | probe algorithms |

## 3. Scan execution model

A scan is a pipeline of three phases, all owned by core: Plan → Run → Finalize.

**Scan start surface.** The frontend owns the start sequence and it is the only way a scan begins: (1) it builds `ModuleOptions` from the module's `OptionsSpec` (CLI flags + config file, or the GUI form) and writes the resolved wall-clock ceiling into the module's `scan-timeout` option; (2) it calls the module's `plan(opts)` and receives a validated `TargetPlan`; (3) it creates the `CancellationToken`, constructs the `ProbeRunner` with the resolved `ProbeRunnerConfig` (`concurrency`, `total_budget`), the scan's `ModuleOptions` and an `Arc<dyn ScannerModule>`, and calls `run(plan, source, events, cancel)` (Runner surface) — awaiting it, or spawning it and holding the task as the `ScanHandle` — handing it the scan's `ProbeSource` (§5.2) and the `EventSink`'s two event lanes; (4) the runner emits `Started { plan_endpoints, concurrency }` and then the progress and result events. The frontend never acquires the scan permit: `ProbeRunner::run` acquires the one process-wide permit itself (§3.3) and returns `Err(ScanError::Busy)` when the slot is held — a second start while the first run is alive — so the frontend only starts the run and surfaces the `Busy` error (CLI: exit 4, §8; GUI: an inline error). The endpoint total in `Started` is the progress denominator both frontends receive (the GUI's progress bar; the CLI drains the lane unrendered) and it counts ENDPOINTS — addresses × their port lists — never addresses. Every shipped plan is resolved (`recipe: GenerationRecipe::default()`), so `plan_endpoints` equals the length of the expanded `targets` (§9).

**Units.** An **address** is a network address the module wants to test (the plan's unit). An **endpoint** is `(address, port)` — the probe unit. A **probe** is one endpoint's measurement: 1..=4 **attempts** (measurement tries of that endpoint), recorded per try in the outcome's `AttemptRecord` (§3.2). Failure handling is module policy (cdn: 4 attempts in tcp mode and 1 in http mode, each failed attempt = loss; warp: one attempt). A **finding** is one alive endpoint.

1. **Plan** — the module builds a `TargetPlan` (§5) from its options: the resolved address list with one port list per address, the exact `charged_packet_count` (§5), and a per-probe timeout. The frontend has already written the resolved wall-clock ceiling into the module's `scan-timeout` option (§5), so the feasibility floor is checked against the value the engine will enforce. `plan()` validates the plan before any socket opens, in this order — (1) option validation → `OptionsInvalid`; (2) RANGE-policy validation → `AllowlistViolation`; (3) plan shape — including the 64,512-endpoint result-lane bound (`MAX_PLAN_ENDPOINTS`, checked in core's `validate_plan`), a core-level plan check every module must apply — and `charged_packet_count` budget → `InvalidPlan`; (4) module preconditions such as a registered identity → `IdentityMissing`. The first failure wins, and the order is contract: the packet count must never be computed over addresses that failed the range check, so a too-wide CIDR is rejected as an allowlist violation rather than a budget error, and an allowlist rejection never depends on the identity being present. Warm-up packets and noise datagrams are charged inside `charged_packet_count`, so the 250,000-packet ceiling (§9) bounds everything the scan emits, not only measurements. Nothing is probed unless all four checks pass.
2. **Run** — core's `ProbeRunner` expands each address × its port list into endpoints and executes the module's probe function against every endpoint with bounded in-flight endpoint slots (`ProbeRunnerConfig { concurrency, total_budget }`, resolved per §5), building each probe's `ProbeBudget` from the plan's timing fields (§5) so the frontend never needs module-specific timings, and emitting `ScanEvent`s on the two lanes in §3.1 as results arrive. When the plan sets `stop_on_first_answer`, the runner skips an address's remaining ports once one endpoint answered. Cancellation via `tokio_util::sync::CancellationToken`; every await in the runner and probe path is cancellation-aware, and a probe cancelled mid-flight yields `Dead { reason: DeadReason::Cancelled }` for that endpoint — counted dead, never a finding. On cancel or budget exhaustion the runner stops dispatching, then **drains in-flight probes for up to 500 ms** before calling `tasks.abort_all()`: a probe that completes inside that window is still admitted; an aborted probe's outcome is discarded, so it enters none of the totals (`probed` counts admitted outcomes only).
3. **Finalize** — core awaits the module's async `finalize` (§5), the single outcomes → findings step: cdn's filter + download and warp's tier-2 validation (when enabled) run inside it. `finalize` returns the module's findings, one per alive endpoint, each with its module-set `sort_rank`; core orders them by rank (`Some` ascending, then `None`, stable — §4) and wraps the result in a `ScanSummary` with wall time, counts, and the module id. `finalize` receives every outcome, the scan's `ModuleOptions` and the `CancellationToken`; §9 gives the buffer bound. The token is observed at every await inside `finalize`, and a token fire does NOT truncate its result to a prefix: `finalize` returns ONE FINDING PER `Alive` OUTCOME it was given, with the post-phase columns the cancelled phase would have computed left `CellValue::Null` (cdn's speed; any colo or status a module only learns in `finalize`) — so a cancel during cdn's download keeps every row the progress lane already counted, and answered endpoints are never turned into `dead`. A `Dead` outcome still produces no finding, so `alive` = findings = the count of `Alive` verdicts on every path, cancel included, and `probed = alive + dead` holds throughout (§4). A `finalize` that returns `Err` fails the scan: `Failed(err)` goes on the lane and the future returns `Err(err)`.

### Runner surface

The runner is `ProbeRunner`, constructed per start with the resolved `ProbeRunnerConfig`, the scan's `ModuleOptions` and the module. The module is injected through the constructor, not passed to `run`, because `run` must call the module's async `finalize` after probing:

```rust
impl ProbeRunner {
    pub fn new(
        config: ProbeRunnerConfig,
        opts: ModuleOptions,
        module: Arc<dyn ScannerModule>,
    ) -> Result<Self, ScanError>;    // Err(InvalidPlan) when concurrency is 0 or above HARD_CONCURRENCY_CEILING

    pub async fn run(
        &self,
        plan: TargetPlan,
        source: Arc<dyn ProbeSource>,                // §5.2: the module path, or ScriptedProbeSource
        events: EventSink,
        cancel: CancellationToken,
    ) -> Result<ScanSummary, ScanError>;             // acquires the scan permit; Err(Busy) when held
}

pub struct EventSink {
    pub progress: tokio::sync::watch::Sender<ProgressSnapshot>, // lane 1 (§3.1): latest ProgressSnapshot counters
    pub results: tokio::sync::mpsc::Sender<ScanEvent>,          // lane 2 (§3.1): ordered, capacity 65,536
}

pub struct ProgressSnapshot { pub completed: usize, pub alive: usize }
```

`EventSink` is the pair of lanes §3.1 defines — the progress `watch` (the latest `ProgressSnapshot` values) and the ordered result `mpsc` — so the runner is handed the two lanes, never an undefined event parameter. `run` resolves the probe through `source.probe(opts)` (§5.2), so the module path and the scripted path are one engine path. The frontend either awaits the returned future directly or spawns it and holds the task as the `ScanHandle` — the `JoinHandle<Result<ScanSummary, ScanError>>` a frontend keeps — and the summary or error is received there while the events arrive on the two lanes meanwhile (§3.1).

**Failure containment.** A panic inside a probe is contained: each probe future is polled through a hand-rolled `CatchUnwind` wrapper (`std::panic::catch_unwind` around each `poll`, with `AssertUnwindSafe`; core depends on no `futures` crate), and a panic becomes `Dead { reason: DeadReason::Internal }` for that endpoint, counted dead, while the scan continues (§8). A `JoinError` — a probe task failing *outside* the probe future — is not a containment case: the runner emits one `Log { level: Warn, message: "probe task failed outside the probe future" }` and the scan continues, without admitting any outcome for that endpoint.

### 3.1 Event stream

One `ScanEvent` type, two lanes:

```rust
pub enum ScanEvent {
    Started { plan_endpoints: usize, concurrency: usize }, // endpoints the plan will probe (the progress denominator)
    Result(ProbeOutcome),                           // result lane, one per finished probe
    Phase(ScanPhase),                               // Plan -> Run -> Finalize transitions
    Log { level: LogLevel, message: String },       // module/engine diagnostics
    Done(ScanSummary),
    Failed(ScanError),
}
```

Progress is NOT an event: the progress lane carries `ProgressSnapshot` values only, and the six variants above are the whole of `ScanEvent`, all on the result lane.

| Lane | Events | Transport | Guarantee |
| --- | --- | --- | --- |
| Progress | `ProgressSnapshot` (not a `ScanEvent`) | `tokio::sync::watch` latest value; republished only when a result is admitted and ≥ 50 ms (`PROGRESS_COALESCE`) have passed since the last publish | never blocks the runner; latest snapshot wins; intermediate values dropped by design |
| Result | `Started`, `Result`, `Phase`, `Log`, `Done`, `Failed` | `tokio::sync::mpsc`, capacity 65,536 (`RESULT_LANE_CAPACITY`) | ordered, never dropped |

- **Progress lane:** core keeps running completed/alive counters and publishes a snapshot when a result is admitted, but only if at least `PROGRESS_COALESCE` (50 ms) has elapsed since the previous publish — there is no ticker, so a quiet scan publishes nothing until its final snapshot, which is pushed unconditionally before `Phase(Finalize)`. A slow consumer costs the runner nothing; it reads the latest value.
- **Result lane:** every result-lane send is `try_send`. A full lane (65,536 pending events) means the consumer cannot keep up: the runner cancels the scan token, attempts to place `Failed(ScanError::ResultLaneOverflow { capacity: 65_536 })` on the lane, and returns that typed error — it never blocks forever and never drops a result. If that final send also fails, the typed error is still the scan future's return value.
- `Done` is enqueued only after every `Result` has been enqueued; the single result-lane order means a consumer sees all results before `Done`.
- A send error because the receiver was dropped is cancellation: the runner stops and returns `Cancelled`, emitting nothing further.

**Terminal contract.** For a scan whose lanes are alive, `Done` and `Failed` are mutually exclusive: exactly one of them is the last event, and it decides the scan future's value.
- Completion: `Done(ScanSummary)` with `totals.cancelled = false`; the scan future returns `Ok(summary)`.
- User cancel or budget exhaustion: the order is (results on the result lane) → `Done(ScanSummary)` with `totals.cancelled = true`, carrying the PARTIAL findings → the future returns `Ok(summary)`. It does NOT emit `Failed`.
- `Failed(ScanError)` is emitted only for a hard failure with no usable summary; then the future returns `Err(error)`. Those failures are a zero `total_budget` (`Failed(BudgetExhausted)`), a full result lane, and a `finalize` that returns an error.
- The CLI derives exit 5 from `totals.cancelled == true` when a summary exists; `Err(Cancelled)` / `Err(BudgetExhausted)` are only the no-summary fallback (§8). The GUI reports a cancelled scan with `cancelled: true` in its `scan-done` payload, so a user cancel and a budget exhaustion share one terminal state.

**Rendering — what the frontends do with the lanes.** The CLI binds the progress receiver as `_progress_rx` and never polls it; it drains the result lane after the run and prints `Log` events only under `--verbose`. Nothing is printed between start and the final table. The GUI forwards each progress snapshot as a `scan-progress` Tauri event and drains the result lane in a spawned task that discards every event (the lane must be drained or the runner aborts with an overflow); rows are emitted once, in a single `scan-rows` event after the run, from the finalized findings. **Known defect:** neither frontend projects `Result` events into provisional live rows during a scan, and the CLI has no progress display of any kind.

### 3.2 Probe abstraction

A module does not implement the loop; it implements a probe step. The trait is object-safe so `Arc<dyn Probe>` can be shared across tasks:

```rust
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub trait Probe: Send + Sync + 'static {
    fn probe<'a>(&'a self, target: ProbeTarget, budget: ProbeBudget) -> BoxFuture<'a, ProbeOutcome>;
}
```

The boxed future is `Send`; that is the bound that lets the runner `tokio::spawn` probe tasks and hold `Arc<dyn Probe>` across them. An `async fn` in the trait would not be dyn-compatible and could not back `Arc<dyn Probe>`. `ProbeBudget.per_attempt_timeout` applies to each attempt and the whole probe is capped by the single formula in §5's probe time model (`overhead + max_attempts × per_attempt_timeout`); a module's warm-up work happens inside that same probe budget. `ProbeBudget.cancel` carries the scan's token, so the probe observes cancellation at every await: a probe stopped by the token reports `Dead { reason: DeadReason::Cancelled }` — even when an earlier try succeeded, cancellation overrides it; counted dead, never a finding — and `tries_succeeded` still reports the tries that completed before it fired.

`ProbeOutcome` is the shared honest-numbers record, and it carries its per-attempt results:

```rust
pub struct ProbeOutcome {
    pub target: ProbeTarget,         // the endpoint this probe measured
    pub verdict: ProbeVerdict,       // Alive { rtt, detail } | Dead { reason }
    pub attempts: AttemptRecord,     // the per-attempt record, see below
    pub started_at: OffsetDateTime,  // for reproducible dumps
}

pub struct AttemptRecord {
    pub tries_made: u8,        // 1..=4
    pub tries_succeeded: u8,   // 0..=tries_made
    pub try_rtts_us: Vec<u32>, // the RTT of each successful try (≤ tries_succeeded entries)
}

pub enum ProbeVerdict {
    Alive { rtt: Option<Duration>, detail: AliveDetail },
    Dead { reason: DeadReason },     // no finding: never answered, or cancelled mid-flight (§4)
}

pub enum DeadReason { Timeout, Unreachable, ParseFailure, Cancelled, Internal }
```

Every derived figure is read from the record, and liveness is read from the verdict alone. Loss = (`tries_made` − `tries_succeeded`) / `tries_made` (`ProbeOutcome::loss`); the reported mean RTT is the mean of `try_rtts_us` when the list is non-empty, else `None` (`ProbeOutcome::mean_rtt_us`). `tries_made`, `tries_succeeded` and `try_rtts_us` exist for LOSS and mean RTT, not for liveness — an endpoint is alive iff its verdict is `Alive` (`ProbeOutcome::is_alive`). `ProbeVerdict::Alive { rtt }` carries that mean when it exists; `rtt` is `None` when the endpoint gave no timing (a cookie reply), and a timing is never fabricated. A probe cancelled mid-flight is `Dead { reason: DeadReason::Cancelled }` even when an earlier try had succeeded: cancellation overrides earlier successes, and the endpoint is counted dead and never produces a finding. warp makes one try per probe (`tries_succeeded` is 0 or 1); cdn makes four in tcp mode and one in http mode (`03-cdn-scan.md` §5), and its `loss_pct` column is read from this record — so `finalize` computes loss without guessing.

`AliveDetail` is core's probe-level record — what the probe itself observed — and `AliveKind` is its closed kind. `facts` is how a module carries facts observed DURING the probe into `finalize`: cdn observes the HTTP status and the `cf-ray` colo there, and `finalize` may read them. Module post-phase results (tier-2 validation, download speed) are finding columns (§4), never `AliveDetail` values. `AliveKind::Cookie` is how a cookie reply is represented: alive, with `rtt: None`.

```rust
pub struct AliveDetail {
    pub kind: AliveKind,                      // Type2Response | Cookie | Connected
    pub facts: BTreeMap<String, CellValue>,   // module-observed facts (cdn: status, colo); CellValue is §4's cell type
}

pub enum AliveKind {
    Type2Response,   // full handshake response (warp)
    Cookie,          // cookie reply: endpoint up, rate-limiting, no RTT (warp)
    Connected,       // transport-level success with no protocol-specific fact (cdn)
}
```

Attempts and retries live *inside* a module's probe step — it knows what a transient failure looks like and how many tries its failure handling requires (cdn: 4 in tcp mode and 1 in http mode, `03-cdn-scan.md` §5, each failed try = loss; warp: one try), but the `AttemptRecord` is always reported so latency and loss can't be silently flattered. Core itself never retries. Filtering is not a probe verdict: a probe reports only what it observed, and each module applies its filter to findings in `finalize` (§4).

### 3.3 Async & state ownership

- **Runtime:** the CLI uses `#[tokio::main]` (a multi-thread runtime) and awaits the scan future; core never creates a runtime. The GUI runs every command on Tauri's async runtime — there is no GUI-owned dedicated tokio runtime and no UI-context executor to bridge onto. The Rust side owns the registry, the scan runner and the identity store; the web UI drives it through a handful of `#[tauri::command]`s and listens for events.
- **One scan at a time:** a single process-wide scan permit (one slot — Vision §3.1's scans-per-process limit), acquired inside `ProbeRunner::run` and released when the run ends (§3, start surface); no frontend acquires it. The admitted scan carries the Vision §3.1 budget: ≤ 512 in-flight endpoint slots by module default (hard engine ceiling 4,096, §9) and ≤ 250,000 charged packets per scan. A second `run` while the slot is held returns `ScanError::Busy`, never queued or interleaved. The GUI additionally refuses a second `start_scan` before any socket opens, while the first scan's token is un-cancelled.
- **Cancellation ownership:** the frontend creates the per-scan `CancellationToken` and passes it to the engine; the engine observes it and never creates a token of its own — but the runner *does* fire the scan token when the budget expires or the result lane overflows, so in-flight probes stop at their next await. Ctrl-C (CLI) and Cancel (GUI) trip the frontend-owned token. The token reaches the module seam through `ProbeBudget.cancel` for probes and as the `finalize` argument, so every await in the probe path and in `finalize` observes it. A cancel during `finalize` returns one finding per `Alive` outcome it was given, with the post-phase columns null — never a prefix, never a discard — so partial results survive even while cdn's download (up to 10 × 10 s) or warp's tier-2 pass is running. The runner's own stop is bounded by the 500 ms drain in §3.
- **UI state:** the GUI's state is one `SubscriptionRef<AppState>` in `crates/gui/ui/src/lib/bridge.ts` — the single place that talks to Rust — holding the module declarations, the selected module, the user's per-module option edits, a `phase` (`Idle` | `Running` | `Done` | `Failed`), the finalized `rows`, the show-filtered flag and the identity flag. Components read `state` and call the actions `bridge.ts` exports; nothing else imports `@tauri-apps/api`. Rust emits `scan-progress`, `scan-rows` and `scan-done`; `bridge.ts` subscribes once at init and folds each payload into the state, updating `phase` only while it is `Running`. **Known gap:** there is no window-close handler — closing the window ends the process with the scan task still alive, so a running scan is neither cancelled nor awaited on close.
- **Shutdown:** dropping the frontend's runtime aborts engine tasks and releases the scan slot on task drop.

## 4. Result model

One `ScanSummary` shape for every module (Vision G6 in `00-vision.md`):

```rust
pub struct ScanSummary {
    pub module_id: ModuleId,                // serialized as "module"
    pub started_at: OffsetDateTime,         // time crate; serialized RFC 3339 in JSON
    pub wall_time: Duration,
    pub totals: ScanTotals,                 // serialized: probed, alive, filtered, cancelled
    pub findings: Vec<Box<dyn ModuleFinding>>,
}

pub struct FindingRow {
    pub columns: Vec<(String, CellValue)>,
}

pub enum CellValue { Text(String), Number(f64), Bool(bool), Null }

pub trait ModuleFinding: Send {           // one finding = one alive endpoint; one row in any output format
    fn sort_rank(&self) -> Option<u64>;   // module-defined "best first"; None = unranked, last
    fn to_row(&self) -> FindingRow;       // concrete, serde-able row
    fn is_filtered(&self) -> bool;        // responded, but the module's filter or top-N dropped it
}

pub struct ColumnSpec { pub key: &'static str, pub header: &'static str }
```

- `ModuleFinding` is object-safe and carries no serde bound; `Send` is required because findings travel in `ScanSummary` across the event lane.
- The runner does not pass the module's findings through untouched: it wraps each in an internal `RowFinding { rank, row, filtered }` and sorts by the key `(rank.is_none(), rank.unwrap_or(0))` — a stable `sort_by_key`, so `Some` ranks sort ascending, `None` ranks sort last, and equal keys keep `finalize`'s returned order. The summary carries the wrapped rows, never the module's own finding type.
- `sort_rank` — `Some(rank)` is a ranked finding: ascending, lower is better, module-defined; `None` is unranked: listed after every ranked finding and never excluded from output. The module sets each finding's rank in `finalize`; core sorts after it, so ordering is stable. Frontend display filters (e.g. `--show-filtered`, `04-cli.md` §3) are a separate, explicit opt-out and do not change the model.
- `is_filtered` — trait default `false`. A finding returns `true` when its endpoint responded but the module's filter dropped it (over max-rtt, under min-rtt, over max-loss, colo mismatch) or when it fell outside the module's retained top-N. It is the only shared "filtered" notion: core counts those findings into `totals.filtered` and never interprets a module's `status` strings.
- `ScanSummary` implements `Serialize` by projecting each finding through `to_row()` into `FindingRow` (a hand-written impl, not derive); `FindingRow` and `CellValue` implement serde, with `FindingRow` serialized as a JSON object keyed by column key. No trait object is serialized directly, and no serde-generic trait bound is needed. The same hand-written impl emits the summary's own top-level keys (`module`, `started_at`, `wall_time`, `totals`, `findings`) and its `totals` field set.

**Live results.** Findings exist only after `finalize`. The result lane carries a `Result` event per finished probe during the run and the progress lane carries running `completed`/`alive` counters, but no frontend projects those events into provisional rows: the CLI prints nothing until the scan ends, and the GUI shows its progress bar and an empty table until `scan-rows` arrives (§3.1). **Known defect:** a user sees no endpoint until the whole scan has finished.

`totals` follows one counter partition:

| Field | Meaning | Serialized |
| --- | --- | --- |
| `probed` | endpoints admitted by the runner (an outcome was counted) | yes |
| `alive` | endpoints whose verdict is `Alive` (= the number of findings) | yes |
| `dead` | endpoints whose verdict is `Dead` — never answered, or cancelled mid-flight; core-internal counter, `probed − alive`, never serialized and never a row | no |
| `filtered` | a SUBSET of `alive`: findings whose `is_filtered()` is true — endpoints that responded but the module's filter dropped (over max-rtt, under min-rtt, over max-loss, colo mismatch) or that fell outside the module's retained top-N. An endpoint whose verdict is `Dead` is `dead`, never `filtered`. | yes |
| `cancelled` | bool: the scan ended before its plan completed (user cancel or budget exhaustion, §8) | yes |

- Consequence: `probed = alive + dead` exactly, `filtered ≤ alive`, and no counter can be negative. This holds on every path: a token fire during `finalize` still yields one finding per `Alive` outcome (§3), so a cancelled post-phase never moves an answered endpoint from `alive` to `dead`. An endpoint aborted by the 500 ms drain never has an outcome admitted, so it is in none of the counters.
- A module's own `status` column keeps its own vocabulary (warp: `alive` / `cookie` / `torn-down`; cdn: `ok` / `origin-suspect`). Core never interprets it: the shared "filtered" notion is `is_filtered()`, not a status string, so a module can add status values without changing core.
- The SERIALIZED field set is exactly `{probed, alive, filtered, cancelled}` — the object `04-cli.md` §3 mandates and the module specs repeat. `dead` is not part of the JSON/CSV contract. The serialized module id uses the key `module` (the CLI's `{ module, … }` document); the Rust field stays `module_id` and is renamed only in the hand-written `Serialize` impl.
- `wall_time` serializes as an integer number of milliseconds (`self.wall_time.as_millis() as u64`); serde's `{secs, nanos}` default never reaches the document.
- JSON: the projected summary; each finding is an object keyed by the row's column keys.
- CSV: headers are the module's `ColumnSpec` list in declared order; one row per finding, in the same order as the table (ranked ascending, then unranked in stable `finalize` order); each cell is looked up by `key` in the finding's `FindingRow` (`Null`/missing renders empty). Headers never come from the finding type; rendering is `core::output::write_csv` (§4.1).
- `to_row()` emits exactly the keys declared by `columns()`; a missing or extra key is a module bug. There is no `extra` map (§12): a fact a module does not produce is `CellValue::Null` in a declared column.
- Table output: the same `ColumnSpec` columns; rows are ranked first in ascending `sort_rank` order, then every unranked finding in stable `finalize` order — unranked rows still render; frontends may hide columns but not invent module data.
- Modules that want extra human columns extend their frontend table config, not the core model.

### 4.1 Shared output writer

Formatting lives in core, once, so the CLI and any future GUI export emit identical bytes:

```rust
// core::output
pub fn write_csv(columns: &[ColumnSpec], rows: &[FindingRow], out: &mut impl Write) -> Result<(), OutputError>;
pub fn write_json(summary: &ScanSummary, out: &mut impl Write) -> Result<(), OutputError>;
```

BOTH export paths call `core::output`; no frontend formats rows itself. The rendering rules are fixed here because they are the cross-frontend contract:
- A `CellValue::Number` renders with at most 3 decimals and trailing zeros trimmed — `12`, `12.5`, `12.125`. `CellValue::Text` is written **verbatim and unquoted — there is no CSV escaping**, so a text cell containing a comma, quote or newline would break the row; no shipped column produces one. `CellValue::Null`, and a key absent from the row, both render empty. `Bool` renders `true`/`false`.
- The line terminator is `"\n"` on every platform, never CRLF, so two writers produce identical bytes.
- CSV headers are the declared `ColumnSpec` list in declared order, one row per finding, cells looked up by `key`; JSON is the serialized summary (§4), each finding keyed by its column keys, followed by one newline.

CLI↔GUI byte parity is pinned against one implementation, never against two formatters (§11).

## 5. Module system

A module is a crate exposing one stateless `ScannerModule` instance + metadata:

```rust
pub trait ScannerModule: Send + Sync + 'static {
    fn meta(&self) -> &ModuleMeta;
    fn subcommands(&self) -> &[SubcommandSpec];
    fn run_command(&self, id: &'static str, args: &ModuleOptions, cancel: &CancellationToken)
        -> BoxFuture<'_, Result<(), ScanError>>;
    fn options_spec(&self) -> &OptionsSpec;
    fn columns(&self) -> &[ColumnSpec];
    fn plan(&self, opts: &ModuleOptions) -> Result<TargetPlan, ScanError>;
    fn probe(&self, opts: &ModuleOptions) -> Arc<dyn Probe>;
    fn finalize<'a>(&'a self, outcomes: &'a [ProbeOutcome], opts: &'a ModuleOptions,
                    cancel: &'a CancellationToken)
        -> BoxFuture<'a, Result<Vec<Box<dyn ModuleFinding>>, ScanError>>;
}

pub struct ModuleMeta {
    pub id: ModuleId,
    pub name: &'static str,
    pub version: &'static str,
    pub description: &'static str,
    pub cli_name: Option<&'static str>,                // optional CLI override; None => "<id>-scan"
    pub range_policy: RangePolicy,                     // §6
    pub actions: &'static [ActionSpec],                // module-declared UI actions, rendered generically
    pub dialogs: &'static [DialogSpec],                // module-declared dialogs; a dialog's confirm runs run_command
}

pub struct ActionSpec {
    pub id: &'static str,                              // stable, module-owned; the GUI dispatches on it
    pub label: &'static str,                           // display text in the action row
    pub kind: ActionKind,
}

pub enum ActionKind {
    OpenDialog { dialog: &'static str },   // names a DialogSpec in meta().dialogs; the GUI hosts it generically
    RunCommand { command: &'static str },  // runs run_command(command, …) with the module's current scan options
}

pub struct DialogSpec {
    pub id: &'static str,                              // stable, module-owned; ActionKind::OpenDialog names it
    pub title: &'static str,                           // dialog title
    pub fields: &'static [OptionSpec],                 // generic form fields (the OptionSpec kinds OptionsSpec declares)
    pub confirm_command: &'static str,                 // run_command id executed on confirm
}
```

`meta().range_policy` is the module's single declared policy; plan validation consults it, never a global allowlist. `meta().cli_name` is the optional override for the default CLI subcommand name `<id>-scan`: `Some(name)` replaces it, `None` lets the CLI frontend derive `<id>-scan`. It changes nothing else — the config table (`[modules.<id>]`) and the subcommand group prefix stay keyed by `id` (`04-cli.md` §2). `subcommands()` on the trait is the only accessor and the single source of module-owned CLI commands (no copy on `ModuleMeta`). Only warp declares commands — five of them: `export`, `identity register` (`--force`), `identity import <file>`, `identity save` and `identity show`, each with the `args` it accepts (`02-warp-scan.md` §5, §11.3); cdn declares none.

`meta().actions` is how a module-specific action reaches the shared GUI: the generic module view renders every declared `ActionSpec` in its action row, opening the named `DialogSpec` for `OpenDialog { dialog }` and calling `run_command(command, …)` for `RunCommand { command }`. warp declares both kinds — `Identity…` (`OpenDialog { dialog: "identity" }`) and `Register identity` (`RunCommand { command: "identity register" }`) — and one dialog, `identity`, whose `confirm_command` is `identity save`; cdn declares no actions and no dialogs. `subcommands()` stays the CLI-facing declaration and `dialogs` the GUI-facing one, and neither implies the other: all three execute through `run_command`.

**Command and dialog execution.** Declarations do not execute: `subcommands()` and `meta().dialogs` say what a module provides, and `run_command(id, args, cancel)` is the one trait entry that runs a declared command or a dialog's confirm. BOTH frontends dispatch by declared id/name only. The CLI builds the nested command tree from each `SubcommandSpec.name`'s path segments, renders each command's declared `args`, resolves the invocation into a `ModuleOptions` and calls `run_command(name, &args, &token)` — so no CLI code parses `identity import`'s file path or `identity register --force`, and no CLI code holds a per-command arm. The GUI renders a declared dialog as a generic form from `DialogSpec.fields` (the same `OptionSpec` kinds the option form uses) and, on confirm, calls `run_command(confirm_command, &args, &token)`. A command is not a scan: it takes no `TargetPlan`, emits no `ScanEvent`s and sits outside the Plan → Run → Finalize pipeline; it reports failure through the same typed seam — a missing or malformed argument is the module's own `OptionsInvalid` (exit 1), and identity bootstrap failures are `Network { .. }` / `RegistrationRejected { .. }` / `IdentityMissing` (§8). Because the module validates its own argument surface, the frontends encode neither which args exist nor which are required.

Options travel per call, never through module state: `plan`, `probe` and `finalize` all receive the scan's `ModuleOptions`, and `finalize` also receives the scan's `CancellationToken` — its post-probe phases can run for tens of seconds, so cancellation must reach it (§3.3); when the token fires, `finalize` returns one finding per `Alive` outcome it was given — the post-phase columns the cancelled phase would have computed left `CellValue::Null` — never a prefix and never an error: a `Dead` outcome alone produces no finding, so a cancelled post-phase cannot turn an answered endpoint into `dead`. The registry therefore holds one stateless instance per module — no factory and no per-scan construction. `finalize` is the single outcomes → findings step: a module's post-probe phases run inside it (cdn's filter + download; warp's tier-2 validation when enabled), which is why it is async. `finalize` returns the module's findings, each with its module-set `sort_rank`; core awaits it, then orders them (§4). A module with no post-probe phase returns its findings directly.

The seam's vocabulary — each is a short data type, not a trait:

```rust
pub struct ModuleOptions {
    pub values: BTreeMap<String, OptionValue>,       // one entry per option the frontend resolved; a ModuleResolved key is absent unless set
}

pub enum OptionValue { Bool(bool), Number(f64), Text(String), List(Vec<String>) }

pub struct ProbeTarget {                // one endpoint: the probe unit
    pub addr: IpAddr,
    pub port: u16,
}

pub struct ScanTarget {                 // one address and the ports to try on it
    pub addr: IpAddr,
    pub ports: Vec<u16>,
}

pub struct TargetPlan {
    pub recipe: GenerationRecipe,              // always GenerationRecipe::default() today: every plan is resolved
    pub targets: Vec<ScanTarget>,              // resolved addresses + ports
    pub plan_endpoints: usize,                 // endpoint total: the progress denominator
    pub stop_on_first_answer: bool,            // module policy: skip an address's remaining ports once one endpoint answered
    pub attempts_per_probe: u8,                // 1..=4, module policy
    pub per_attempt_timeout: Duration,         // each attempt's cap, module-selected (cdn: 1 s tcp / 1 s http today — see below)
    pub probe_overhead: Duration,              // the module's fixed per-probe cost (warm-up connection, noise delay)
    pub per_probe_timeout: Duration,           // probe_overhead + attempts_per_probe × per_attempt_timeout
    pub charged_packet_count: u64,             // endpoints × per-probe packet cost (formula below)
}

pub struct ProbeBudget {
    pub per_attempt_timeout: Duration,  // each attempt gets this
    pub max_attempts: u8,              // 1..=4
    pub overhead: Duration,             // the module's fixed per-probe cost (warm-up connection, noise delay)
    pub cancel: CancellationToken,      // the scan's token: observe it at every await
}

pub struct OptionsSpec {
    pub entries: &'static [OptionSpec],
}

pub struct OptionSpec {
    pub key: &'static str,
    pub kind: OptionKind,           // bool | number(min,max) | enum(variants) | text | secret | list
    pub default: OptionDefault,
    pub help: &'static str,
}

pub enum OptionDefault {
    Static(OptionValue),   // always present in ModuleOptions
    ModuleResolved,        // absent unless set; the module derives it from the other options
}

pub enum OptionKind {
    Bool,
    Number { min: f64, max: Option<f64> },   // max: None = no upper bound
    Enum { variants: &'static [&'static str] },
    Text,
    Secret,                                  // a credential: frontends mask it and never echo it
    List,
}

pub struct SubcommandSpec {
    pub name: &'static str,                            // command path under the module's group: "identity import"
    pub description: &'static str,
    pub args: &'static [OptionSpec],                   // the command's declared arguments (Text: the file path; Bool: --force)
}
```

`ModuleOptions` is the module's option map — key → typed value — built by the frontend from `OptionsSpec` (CLI from flags + config file; GUI from the spec-driven form); the module converts it into its own typed options struct. It is the single value the frontend produces and the module consumes, which closes the CLI and GUI paths onto one seam. **Credentials are not options:** a module that needs one loads it itself when it builds its probe — the warp module's `probe()` construction reads `identity.json` from the resolved config dir (`02-warp-scan.md` §5), and an identity that is missing after plan validation passed is a typed `IdentityMissing` failure, never a silent probe with no key. `ScanTarget` is one address plus the ports to try on it; the runner expands addresses × ports into `ProbeTarget` endpoints, and `ProbeTarget { addr, port }` is the probe unit. `TargetPlan` is what `plan()` returns and core validates (§3), and it is SELF-SUFFICIENT for the run: it carries `plan_endpoints` and the timing inputs (`per_attempt_timeout`, `probe_overhead`, `per_probe_timeout`), so the runner builds each probe's `ProbeBudget` from the plan (`attempts_per_probe` → `max_attempts`, plus `per_attempt_timeout`, `probe_overhead` and the scan token) and the frontend never has to know a module's per-mode timings. `ProbeBudget` is what the runner hands each probe — per-attempt timeout, attempt cap, fixed overhead, and the scan's cancellation token; the whole probe is capped by the one normative formula in the probe time model (`overhead + max_attempts × per_attempt_timeout`). `SubcommandSpec` declares one module-owned CLI command: `name` is its path under the module's group, `args` its declared argument surface — the same `OptionSpec` field kinds the option form uses — so the CLI renders arguments it was told about and never hard-codes one.

**Charged packet count.** `charged_packet_count` = endpoints × (attempts per probe + warm-ups per probe + noise datagrams per probe) — the total packets the scan may emit, where endpoints is the total endpoint count the plan will probe — Σ `targets[i].ports.len()`. `attempts_per_probe` is a plan field; `warmups_per_probe` and `noise_datagrams_per_probe` are module policy constants. It is the only charged counter; the ceiling is 250,000 packets per scan (`MAX_CHARGED_PACKETS`, §9). Examples: cdn tcp default = 5,956 × (4 + 1 + 0) = 29,780; warp discovery/light (the default) = 112 × 54 × (1 + 1 + 5) = 42,336; warp `full` at 3,584 addresses = 3,584 × 54 × (1 + 1 + 0) = 387,072 packets with noise off, 1,354,752 at the default `light` and 10,063,872 at `heavy` — so `full` over whole /24s is rejected by the packet ceiling whatever the noise preset.

**Probe time model (normative).** A probe's wall-clock cost has three parts: the module's fixed `overhead` (its warm-up connection(s) and any noise-delay phase), plus up to `max_attempts` attempts, each bounded by `per_attempt_timeout`. The probe's total cap is `overhead + max_attempts × per_attempt_timeout`, and the plan's `per_probe_timeout` IS that cap. Every time figure in the set — the feasibility floor, the module specs' per-probe costs, the budget examples — uses this one model. Worked examples: cdn tcp = overhead 1 s (one warm-up connect) + 4 × 1 s = **5 s per probe** → 30 address-waves × 5 s = 150 s floor; warp pinned/light = overhead 25 ms (5 noise datagrams × 5 ms) + 1 × 1.5 s ≈ **1.525 s per probe** → 1 wave × 1 port ≈ 1.5 s; warp discovery/light = 1 wave × 54 ports × 1.525 s ≈ **83 s**, the floor that fits the 90 s default; warp heavy = overhead 7.5 s (50 datagrams × 150 ms) + 1 × 1.5 s = **9 s per probe**. The noise preset therefore charges the scan twice — packets (the datagrams) and time (the delay) — and the two must agree.

**How `--timeout` reaches the plan.** The frontend resolves the wall-clock ceiling and writes it into the module's `scan-timeout` option inside `ModuleOptions` before calling `plan()`. Resolution in the CLI is exactly three steps: the `--timeout` flag → the `scan-timeout` option already set on the command line (`options.get("scan-timeout")`, which is the static default unless the flag was given) → a hardcoded per-module default (`warp` 90, otherwise 180). The GUI does the same without the flag step: the option as sent, else 90 for warp and 180 for anything else. The config file's `[engine] scan-timeout` is **never read**. Every module declares the option in its `OptionsSpec`; `plan()` validates the module's feasibility floor against that value, so an impossible ceiling is rejected before any socket opens.

**How `concurrency` reaches the runner.** `concurrency` is a RESERVED option key: every module declares it in its `OptionsSpec` with a static default (warp 512, ceiling 4,096; cdn 200, ceiling 512 in tcp mode and 200 in http mode), and it is the ONLY declared source of `ProbeRunnerConfig.concurrency` — `TargetPlan` carries no concurrency field and `OptionsSpec` is generic, so nothing else can supply it. Both frontends resolve it the same way: the `concurrency` option as set on the command line or form, else a hardcoded per-module default (warp 512, otherwise 200). `[engine] concurrency` is never read. The ceilings have one runtime owner each, and the module's is the one that fires: the MODULE's option-validation step owns its declared ceiling and returns `OptionsInvalid` (exit 1) from `plan()` — the first of §3's four checks — so a value above a module's ceiling never reaches core, and core never reports a module's declared bound. Core's 4,096 is a RUNNER-CONSTRUCTION BACKSTOP, not a plan-time check: `ProbeRunner::new` rejects `concurrency > 4_096` (and `concurrency == 0`) with `InvalidPlan` (exit 3) before any probe or socket exists, and no plan-time check can see the value at all because `TargetPlan` carries no concurrency field. So 5,000 is the module's `OptionsInvalid`, not core's error; 513 is inside warp's declared 4,096 ceiling (accepted there) but above cdn's 512 tcp / 200 http ceiling, so the cdn module returns `OptionsInvalid`. The backstop is unreachable through a correctly declared module, which is why it has its own test that constructs the runner directly (C7, §11).

`OptionsSpec` is the declarative option schema above — entries of kind bool / number(min,max) / enum(variants) / text / secret / list, each with a static or a module-resolved default and help text. It drives: CLI `--help` generation and flag parsing, and GUI form layout (config-file parsing reads the option keys too, §7). Modules own one typed options struct and a conversion from `ModuleOptions` (`WarpOptions::try_from_options`, `CdnOptions::try_from_options`); the spec is hand-written next to it. `OptionKind::Secret` marks a credential field — today only the `private_key` field of warp's identity dialog uses it. The GUI renders it masked (`type="password"`, `autocomplete="new-password"`); the CLI treats it exactly like `Text` and applies no masking.

**Option defaults.** `OptionDefault::Static(value)` means the key is always present in `ModuleOptions`. `OptionDefault::ModuleResolved` means the key is ABSENT from `ModuleOptions` unless the user set it, and the module computes the effective value from the other resolved options; the help text documents the derivation. A module declares either form per key, and the frontend must not guess a missing key — absent means module-resolved, never "use a default". warp's `pool`, `port-mode`, `sweep-ports`, `noise` and `format` are `ModuleResolved`, and the module publishes the value it falls back to through `cftool_warp::resolved_default(key)` (`"default"`, `"discovery"`, `"first"`, `"light"`, `"wg"`), which the GUI sends to the frontend as each option's `resolved_default` so the form can show it; cdn's `mode` is `ModuleResolved` with `resolved_default` → `"tcp"`. Module-resolved keys stay user-settable (flag, config, GUI field) and are still validated by the option spec.

**Known defect — cdn's per-mode defaults are static.** cdn's `attempts` and `timeout-per-probe` are declared `Static` — `4.0` and `1000.0` — while `CdnOptions::try_from_options` computes the intended per-mode values (`attempts` fixed at 4 for tcp and 1 for http; `timeout-per-probe` 1000 ms tcp / 2000 ms http) and then rejects any *explicit* value that differs. Because the frontend seeds every static default into `ModuleOptions`, the option is always present: `cftool cdn-scan --mode http` is refused with exit 1 (`invalid option \`attempts\`: http mode fixes attempts at 1`) unless `--attempts 1` is passed, and http mode's per-attempt timeout is 1000 ms, not 2000. The per-mode default is implemented in the module but unreachable through the shipped declaration.

### 5.1 Registration

Frontends declare the modules they ship in one place — inline in `main`, behind a `OnceLock` in the GUI; there is no `modules.rs`:

```rust
// crates/cli/src/main.rs — crates/gui/src/main.rs does the same behind a OnceLock
let mut registry = ModuleRegistry::new();
registry.register(Box::new(cftool_warp::WarpModule::new())).expect("register warp");
registry.register(Box::new(cftool_cdn::CdnModule::new())).expect("register cdn");
```

`ModuleRegistry` is a `Vec<Box<dyn ScannerModule>>` indexed by `ModuleId` with duplicate-id rejection, in registration order. That is the declarative integration surface — but a removal touches every place the build names the crate, and today both frontends name module crates in more places than the registration line. Removing a module means: delete the crate directory (`crates/modules/<id>/`), drop its entry from the workspace manifest's `members` and `[workspace.dependencies]`, remove each frontend's `Cargo.toml` dependency line, remove each frontend's `.register(...)` line, **and** edit the per-module arms that construct a module or resolve a module-resolved default — `crates/cli/src/main.rs` (`match module.meta().id.0.as_str() { "warp" => …, _ => Cdn }` for the runner's module) and `crates/gui/src/main.rs` (`module(id)` and `resolved_default(module_id, key)`, both `match id { "warp" => …, _ => … }`). **Known deviation:** these arms break Vision principle 1's "zero frontend edits" bar. They exist because the registry owns `Box<dyn ScannerModule>` and `ProbeRunner::new` needs an `Arc<dyn ScannerModule>`, and because `resolved_default` is a per-module function the core `OptionsSpec` cannot carry. Command and dialog dispatch is *not* one of them: both frontends reach a module's commands and dialogs by declared id only (§5), so removing the registration still removes the command group, the dialogs and the sidebar entry together. The GUI frontend also hard-codes one module id outside Rust: `ResultsTable.svelte` shows its per-row **Export config** button only when `module.id === "warp"`, because that exporter renders the WARP identity.

Dynamic loading (cdylib plugins) is **out of scope** (Vision N4 in `00-vision.md`): the maintenance cost (ABI stability, cross-platform loading, security surface) buys nothing while all modules ship in-repo. The trait boundary above is the seam; if a plugin story is ever wanted, module construction moves behind a loaded-library shim, and the per-module arms above are the first thing it must replace.

### 5.2 Test seams

`cftool-core` owns the probe-source injection point. `ProbeSource` is a one-method core trait:

```rust
pub trait ProbeSource: Send + Sync + 'static {
    fn probe(&self, opts: &ModuleOptions) -> Arc<dyn Probe>;
}
```

Its PRODUCTION implementation is each frontend's own `ModuleSource`, which wraps the scan's module and returns `module.probe(opts)` (§5's `ScannerModule::probe`), so the engine has exactly one way to obtain a probe and a module is never bypassed: no second engine path exists. The start surface takes the `ProbeSource` (§3, Runner surface), never a raw `Arc<dyn Probe>`. `ScriptedProbeSource` overrides `probe` to replay scripted probe responses — its probes satisfy the same `Probe` bound — so the mock substitutes at exactly one seam. The core mock **types** are always compiled — they are ordinary core code, not feature-gated. The cargo feature `mock` on `cftool-core` enables only the SCRIPT LOADER (`load_script`, reading the JSON script file, and `apply_script`); the CLI's own `mock` feature forwards it and compiles the `--mock` flag. Production builds carry the types, but no flag and no loader exist in them. The GUI has no `--mock` flag and its `mock` feature only swaps the identity, so a GUI scan always performs real network probes.

The scripted identity is NOT core's: the identity artifact and the `IdentityMissing` gate belong to the warp module (`02-warp-scan.md` §5), so the scripted identity is a WARP-side seam — `cftool-warp` provides it and its own `mock` feature enables the scripted-identity loader (`scripted_identity`). Core must not depend on a module (§1), and does not.

The script defines the target set and the probe responses: `{ targets: [{ ip, port, verdict, rtt_ms }] }`, where `{ ip, port }` is a `ProbeTarget` and `verdict` is `alive` | `cookie` | `dead` (mirroring `AliveKind` / `DeadReason`). `rtt_ms` is REQUIRED for `alive` (`ScriptPlan::validate` rejects it otherwise), OMITTED for `cookie` (a cookie reply has no RTT) and optional for `dead`. The scripted probe consumes wall-clock `rtt_ms` per target before returning its verdict — bounded by the probe budget derived from the plan — so a scripted scan is fast by default and can be made to outlast a ceiling on purpose.

When a script is supplied it REPLACES the plan's target set AFTER plan validation has run: `apply_script` groups the script's targets by IP, sorts and deduplicates each address's ports (so the plan is deterministic), rewrites `targets` AND `plan_endpoints` together — the progress denominator (§3.1) — so `totals.probed` equals the script's target count. The packet-budget and feasibility-floor checks are evaluated PRE-replacement, because they describe the plan the module would really run: a scripted scan's charged count is the plan's, not the script's. A plan-validation-only check needs only the scripted identity.

**Command and dialog runtime.** `run_command` is a module entry outside the scan pipeline, so it reuses the frontends' existing async path and nothing new: the CLI awaits the returned future on its own multi-thread runtime and maps the `ScanError` to §8's exit codes; the GUI runs it as the `run_command` Tauri command on Tauri's async runtime, returning the module's error text so the UI can show it inline (the dialog's confirm stays disabled while the command is in flight) — the same bridge scans use. A command takes NO scan permit: only `ProbeRunner::run` acquires the process-wide slot (§3.3), so `run_command` never returns `Busy` and never holds the slot against a scan. The frontend creates the per-command `CancellationToken` (today neither frontend trips it early — the token is only created and dropped); the module observes it at every await (registration transport, identity-file write) and returns `Err(Cancelled)` rather than a silent partial success.

## 6. Range sources & policies

Two named policies, both subsets of Cloudflare-owned space:

| Policy | Membership | Source |
| --- | --- | --- |
| `RangePolicy::PublishedCdn` | Cloudflare's published CDN lists (15 IPv4 + 7 IPv6 CIDRs) | compiled snapshot (`PUBLISHED_V4_SNAPSHOT` / `PUBLISHED_V6_SNAPSHOT`) — a refresh seam exists but nothing calls it |
| `RangePolicy::WarpEndpointPools` | the WARP endpoint-pool superset: 14 IPv4 /24s + 2 IPv6 /48s (`02-warp-scan.md` §2.1) | compiled snapshot only (`WARP_V4_POOLS` / `WARP_V6_POOLS`) — Cloudflare publishes no list for these |

- Each module declares exactly one policy in `ModuleMeta::range_policy`. Core validates a plan against that declared policy, never against one global list: the WARP default plan contains `8.x` /24s that are Cloudflare-owned but absent from the published CDN lists, so a global published-list allowlist would reject the warp module's own default. (The v6 pools are not such a case: `2606:4700:d0::/48` sits inside `2606:4700::/32`, which is in Cloudflare's published v6 list.)
- **Outer gate (Vision N3 in `00-vision.md`):** the union of both policies is the documented Cloudflare-owned boundary, and `core::ranges::is_cloudflare_owned(IpAddr)` answers membership in it. It is NOT a runtime plan check: a module's declared policy is by definition a subset of the union, so a union test run after the declared-policy test could never reject anything the first one admitted — a second runtime check is not built. Core validates the DECLARED policy only, at runtime, before any probe. The subset relation is a test-time invariant instead: the range-policy test (§11) asserts it over the two compiled snapshots — every CIDR in either snapshot is inside the union, and an address outside both is outside it — so the union function stays pinned to the compiled policies and a snapshot edited away from them fails the tests rather than passing a plan. The union remains the boundary a new module's policy must sit inside.
- **Ranges are a compiled snapshot.** `core::ranges::RangeSource::refresh_published` exists and is unit-tested, but nothing in the product calls it; its own doc comment states the HTTP fetch and 24 h disk cache are "wired when a frontend or module adds an HTTP client". `cftool ranges refresh` prints `cftool uses the compiled Cloudflare snapshot; no refresh is needed.` and exits 0. Updating a range therefore means editing the snapshot constants and rebuilding.
- Module-level custom input (`--cidr` in warp, `02-warp-scan.md` §2.2) is validated against the same declared policy (`cidr_fully_contained`, which accepts a CIDR that spans several contiguous policy networks, such as a /22 over four WARP /24s); the union is not a way around a module's narrower policy.

## 7. Configuration

The config file is `cftool.toml` in the platform config dir (`dirs::config_dir()` + `cftool`; `%APPDATA%\cftool` on Windows), or the path given to `--config`. The file is parsed into `CftoolConfig` — three `BTreeMap` tables of raw `serde_json::Value` — and only one of the three is read by anything:

| Table | Contents | Read today? |
| --- | --- | --- |
| `[engine]` | intended: default concurrency, output dir, scan-timeout defaults | **never read** — `--timeout` and `concurrency` fall back to hardcoded defaults, not to this table |
| `[modules.<id>]` | per-module option values, keyed by option key | read by the CLI only, under the rules below |
| `[gui]` | intended: `theme`, `window` geometry, `last_module` | **never read** — the GUI declares no config command and writes no file |

- **Loading:** a missing file is not an error (defaults apply); an unreadable or malformed file is a single `error: …` line naming the path and the fix, exit 1. Only TOML validity is checked.
- **The one rule that works:** while preparing a scan, the CLI copies a `[modules.<id>]` value into the scan's options only when the option is **unset** in `ModuleOptions` and the key parses against the option's `OptionKind` (`parse_option`). Because every `Static` default is seeded before this step, a statically-defaulted option can never be set from the file — only `ModuleResolved` keys (warp's `pool`, `cidr`, `port-mode`, `port`, `sweep-ports`, `noise`, `node`, …) can. A value that fails to parse, a key that is not an option, and a `[modules.<id>]` table for an unknown module id are all **silently skipped** — there is no warning and no error.
- **Unknown keys are not errors.** There is no typo protection anywhere in the file: unknown keys in `[engine]`, `[gui]` and `[modules.<id>]` load without complaint.
- **Not implemented:** the intended validation layer. `core::config::validate_config` — unknown key in `[engine]`, `[gui]` or a registered module → `ConfigError::UnknownKey`; a `[modules.<id>]` table for an unregistered id → a warning string — exists and is unit-tested, but **no frontend calls it**. The intended layering (compiled defaults → config file → frontend overrides, with `[engine] scan-timeout` / `concurrency` as fallbacks) is likewise not wired: §5's two resolution chains stop at the command line.
- **`config init` writes a template whose keys are mostly not options.** `config_template()` emits `[engine] scan-timeout = 30` / `concurrency = 4`, `[modules.warp] enabled` / `threads`, `[modules.cdn] enabled` / `provider`, and `[gui] theme` / `window` / `last_module`. Only the `[engine]` keys name real concepts (and are not read); `enabled`, `threads` and `provider` are not option keys of any module, so a user who follows the template changes nothing.
- **Secrets:** the WARP identity private key (`identity.json`, `02-warp-scan.md` §5) is the only credential: 0600 on unix, user-profile ACL on Windows. It never appears in `cftool.toml`, JSON/CSV output, logs, or the GUI's results table. **Known defect:** `cftool warp identity show` prints nothing today, so the CLI has no masked display of the stored identity; the GUI's config-export dialog does mask the private key in its preview.

## 8. Error model

- `ScanError`: typed enum at the core/module boundary, `thiserror`-derived: `InvalidPlan`, `AllowlistViolation`, `OptionsInvalid { .. }`, `Network { .. }`, `Cancelled`, `BudgetExhausted`, `Busy`, `ResultLaneOverflow { capacity }`, `Internal { .. }`, `IdentityMissing`, `RegistrationRejected { status, api_version }`. No frontend converts it to `anyhow` — `anyhow` is a declared dependency of `cftool-core`, `cftool-warp`, `cftool-cdn` and `cftool` (not `cftool-gui`) but is not used in any source file — and there is no error-chain printing.
- **Exit codes (authoritative — `04-cli.md` §6 is the CLI's copy of this table):**

  | `ScanError` | Exit code |
  | --- | --- |
  | `OptionsInvalid { .. }` | 1 |
  | `InvalidPlan`, `AllowlistViolation`, `IdentityMissing` | 3 |
  | `Network { .. }`, `Busy`, `RegistrationRejected { status, api_version }` | 4 |
  | `Cancelled` | 5 |
  | `BudgetExhausted` | 5 |
  | `ResultLaneOverflow { capacity }`, `Internal { .. }` | 6 |

  Usage and argument-parse errors are the argument parser's own exit 2 and are never a `ScanError`. The GUI presents recoverable errors inline — a failed `start_scan` or `run_command` returns its message as a rejected promise, which `bridge.ts` folds into the `Failed` phase or a one-line notice — never a panic. Exit 5 is derived from `totals.cancelled == true` whenever a summary exists — a user cancel and a budget exhaustion both terminate in `Done` with `Ok(summary)` (§3.1). The `Cancelled` and `BudgetExhausted` rows are the no-summary fallback, not the primary path: `Err(Cancelled)` when the result-lane receiver was dropped (the consumer went away) before `Done` could be enqueued, and `Err(BudgetExhausted)` when the budget is zero before `Started` is sent. Neither applies to a normal cancel or budget stop.
- **Error output:** one line, `error: {error}`, where `{error}` is the thiserror `Display` of the `ScanError` (e.g. ``invalid option `attempts`: http mode fixes attempts at 1``). There is no separate "next step" hint line, and `--verbose` does not print an error chain — it only replays buffered `Log` events after the scan.
- **Output-write failure:** a failure writing an output file (`--csv <path>`) is a runtime error → exit 4, printed as `error: could not write <path> - <error>` or `error: could not write output - <error>`. It is not a `ScanError` variant: the scan succeeded, only the sink failed.
- **Budget exhaustion (`BudgetExhausted`):** reaching the engine's wall-clock `total_budget` mid-scan ends the scan with the partial results collected so far and `totals.cancelled = true`; it is a graceful stop, not a crash, and it terminates through `Done`, not `Failed` (§3.1), after the runner fires the token and drains for up to 500 ms (§3). The runner returns `Err(BudgetExhausted)` ONLY when `total_budget` is zero — checked before `Started` is sent — and emits `Failed(BudgetExhausted)` on the lane first. A mid-scan budget stop logs one `Warn` line (`scan budget ceiling {:?} exhausted; finalizing partial results`) and exits 5 through the summary.
- **Plan-time floor:** if the resolved scan ceiling (the engine's `total_budget`; resolved by the frontend and written into `scan-timeout` per §5) is below the plan's feasibility floor, `plan()` returns `InvalidPlan` (exit 3) before anything is probed. The floor is the MODULE's own (`02-warp-scan.md` §6.1, `03-cdn-scan.md` §5): `scan-timeout ≥ ceil(addresses / concurrency) × ports_per_address × per_probe_timeout`, where `per_probe_timeout` is the probe's total cap under the probe time model (§5); cdn adds its speed-sampling term to the floor. Core defines no second formula.
- **`Network { .. }`:** produced only by the registration transport — the one `POST` in `registration::register` — on a DNS, connect or TLS failure (`02-warp-scan.md` §5); exit 4. Probe-level network failures are not this variant: they are `DeadReason`s on a `ProbeOutcome`.
- `IdentityMissing` and `RegistrationRejected` are raised by the warp module's identity bootstrap (`02-warp-scan.md` §5), not by the engine; the pure `registration_hint(status)` supplies the per-status cause text (`404` → API version drift, `403` → likely fingerprint/policy rejection, `429` → rate limited, no automatic retry).
- **Panics:**
  - Probe futures are polled through a hand-rolled `CatchUnwind` (`std::panic::catch_unwind` + `AssertUnwindSafe`; core uses no `futures` crate); a panic becomes `Dead { reason: DeadReason::Internal }` for that endpoint, counted dead, and the scan continues. One bad probe never kills a scan.
  - A `JoinError` — a spawned probe task failing outside its probe future — does **not** fail the scan: the runner emits one `Warn` `Log` ("probe task failed outside the probe future") and continues; no outcome is admitted for that endpoint, so `probed` does not count it.

## 9. Concurrency & performance budgets

Vision §3.1 sets the volume budget; architecture enforces it. Module specs own defaults, which may go lower but never higher.

| Budget | Limit | Enforcement |
| --- | --- | --- |
| In-flight endpoint slots (concurrent probes) | module default ≤ 512; user override up to the hard engine ceiling 4,096 (`HARD_CONCURRENCY_CEILING`) | the module's option validation owns its declared ceiling and returns `OptionsInvalid` (§5) — the value never reaches core; core's runner-construction backstop rejects `concurrency > 4_096` with `InvalidPlan` in `ProbeRunner::new` before any probe opens (§5, tested by C7, §11); 4,096 is a hard cap, not a target |
| Charged packets per scan | 250,000 packets (`MAX_CHARGED_PACKETS`) | plan validation rejects `charged_packet_count > 250_000` before probing (`InvalidPlan`); count = endpoints × (attempts per probe + warm-ups per probe + noise datagrams per probe) (§5) |
| Result-lane endpoint bound | ≤ 64,512 endpoints (`MAX_PLAN_ENDPOINTS` = 65,536 result-lane events minus the 1,024-event control/log allowance) | enforced at plan time by core's `validate_plan`, which every module's `plan()` calls, with `InvalidPlan` (exit 3); `ResultLaneOverflow` is the runtime backstop only; a plan at exactly 65,536 endpoints is already over the line, so the allowance is never spent on more endpoints |
| Attempts per probe | 1..4 measurement tries of one endpoint, recorded in `ProbeOutcome.attempts` (an `AttemptRecord`); failure handling is module policy (cdn: 4 in tcp mode and 1 in http mode, each failed try = loss; warp: one try) | `ProbeBudget` caps in-probe tries; the `AttemptRecord` reports `tries_made`, `tries_succeeded` and each successful try's RTT on every outcome |
| Scans per process | 1 | one process-wide scan permit (§3.3); a second start returns `Busy` |
| HTTP-mode in-flight endpoint slots | ≤ 200 | Vision §3.1; the cdn module's `concurrency` option validation (`OptionsInvalid`) |
| Download/throughput phase | ≤ 512 MB **per candidate** (`speed-max-bytes`, 1–512 MB), ≤ 10 candidates | Vision §3.1; enforced per download by the cdn speed phase — there is no per-scan byte budget |
| Resident addresses | 100,000 | **Not implemented.** Every plan materializes its full `targets` (`recipe` is always `default()`); the endpoint and packet bounds above are what actually cap plan size, at 64,512 endpoints |

- Module defaults: warp 512 UDP in-flight endpoint slots (`02-warp-scan.md` §6); cdn 200 TCP (`03-cdn-scan.md` §4) — both are the module's `concurrency` option default (§5). HTTP-mode in-flight endpoint slots are ≤ 200 per Vision §3.1. No module default exceeds 512.
- Outcomes are buffered: core retains one `ProbeOutcome` per admitted probe for `finalize`, bounded by the 64,512-endpoint plan cap; the result lane (§3.1) is separate and bounded at 65,536 events. No memory-bound figure has been measured, so this document states none.

## 10. Platform notes

- Windows is the platform that gets the most attention, but all code stays `std`/tokio portable; the only platform-specific code is the `0o600` permission set on unix for `identity.json`. No `windows`-crate is used anywhere. The GUI is Tauri 2, which supports Windows/macOS/Linux; CI runs the gates on all three.
- Ctrl-C: the CLI spawns one task that awaits `tokio::signal::ctrl_c()` — the first press cancels the scan token; a second `ctrl_c().await` resolving triggers `std::process::exit(130)` immediately, with no summary. There is no custom console control handler.
- Config dir: `dirs` crate convention (`%APPDATA%\cftool` on Windows).
- **Toolchain floor:** `rust-version = "1.97"` in the workspace manifest (edition 2024); CI runs an MSRV job on 1.97.1. There is no frontend-framework MSRV note to add: the GUI is a Tauri 2 app (`tauri` 2.13.0) with a Svelte 5 UI built by Vite before the Rust build, so a GUI build needs Node as well as Rust.
- The GUI window is 1100×760 by default, minimum 760×520 (`crates/gui/tauri.conf.json`).

## 11. Testing (architecture level)

The tests that exist, by file:

- `crates/core/tests/p0a_types.rs` — the JSON summary contract (top-level keys, `module`, integer-ms `wall_time`, the four-field `totals`), RFC 3339 `started_at`, CSV float rendering and `Null`/missing-cells-empty with LF-only endings, JSON `null`, static vs module-resolved option seeding, the scripted probe's verdict mapping and cancellation override, `validate_config`'s unknown-key and stale-module behaviour, script validation (`alive` requires `rtt_ms`), and — under the `mock` feature — `apply_script` rewriting targets and the denominator.
- `crates/core/tests/p0b_ranges.rs` — plan validation per declared policy (a synthetic plan over the compiled `WarpEndpointPools` snapshot validates against that policy, one over the published CDN snapshot against `PublishedCdn`), an address outside the declared policy → `AllowlistViolation`, range-before-budget ordering, the packet ceiling and the endpoint bound → `InvalidPlan`, the union-subset invariant over both snapshots, custom-CIDR containment, snapshot counts and parsing, and `RangeSource::refresh_published`'s fallback/success/malformed-line behaviour.
- `crates/core/tests/p0c_runner.rs` — event ordering (`Done` last, exactly eight events for a three-target run), the final progress snapshot matching the totals, a full result lane → `ResultLaneOverflow`, receiver drop → `Cancelled`, cancellation stopping the run within 500 ms (C4), a second concurrent run → `Busy` (C5), a panicking probe → `Dead { reason: Internal }` with the scan continuing (C6), and the 4,096 runner-construction backstop (C7).
- `crates/core/tests/p0c_cancel.rs` — `stop_on_first_answer` skipping an address's tail ports and probing all ports when the flag is unset (C8), and a cancel during `finalize` keeping one finding per `Alive` outcome with the post-phase column `Null` (C9).
- `crates/cli/tests/cli_t.rs` — flags reaching the module by kind (number, bool, enum, list), unset options falling back to static defaults with `ModuleResolved` keys left unset, defaults being overridden, clap rejecting an unknown subcommand, ops-subcommand args reaching the module, the binary carrying `--file` to the module, and an out-of-range number exiting 1 with a clean usage error.
- `crates/gui/tests/gui_t.rs` — the registry exposing both modules with non-empty metadata, and two writer checks through `cftool_cli::export_json` / `export_csv` (the `"wall_time":1500` / `"module":"cdn"` keys, and declared headers with LF-only CSV).

These runner tests use a test-local scripted module and probe source (`crates/core/tests/support/mod.rs`), not core's `ScriptedProbeSource`, so they need no `mock` feature. Module suites (`crates/modules/warp/tests/warp_t.rs`, `crates/modules/cdn/tests/cdn_t.rs`) and in-crate unit tests cover plan validation, option errors, `finalize` folding and the exporters; two `#[ignore]` live tests in `cftool-warp` hit Cloudflare and need a registered identity. How the gates run is `06-qa.md`'s subject.

## 12. Decisions

- **No `extra` map.** `FindingRow` carries exactly the module's declared `ColumnSpec` keys; a tier-2-style field a module does not produce (e.g. warp `colo`/`exit_country` with tier 2 off) is a `CellValue::Null` cell of a declared column (`02-warp-scan.md` §8). Extra JSON fields would be schema drift; the declared columns are the schema.
- **The `time` crate's `OffsetDateTime`**, serialized RFC 3339 in JSON; no wasm needs, so no `SystemTime` fallback. The writer tests in §11 are fixed on this format.
