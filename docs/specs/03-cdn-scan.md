# cftool — cdn-scan Module Spec

- Status: Shipped (0.1.0-beta.3)
- Date: 2026-12-05
- Depends on: `00-vision.md`, `01-architecture.md`
- Evidence base: `docs/research/scanner-landscape.md` §2.1, §2.5, §2.6, §4-§5 (CFST methodology, source-verified)

## 1. Purpose

`cdn-scan` measures latency (and optionally throughput) of Cloudflare CDN edge IPs over Cloudflare's published ranges, so a user can pick the fastest healthy edge for their network — the CloudflareSpeedTest (CFST) methodology, rebuilt on cftool's engine.

Units (`01-architecture.md` §3): cdn probes one port per address, so an address and an endpoint coincide here; a **probe** is one endpoint's fixed number of tries; a **finding** is one endpoint that answered.

## 2. Target model

### 2.1 Ranges

Source of truth: Cloudflare's published lists — `https://www.cloudflare.com/ips-v4` (15 CIDRs) and `https://www.cloudflare.com/ips-v6` (7 CIDRs). The module declares `RangePolicy::PublishedCdn`. `plan.rs` reads the compiled snapshots `PUBLISHED_V4_SNAPSHOT` and `PUBLISHED_V6_SNAPSHOT` in `cftool_core::ranges`, and **nothing refreshes them at runtime**: core's `RangeSource::refresh_published` (an injected fetch, 24 h cache, snapshot fallback with a log line) is a tested seam with no production caller, and `cftool ranges refresh` only prints that the compiled snapshot is used. A scan therefore always samples the snapshot the binary was built with.

### 2.2 Sampling

- **IPv4 (default):** `sample-per-subnet` (1–256, default **1**) random addresses per IPv4 **/24** inside each published v4 CIDR (`sample_addresses`). A `HashSet` deduplicates within the /24; 256 enumerates the whole /24. The published list holds 5,956 /24s, so the default plan is **5,956 targets** — the CFST default.
- **IPv6 (opt-in):** `--v6` adds `v6-samples` (1–65,535, default 16) random addresses **per published v6 CIDR**, built as the CIDR's prefix plus random bytes from octet 8 onward and deduplicated across the whole plan. Sampling is bounded per published CIDR, not per /64: published v6 CIDRs are far larger than /64, so a per-/64 rule is not computable. 7 CIDRs × 16 = 112 targets at defaults. `--all-ips` supersedes v6 sampling.
- **`--all-ips` is refused unconditionally.** `build_plan` returns `ScanError::InvalidPlan` for every `--all-ips` plan, whatever its size; it never checks whether the plan would fit. The message is computed from CIDR arithmetic before any target is materialized (`address_count`) and names the count, the ceiling and the remedy:

  > `--all-ips plans 1,524,736 targets and 7,623,680 charged packets, over the 250,000 charged-packet ceiling; use --sample-per-subnet 2 --scan-timeout 300`

  (observed, exit 3). The arithmetic: 5,956 /24s × 256 = 1,524,736 targets × (4 + 1) charged packets. The remedy runs: 11,912 addresses stay inside the packet ceiling, and their latency floor is ceil(11,912 / 200) × 5 s = **300 s**, above the 180 s default — so `--sample-per-subnet` alone would only produce a second `InvalidPlan`. There is no narrowing option: against the current published list this flag cannot succeed, and it fails loudly with its remedy instead of silently truncating.
- **No custom ranges.** cdn-scan has no `--cidr` or `--ranges` flag; the target set is exactly Cloudflare's published CDN ranges (§8).

**Known cosmetic defect — wrong help text.** `sample-per-subnet`'s help reads "Addresses sampled per IPv6 /64 subnet" (`options.rs`); the option samples per IPv4 **/24**.

## 3. Ports & probe modes

| Mode | Probe | Attempts | Default |
| --- | --- | --- | --- |
| `tcp` | TCP connect handshake to `ip:port` | 4 (fixed, CFST `PingTimes`) | ✓ |
| `http` | HTTPS HEAD to `https://speed.cloudflare.com/`, connection pinned to the scanned IP (§3.1) | 1 (fixed) | |

- Port is `--port` (default 443 both modes, 1–65,535). http mode speaks TLS on that port; a plaintext `http://` request is never made.
- **Warm-up.** Each probe first makes one warm-up connect — TCP connect in tcp mode, a pinned `HEAD` with `Connection: close` in http mode — under a 1 s timeout (`WARMUP_TIMEOUT`). The warm-up is excluded from the `AttemptRecord` (no `tries_made` slot, no `try_rtts_us` entry) and from loss; its failure is ignored, since the measured tries decide. It is cdn's fixed `overhead` in the probe time model (`01-architecture.md` §5) and is charged as one packet per target.
- **Loss and liveness are carried by the outcome** (`01-architecture.md` §3.2): `ProbeOutcome { target, verdict, attempts: AttemptRecord, started_at }`. `tries_made` is the fixed count, `tries_succeeded` how many tries succeeded, `try_rtts_us` each successful try's RTT. `finalize` computes `loss_pct = (tries_made − tries_succeeded) / tries_made × 100` and `rtt_ms` as the mean of `try_rtts_us` (`loss_pct`, `mean_rtt_us`), once, so the `--max-loss` filter and the `loss_pct` column read the same field. Liveness is the verdict, not the try count: the probe returns `Alive { rtt: None, detail: AliveDetail { kind: AliveKind::Connected, facts } }` only when at least one try succeeded, else `Dead { reason: Unreachable | Timeout }` — `Unreachable` when any try saw a connect error, `Timeout` otherwise. A failed try is a **loss**, never a retry.
- **IP pinning is non-negotiable** (research §4 cdn #4): without it, http mode measures the local resolver's favorite edge, not the scanned IP.
- http mode records `colo` in the outcome's `AliveDetail.facts` and supports `--cfcolo FRA,HKG` filtering (§4 step 2) — CFST's killer feature for region-pinned users.

**Known defect — `attempts` and `timeout-per-probe` are declared `Static`, not mode-resolved.** The design is a module-resolved default of 4 / 1,000 ms for tcp and 1 / 2,000 ms for http (`01-architecture.md` §5 describes exactly that case). In the code both options are `OptionDefault::Static` — `attempts` 4, `timeout-per-probe` 1000 (`options.rs`) — so the CLI always injects 4 and 1000, and the module's `try_from_options` sees a user-set value. Consequences, observed on the binary:

- `cftool cdn-scan --mode http` is **refused with exit 1** — `invalid option `attempts`: http mode fixes attempts at 1` — unless `--attempts 1` is passed explicitly. The mode's own default is unusable from the CLI. (`--attempts 3` in tcp mode is refused the same way: "tcp mode fixes attempts at 4".)
- http mode's per-attempt timeout is **1000 ms**, not 2,000, unless `--timeout-per-probe 2000` is passed; so its `per_probe_timeout` is 1 s overhead + 1 × 1 s = **2 s**, not the 3 s the design states. The plan's floor message reports it: `30 waves x 2000ms per probe`.

### 3.1 http mode pinning contract

1. The request targets a hostname, `speed.cloudflare.com` (constant `SPEED_URL` = `https://speed.cloudflare.com/`), never an IP literal; TLS SNI and the `Host` header are therefore `speed.cloudflare.com`.
2. The connection is pinned to the scanned IP by `pinned_client(host, addr)`: `reqwest::Client::builder().resolve(host, addr)`, which overrides DNS for that one name so every connection the client opens reaches that exact edge IP. A hostname URL is required: an IP-literal URL bypasses `resolve()`, presenting no SNI and a foreign Host.
3. **One client per target.** reqwest pools connections per host, so a client shared between targets could hand a pooled connection created for one target's IP to another. One client serves the target's warm-up and all its tries, and is dropped afterwards — building one loads the TLS root store, which is wasted per try.
4. `Connection: close` on every request. Dropping the client closes its idle connections; no pool survives the scan (research §4 cdn #5, CFST PR #645).
5. Redirects are not followed (`redirect(Policy::none())`): a 3xx is a valid probe result, and following it would leave the pinned target.
6. A try succeeds only when the status is `200 | 301 | 302` **and** a colo is extracted. `extract_colo(cf_ray, server)` requires **both** a `cf-ray` header and `server: cloudflare` (case-insensitive); the colo is the `cf-ray` suffix after the last `-`, upper-cased. On success the probe records `facts["status"] = Number(code)` and `facts["colo"] = Text(colo)`; `finalize` reads `facts["colo"]` for the `colo` column and the `--cfcolo` filter and re-derives nothing. **This is policy, not detection:** an answer without both headers is counted a failed try even though the edge answered — stricter than CFST, and it marks a genuinely answering edge dead when a WAF/challenge response omits `cf-ray`, the usual case on hostile networks. `--mode tcp` is the mode to use on such networks.

## 4. Pipeline

Steps 2 and 3 run inside the module's `finalize` — the single outcomes→findings step, with no separate `summarize` (`01-architecture.md` §5); core then orders the returned findings by `sort_rank`.

1. **Latency phase** (parallel): concurrency default 200; tcp ceiling 512, http ceiling 200. A value above the mode's ceiling is a typed option error (`OptionsInvalid`), not a clamp.
2. **Filter phase** (`mark_filtered`): a responder is marked filtered when **any** of these holds — `rtt_ms > max-rtt`; `min_rtt > 0` and `rtt_ms < min-rtt`; `loss_pct > max-loss`; `cfcolo` non-empty and the finding's colo not in it (case-insensitive). At the default `min-rtt` 0 the lower bound cannot fire. A finding with **no** colo never matches a `--cfcolo` filter and is therefore filtered by any non-empty list — through http mode that branch is unreachable for alive endpoints, since a try without a colo is a failed try. A `Dead` verdict has no RTT: no bound can classify it, it produces no finding row, and core counts it `dead = probed − alive`. A responder that breached a bound stays `alive`, keeps `status = ok`, and is marked `is_filtered() == true`; the download phase sees only `ok`, unfiltered findings.
3. **Download phase (opt-in, `--speed`)** (`measure_speeds`, sequential over the candidates in rank order):
   - **Candidates** (`speed_candidates`): exactly `min(speed_count, 10)` — the first `ok`, unfiltered findings by rank, `speed_count` being 1–10. Each candidate is measured once and its sample consumed in order (`apply_speed`).
   - **Request:** GET the `speed-url` (default `https://speed.cloudflare.com/__down?bytes=100000000` — Cloudflare's own speed test endpoint, replacing CFST's third-party redirector; must be `https://`, its hostname is the pinning host) through a fresh pinned client for that candidate, with `Connection: close`.
   - **Cap:** each candidate's download is capped at `speed-time` **plus a 1 s connect grace** (`SPEED_CONNECT_GRACE`), measured from the request start; the connect and the response head come out of that budget.
   - **Sampling:** received bytes are sampled **every 1 s** (`SPEED_SAMPLE`); a window's rate is its bytes ÷ elapsed ÷ 1,000,000. EWMA is `s ← 0.25·x + 0.75·s`, seeded with the first window (`ewma`), and the reported `speed_mb_per_s` is `s` — the smoothed rate, not the last sample. A download that ends inside its first second still scores its partial window: the bytes received since the last tick are pushed as a final window. 1 MB = 1,000,000 bytes.
   - **Byte budget:** `--speed-max-bytes` (1–512 MB, default 512) bounds **each candidate** — `download_rate` sets `truncated = true` and stops once that candidate's running `total` reaches the limit. `truncated` is set **only** on that condition: a download the server finishes, the time cap ends, or cancellation interrupts is not truncated.
   - **Origin-IP guard** (CFST's documented false positive): a candidate that cannot connect, answers non-2xx, is cancelled, or whose smoothed rate is below `0.01 MB/s` (`SPEED_FLOOR_MB_PER_S`) yields rate 0.0, which `apply_speed` turns into `status = "origin-suspect"`, `speed_mb_per_s = null`, `rank = None` — listed after every ranked row, still in the output. It passes TCP/TLS but serves no useful body. `download_rate` filters on the named constant and `apply_speed` on a second, hard-coded `0.01`; the two agree today but are not one definition.
   - **`speed-min`:** when > 0, `apply_speed` counts candidates whose rate meets the floor and stops assigning samples once `speed_count` of them do. It never measures more candidates because of the floor (see defect).
   - Cancellation is honoured between candidates and mid-download: `measure_speeds` stops at the next candidate, a download in flight returns `FAILED`, and `apply_speed` then runs out of samples — the candidates never measured keep `speed_mb_per_s = null` and their latency-only rank.

   **Known defect — the byte budget is per candidate, not per scan.** The design (and `01-architecture.md` §9's "≤ 512 MB per scan") is one scan-wide budget. The code checks `total >= options.speed_max_bytes` inside `download_rate`, per candidate; there is no scan-wide `remaining`, and the phase never stops on budget. Ten candidates can therefore transfer up to 10 × 512 MB. The budget also overshoots by up to one chunk: the read is bounded per `Response::chunk`, whose size cannot be fixed in advance without reqwest's `stream` feature.

   **Known defect — `speed-min` does not extend the search.** The design lets a floor scan "measure up to `min(|ok findings|, 10)` candidates, stopping early once `--speed-count` candidates meet the floor". In the code `speed_candidates` takes exactly `speed_count.min(10)` candidates and `apply_speed` consumes one sample per finding in order — so with `--speed-min > 0` and `--speed-count 3` exactly 3 candidates are measured, and none keeps searching past `speed_count` for ones that meet the floor. The floor's only effect is the early stop when the first candidates already meet it. The plan still reserves the design's worst case, though: with `speed_min > 0` the feasibility floor counts 10 streams regardless of `speed_count` (`streams = 10`), so `--speed --speed-min 5 --speed-count 3` needs the full 250 s (observed) even though at most three 10 s downloads can run. The design's "log event naming how many candidates were measured" does not exist either: `finalize` returns no log.

4. **Proxy detection — not implemented.** The design's CFST gotcha #2 check (warn when > 90% of latency results sit within 2 ms of each other and below 5 ms absolute, the signature of a local TUN-mode proxy falsifying latency) has no counterpart in the code. Nothing warns the user; the only guard is `--min-rtt`, which is off by default and which a user must set explicitly.

## 5. Options

All ranges and defaults are `OPTIONS_SPEC` and `CdnOptions::try_from_options` in `options.rs`. A wrong type or an out-of-range value is `ScanError::OptionsInvalid { key, reason }` (exit 1).

| Option | Type | Default | Notes |
| --- | --- | --- | --- |
| `mode` | enum | `tcp` | `tcp` / `http` |
| `port` | int | 443 | 1–65,535; http mode speaks TLS on this port |
| `attempts` | int | **4** (declared `Static(4)`) | The fixed try count per mode — 4 tcp / 1 http (CFST `PingTimes`) — not a retry budget; reported per finding; any other value → typed option error. Because the declared default is static, the CLI always injects 4, so http mode is refused unless `--attempts 1` is passed. Known defect — §3 |
| `v6` | bool | false | add the published v6 ranges to the plan |
| `v6-samples` | int | 16 | random addresses per published v6 CIDR, 1–65,535; ignored without `v6` |
| `all-ips` | bool | false | always refused, with the count, the ceiling and the remedy (§2.2) |
| `sample-per-subnet` | int | 1 | 1–256 addresses per IPv4 /24; 256 = the whole /24 |
| `concurrency` | int | 200 | 1–512; ceiling 512 tcp / 200 http |
| `timeout-per-probe` | ms | **1000** (declared `Static(1000)`) | **per-attempt** timeout, floor 200. The design's per-mode default is 1000 tcp / 2000 http, giving a 5 s / 3 s probe cap; because the declared default is static, the CLI always injects 1000, so http mode's cap is 1 + 1 × 1 = **2 s** unless `--timeout-per-probe 2000` is passed. Known defect — §3 |
| `max-rtt` / `min-rtt` | ms | 200 / 0 | filter bounds; `min-rtt` 0 = off — a floor above a healthy network's 5–20 ms nearest-PoP RTT would drop every finding and leave an empty table with `alive = filtered`, so a user who wants the floor sets `--min-rtt` explicitly |
| `max-loss` | % | 20 | filter, 0–100 |
| `cfcolo` | list<str> | — | http mode only; post-filter on the probe's recorded colo fact (§3.1) |
| `speed` | bool | false | enable the download phase |
| `speed-count` | int | 10 | 1–10 candidates measured |
| `speed-time` | s | 10 | per candidate, ≥ 1, plus the 1 s connect grace |
| `speed-min` | MB/s | 0 | early-stop floor, ≥ 0 |
| `speed-max-bytes` | MB | 512 | 1–512, per candidate (see the defect in §4) |
| `speed-url` | url | cf `__down` | must be `https://`; hostname is the pinning host |
| `scan-timeout` | s | 180 | wall-clock ceiling for the whole scan, **including the download phase** (Vision S3's 180 s bound); below the plan's feasibility floor → typed plan error naming the floor and, with `--speed`, the `--scan-timeout` that satisfies it |

`min-rtt`'s default is 0 rather than CFST's 40 ms floor because that floor emptied the default view on a healthy network.

**Invariants:**

- **Charged packets:** `charged_packet_count` = endpoints × (`attempts` + 1 warm-up + 0 noise) = **5 per endpoint in tcp, 2 in http**; ceiling 250,000 (`MAX_CHARGED_PACKETS`, `01-architecture.md` §9). At defaults: 5,956 × 5 = **29,780 packets** (tcp) / 5,956 × 2 = 11,912 (http). Above the ceiling the plan is `ScanError::InvalidPlan` naming the count, the per-endpoint cost and the ceiling.
- **Endpoint bound:** `plan_endpoints` ≤ 64,512 (`MAX_PLAN_ENDPOINTS`: 65,536 result-lane events minus the 1,024-event control/log allowance, `01-architecture.md` §3.1); above it, `InvalidPlan` names the count and the bound. tcp is packet-bound at ≤ 50,000 endpoints; http fits 125,000 packet-wise but the lane binds first. `--mode http --sample-per-subnet 11` (65,516 endpoints, 131,032 charged packets) is refused; `--sample-per-subnet 10` (59,560 endpoints) is accepted once its floor clears.
- **Concurrency** ≤ the mode ceiling (512 tcp / 200 http) → `OptionsInvalid` (exit 1) from option validation. Core's 4,096 is a runner-construction backstop returning `InvalidPlan` that this module never reaches (`01-architecture.md` §5).
- **`scan-timeout` ≥ the plan's feasibility floor, for the whole scan** (`build_plan`): `ceil(addresses / concurrency) × per_probe_timeout` for the latency phase, plus `streams × speed_time_s` when `--speed` is set, where `streams` = 10 if `speed_min > 0`, else `min(speed_count, 10)`. At defaults the latency term is ceil(5,956 / 200) = 30 waves × 5 s = **150 s**, inside 180 s, and the speed term is 10 × 10 s = 100 s — so a default `--speed` scan needs `--scan-timeout` ≥ **250**, and the 180 s default is rejected (observed: `scan timeout 180s is below the 250s floor (30 waves x 5000ms per probe plus 100s of speed sampling); use --scan-timeout 250`, exit 3). With `--v6` the 112 v6 targets make 6,068 addresses and 31 waves, a 155 s latency floor. The error always names the floor and the flag that satisfies it; the default is never raised implicitly, so a `--speed` scan that passes no ceiling fails loudly rather than being cut off mid-download. Note that the http-mode floor is computed from the 2 s `per_probe_timeout` the `Static` timeout produces (§3), not the designed 3 s.
- `cfcolo` without `mode = http` → typed option error ("colo pinning requires mode 'http'"). `speed-count` outside 1–10, `speed-max-bytes` outside 1–512 MB, `sample-per-subnet` outside 1–256, `v6-samples` below 1, a non-`https` `speed-url`, `attempts` other than the mode's fixed value, and `max-loss` outside 0–100 → typed option error.
- **Validation order is options → range → budget → identity** (`01-architecture.md` §3). cdn accepts no custom input, so the range check can only fail on a corrupted bundled snapshot, and it fails before any charged-packet arithmetic.

## 6. Output findings

Per-endpoint finding (`CdnFinding`, implements `01-architecture.md` §4 `ModuleFinding`). The module declares its result columns with `fn columns(&self) -> &[ColumnSpec]` (arch §5); the CLI table and CSV render exactly those columns in declared order, and each finding's `to_row()` emits exactly those keys — an inapplicable field is `CellValue::Null`. The keys are defined once and inherited by the table, CSV and JSON:

| Key | Header | Value |
| --- | --- | --- |
| `ip` | IP | the scanned address |
| `rtt_ms` | RTT (ms) | mean of `try_rtts_us` — the successful tries only |
| `loss_pct` | Loss (%) | `(tries_made − tries_succeeded) / tries_made × 100` — the field `--max-loss` filters on |
| `attempts` | Attempts | `tries_made` — 4 tcp / 1 http, fixed |
| `port` | Port | the probed port |
| `colo` | Colo | the probe's recorded colo fact; null when it recorded none — tcp mode always, http mode when a try failed the status or header policy (§3.1) |
| `speed_mb_per_s` | Speed (MB/s) | EWMA-smoothed rate; null unless `--speed` measured this endpoint, and null for an `origin-suspect` row |
| `truncated` | Truncated | `true` only when the byte budget ended this candidate's download; `false` when the time cap, EOF or cancellation did |
| `status` | Status | `ok` / `origin-suspect`; never encodes filtering |

- **Ranking** (`rank_for`). With a measured speed: `1_000_000_000 − min(speed × 1000, 999_000_000) + rtt_us` — faster sorts first and RTT breaks ties. Without one: `2_000_000_000 + rtt_us`. `status != "ok"` (`origin-suspect`) returns `None`: unranked, listed after every ranked row and never excluded from output (`01-architecture.md` §4). Only the **relative order** is contractual, not the numeric encoding: findings with a measured speed rank before those without one; among those with a speed the faster first; ties by ascending RTT. A filtered finding keeps its `ok` status and its rank.
- **Filtered rows:** an endpoint that responded always produces a finding; when it breached a bound it stays in the model with `is_filtered() == true` while `status` stays `ok`. Filtered findings are hidden from the default CLI table and CSV unless `--show-filtered` is on (`04-cli.md` §2); JSON always includes them (`04-cli.md` §3).
- **Dead endpoints:** a `Dead` verdict produces no finding row — `probed = alive + dead` exactly, `filtered ≤ alive`, `dead` is never serialized.
- **JSON** (`04-cli.md` §3 shape): `{module, started_at, wall_time, totals, findings}`, `module` = `cdn`, `totals` = `{probed, alive, filtered, cancelled}`; `cancelled` is true when the scan ended before its plan completed (a user cancel or budget exhaustion). A cancel during the download phase still yields one finding per `Alive` outcome, with the speed columns left null (`01-architecture.md` §3).

## 7. Tests

Hermetic, named as they exist: `t1_sampler_counts`, `t1_v6_sampling`, `t2_all_ips_rejected_with_remedy`, `t2_floor_and_options_errors`, `t2_endpoint_bound`, `t6_colo_extraction`, `t8_attempt_math`, `t7_speed_download_measures_rate`, `t7_speed_download_failure_marks_origin_suspect`, `t7_speed_byte_budget_marks_the_finding_truncated`, `t7_speed_download_ended_by_the_server_is_not_truncated`, `t7_speed_disabled_skips_download` (`tests/cdn_t.rs`), and the in-crate `t3_filter_marks`, `t7_ewma`, `t7_speed_floor_stops`. The `t7_speed_*` download tests run against a loopback fixture server through `CdnModule::measure_speeds`, which is public for exactly that reason: plan-time validation accepts only `https://` speed URLs, so a plain-HTTP fixture cannot reach the phase through `finalize`. The module declares no `#[ignore]` live test; the "live tcp scan under 180 s" check of the acceptance matrix has no test in the crate.

## 8. Non-goals (module)

- No custom CIDR/range input: the target set is Cloudflare's published CDN ranges only (Vision N3).
- No multi-CDN (Fastly/Akamai/CloudFront) header parsing (CFST supports it; cftool scopes to Cloudflare).
- No DNS-record automation, no third-party 优选 APIs (research §4 "deliberately not adopting").
- No `/cdn-cgi/trace` colo confirmation: the colo comes from `cf-ray` alone, never confirmed against a trace endpoint.
