# cftool — warp-scan Module Spec

- Status: Shipped (0.1.0-beta.3)
- Date: 2026-12-05
- Depends on: `00-vision.md`, `01-architecture.md`
- Evidence base: `docs/research/scanner-landscape.md` §2.1–§2.5, §2.7, §4–§5 (source-verified claims carry the same file citations there)

## 1. Purpose

`warp-scan` probes Cloudflare WARP endpoint pools with real WireGuard Noise_IKpsk2 handshake initiations from a registered WARP identity, ranks live endpoints by measured handshake RTT, and — when `--validate` is on — brings up a real userspace tunnel to the top endpoints so filtered networks do not report endpoints that die after one handshake. The module also owns the WARP identity (register, import, store, show) and renders ready-to-import client configs for a chosen endpoint.

The naive-probe lesson is load-bearing: WARP servers silently drop initiation packets whose MAC1 does not match a registered key, and MAC1-only probes "always find 0 endpoints" (research §2.3). Every design below follows from that.

Units (`01-architecture.md` §3): an **address** is one plan unit, an **endpoint** is `(address, port)`, a **probe** is one endpoint's measurement (here: exactly one attempt), a **finding** is one alive endpoint.

## 2. Target model

### 2.1 Endpoint pools

`WARP_V4_POOLS` and `WARP_V6_POOLS` in `cftool_core::ranges` are the single source; `plan.rs` parses them at plan time. The module declares `RangePolicy::WarpEndpointPools`, so core validates every plan address against this list and nothing else.

| Pool | Size | Note |
| --- | --- | --- |
| `162.159.192.0/24`, `162.159.195.0/24` | 2 × 256 v4 | canonical (the registered endpoint is `engage.cloudflareclient.com:2408`, which resolves into this range) |
| `188.114.96.0/24` … `188.114.99.0/24` | 4 × 256 v4 | contiguous /22 |
| `8.6.112.0/24`, `8.34.70.0/24`, `8.34.146.0/24`, `8.35.211.0/24`, `8.39.125.0/24`, `8.39.204.0/24`, `8.39.214.0/24`, `8.47.69.0/24` | 8 × 256 v4 | newer 8.x pools, absent from the published CDN list |
| `2606:4700:d0::/48`, `2606:4700:d1::/48` | 2 /48 v6 | sampled only |

Totals: 14 IPv4 /24s = 3,584 addresses; `pool = classic` uses the first six (`CLASSIC_POOLS`), the warp-plus set.

### 2.2 Sampling

- **Per /24:** `sample-per-subnet` (1–256, default **8**) host addresses drawn by a full-period LCG (`Lcg`, `a = 77`, `c = 1`, modulus 256 — Hull-Dobell) seeded from `WALK_SEED`, a per-pool salt and the /24 base. The walk visits every host byte exactly once per period, so 256 enumerates the whole /24 and no address repeats. A custom CIDR wider than /24 is walked /24 by /24 (`sample_v4_cidr`); one narrower is filtered to its addresses.
- **Per /48 v6:** `enable-v6` adds `v6-samples` (1–65,535, default 256, floor 64 when v6 is on) random addresses per pool as prefix + random bytes from octet 6 onward, deduplicated against the whole plan (`append_v6_addresses`). A /48 holds 2^80 addresses; full enumeration is never attempted.- **Custom CIDR input** (`--cidr`, resolves `pool` to `custom`): IPv4 only. Each CIDR must parse, have prefix length ≥ 20, and be fully contained in `RangePolicy::WarpEndpointPools` (`parse_custom_cidrs`, checked in that order). `RangePolicy::PublishedCdn` is not accepted: only endpoint pools answer handshakes. Accepted: `188.114.96.0/22`, `162.159.192.0/24`. Rejected with `AllowlistViolation`: `104.16.0.0/13` (published CDN, not an endpoint pool), `188.114.96.0/21` and `/19` (wider than the widest contiguous run), `162.159.192.0/16`, and any IPv6 CIDR (`2606:4700:d0::/48`) — the message names that v6 endpoints come only from `WARP_V6_POOLS`. `pool = custom` with no `cidr` is `OptionsInvalid`.

**Known defect — `--enable-v6` is silently skipped on a host without IPv6.** `build_plan` calls `v6_available()` (a `TcpListener::bind("[::]:0")` probe) and simply omits the v6 addresses when it fails; no `Log` event and no error explains that the plan is IPv4-only. The `v6_samples >= 64` check still fires first, so an invalid option is reported, but a valid one on an IPv4-only host is a no-op.

## 3. Ports

| `port-mode` | Ports | Default |
| --- | --- | --- |
| `discovery` | primary four `2408, 500, 1701, 4500` first, then the other 50 of the 54-port list in a per-address shuffled order; stops at the first answer | ✓ |
| `pinned` | `2408` (`PINNED_PORT`) | |
| `standard` | `500, 1701, 2408, 4500` (`PORTS_STANDARD`) | |
| `full` | the canonical 54-port list (`PORTS_FULL`, research §2.2, verified against warp-plus `WarpPorts()`), per-address shuffled; stops at the first answer | |

The canonical list has **54 entries**; research §2.2's "55/56-port list" heading is a stale label. `PORTS_PRIMARY` = `[2408, 500, 1701, 4500]` — the ports WARP endpoints answer most reliably. `ports_discovery()` appends the 50 remaining ports of `PORTS_FULL` in list order; `address_ports` then shuffles the tail per address (LCG seeded from the address XOR `WALK_SEED`) so a filtered port does not serialise every address behind the same first timeout.

Two further options shape the port list:

- `port` (1–65,535) pins every address to one UDP port and overrides `port-mode`; `ports_per_address` is then 1.
- `sweep-ports` (`first` default / `open`): `first` sets `stop_on_first_answer`; `open` reports every answering port as its own row and turns the flag off.

`stop_on_first_answer` is true only when `port` is unset, the mode is `discovery` or `full`, and `sweep-ports` is `first`. `pinned` and `standard` always probe their whole list.

**Discovery is two target groups.** The runner expands `targets` in order and dispatches under a semaphore; `stop_on_first_answer` is consulted only before a probe is dispatched (`runner.rs`). With all 54 ports on one `ScanTarget`, the first wave puts every port of the first ~9 addresses in flight before any answer returns, leaving nothing to stop — measured, 6,046 of 6,048 endpoints answered. The plan therefore emits each address twice — once with `PORTS_PRIMARY`, once with the 50 extended ports — with **all primary groups before all extended groups** (`plan.rs`). The first wave is then the primary four of every address, and an address that answers one of them never reaches its extended ports. Measured with the fix: **992 probes and 2.4 s** for the same plan, a 6× reduction.

**"First answering port" is settled in `finalize`, not by the runner.** An address's primary ports are dispatched together, so several can answer before any is marked as the address's answer. With `sweep-ports first`, `keep_first_answer_per_address` keeps one port per address and marks every other port of that address `is_filtered() == true`; nothing is dropped, and the duplicates stay in the model and in JSON. **Known defect:** the comparison `finding.rank < findings[current].rank` is over `Option<u64>`, and Rust orders `None` below `Some(_)`, so a cookie finding (`rank = None`) counts as better than a timed one. The function's own comment says a cookie reply never beats a timed one; the code does the opposite, and no test mixes both on one address.

## 4. The probe (tier 1)

One probe = one WireGuard Noise_IKpsk2 initiation → response/cookie exchange against the registered identity's keys, using **boringtun 0.7.1**'s `noise` module (`probe.rs`).

**Construction.** `Tunn::new(static_private, peer_static_public, preshared_key, keepalive, index, rate_limiter)` is called per probe with `preshared_key = None`, `persistent_keepalive = None`, `rate_limiter = None` and `index = INDEX` (`1`). WARP carries no PSK, and a non-`None` PSK is a silent trap: the responder cannot derive the same key, every initiation fails to authenticate, and the probe sees silence or at most a cookie reply with no error to point at. Each probe builds its own ephemeral handshake state from the static identity keys; no cross-probe state is shared, so bounded concurrency cannot corrupt sessions.

**Datagrams.** Each probe binds `0.0.0.0:0`, `connect`s to the endpoint, and sends in order:

1. **Warm-up** — one 64-byte datagram whose first byte is `0x01`, priming NAT/conntrack and DPI with a WireGuard-shaped packet. Always sent, including under `--noise off`, and charged separately (`warmups_per_probe = 1`).
2. **Noise** — `noise_datagrams(preset)` 64-byte datagrams filled with `0x2a`. Sent only to mask the handshake from DPI (research §2.3, BPB-Warp-Scanner and warp-plus `initiateHandshake()`); exposed as a first-class option, not a hidden trick.
3. **Initiation** — the 148-byte type-1 message from `Tunn::format_handshake_initiation(dst, false)`. cftool does not hand-roll the bytes: boringtun owns the Noise construction, the TAI64N timestamp and MAC1 (keyed with `"mac1----"` + the peer's static public key, `LABEL_MAC1` in `handshake.rs`). `force_resend` is always `false` because exactly **one** initiation is sent per probe — a timed-out attempt is `Dead { reason: Timeout }` and is never re-sent, since a re-send would emit an uncounted datagram and break the charged-packet count. `Tunn::encapsulate()` is not the entry point: it emits an initiation only through its no-session fallback (it queues a payload and then calls the formatter), which would tie the send to a payload cftool does not have.

**Noise timing (`probe.rs`).** The delay between noise datagrams is derived from the plan's `probe_overhead` (the `ProbeBudget.overhead` the runner passes): each datagram is sent, then the probe sleeps `overhead_left / 8` clamped to ≥ 1 ms and ≤ `overhead_left`, decrementing `overhead_left`; once `overhead_left` is exhausted it sleeps a fixed 2 ms (`LIGHT_NOISE_DELAY`). The charged totals — `noise_overhead_ms`: `off` 0 ms, `light` 25 ms, `heavy` 7,500 ms — are what the plan and the feasibility floor use; they are the budget the delay draws from, not a per-datagram constant. The warm-up datagram carries no delay of its own.

| Preset | Datagrams | Charged overhead |
| --- | --- | --- |
| `off` | 0 | 0 ms |
| `light` (default) | 5 | 25 ms |
| `heavy` | 50 | 7,500 ms |

**Reply.** The probe reads up to 92 bytes under `budget.per_attempt_timeout` and hands them to `classify_response(bytes, our_wire_index)`:

- **Type 2 (`0x02`), exactly 92 bytes** (`RESPONSE_BUFFER_SIZE`): `Tunn::parse_incoming_packet` must yield `Packet::HandshakeResponse` whose `receiver_idx` (bytes 8..12 — the responder echoing **our** sender index) equals `our_wire_index`; the responder's own `sender_idx` (bytes 4..8) is not compared. Match → `Alive { rtt: Some(send→receive), detail: AliveDetail { kind: AliveKind::Type2Response, facts: {} } }`. Otherwise `Dead { reason: DeadReason::ParseFailure }`.
- **Type 3 (`0x03`), exactly 64 bytes**, parsing as `PacketCookieReply` → `Alive { rtt: None, detail: AliveDetail { kind: AliveKind::Cookie, facts: {} } }`: the endpoint is up and rate-limiting, unranked (§8).
- Anything else → `Dead { reason: DeadReason::ParseFailure }`.

**The boringtun index-shift trap.** The `index` passed to `Tunn::new` is not the wire value. boringtun's `Handshake::new` stores `global_idx` as `next_index`, and `inc_index` (`noise/handshake.rs`, boringtun 0.7.1) returns the value **after** incrementing its low byte: `(index & !0xff) | (idx8 + 1)`. The first initiation therefore carries `(INDEX << 8) + 1 = 257` for `INDEX = 1`, and cftool compares the response against exactly that, `derive_wire_index(INDEX) = (INDEX << 8) + 1` (`derive_wire_index`, pinned by `response_index_rule`). Comparing a response against the bare constructor argument (`1`) mismatches on every endpoint and classifies the whole scan `Dead { reason: DeadReason::ParseFailure }` with no error to point at.

**What a type-2 response proves — and does not.** `parse_incoming_packet` is parse-only: it reads the layout and performs no cryptographic check. The AEAD open lives in boringtun's `receive_handshake_response`, reachable only through `Tunn::decapsulate`, which this probe never drives — so the verdict must not be read as "the response decrypted". It does prove the responder's static key: the server decrypts the initiation's encrypted static only after validating MAC1 against that key, and answers with a type-2 rather than a cookie or silence only when that succeeded. A cookie reply proves only that the endpoint answered.

**Outcome.** `ProbeOutcome { target, verdict, attempts, started_at }` with `AttemptRecord { tries_made: 1, tries_succeeded: 0 | 1, try_rtts_us }` — the handshake RTT is recorded for a type-2 try, nothing for a cookie. Liveness is the verdict, never the try count. A probe cancelled mid-flight is `Dead { reason: DeadReason::Cancelled }` even if an earlier try had succeeded. Bind, `connect` or send failure is `Dead { reason: DeadReason::Unreachable }`; an undecodable identity key is `Dead { reason: DeadReason::Internal }`. warp has no `Filtered` verdict: filtering is the post-probe step in `finalize`, marked with `is_filtered()` (§8).

**Responder static key.** The WARP peer key is `config.peers[].public_key` from the registration response — server-issued and possibly rotating, so it is stored in `identity.json` (§5) and never compiled in. A value seen in older wgcf-generated profiles is a historical constant and must be re-verified against a live registration before use. A stale or wrong key yields silence or cookie replies only, never a type-2 response.

## 5. Identity bootstrap

Probes need a registered WARP identity: a Curve25519 keypair plus the registration Cloudflare's API returns when the official client registers.

**Storage.** `Identity { private_key, peer_public_key, endpoint, reserved }` in `identity.json` under `dirs::config_dir()/cftool` (0600 on unix; the user-profile ACL on Windows). Keys are standard, padded base64; `reserved` is the three decoded bytes of `config.client_id`. `#[serde(deny_unknown_fields)]`. The identity is the module's only credential and never enters options, output, or logs.

**Registration contract** (verified against ViRb3/wgcf master, 2026-11-16; TLS evidence in `docs/research/warp-registration-tls.md`):

| Item | Value |
| --- | --- |
| Method + path | `POST https://api.cloudflareclient.com/{API_VERSION}/reg`, `API_VERSION = "v0a5641"` |
| Headers | `User-Agent: 1.1.1.1/6.38.9-5641 (Android 16.0.0)` (`USER_AGENT`), `CF-Client-Version: a-6.38.9-5641` (`CLIENT_VERSION`), `Content-Type: application/json; charset=UTF-8`, `Connection: Keep-Alive`; cftool sets no `Accept` header itself, but reqwest's builder adds its default `Accept: */*` to every client |
| TLS profile | HTTP/1.1 only (`http1_only`), ALPN `http/1.1`, cipher suites exactly `TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384` and `TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384` (`make_client`: a rustls `ClientConfig` built on the ring provider with those two suites and `webpki_roots`, injected with `tls_backend_preconfigured`). TLS 1.2 as minimum **and** maximum comes from `with_safe_default_protocol_versions()`: that builder method returns TLS 1.2 and 1.3, and the two AES-256-GCM suites are TLS 1.2-only suites, so no 1.3 handshake can be negotiated. `make_client` also calls `tls_version_min` / `tls_version_max` (TLS 1.2), but with a preconfigured `ClientConfig` reqwest 0.13.5 ignores those builder fields — they are read only by its own `TlsBackend::Rustls` arm — so they are documentation, not enforcement |
| Body (JSON) | `fcm_token: ""`, `install_id: ""`, `key` (the public key, standard base64), `locale: "en_US"`, `model: "cftool"`, `tos` (RFC 3339 registration timestamp), `serial_number: ""`, `os_version: "16.0.0"`, `key_type: "curve25519"`, `tunnel_type: "wireguard"` — no other field (`RegisterBody`) |
| Response fields used | `config.peers[0].public_key` (responder static key), `config.peers[0].endpoint`, `config.client_id` (base64; its first three decoded bytes are `reserved`) |

- **One build constant.** The `build_constants!("5641")` macro derives `BUILD_NUMBER`, `API_VERSION`, `USER_AGENT` and `CLIENT_VERSION` from one literal, so a bump cannot leave them inconsistent. The values were re-verified against wgcf master on 2026-11-16; research §2.7's `v0a884`/`okhttp` pair is outdated and cited for the technique only.
- **The `endpoint` field has two shapes.** Cloudflare sent a plain `host:port` string until late 2026, when it became an object with per-family addresses, a `host:port` and a port list. Both decode through the untagged `RespEndpoint` enum (`HostPort(String)` | `Detailed { host }`) and `host` is the field read — the string form is kept so a server-side rollback cannot break registration (`registration.rs`, fixture captured live 2026-12-01 in `t6_registration_response_decodes_new_endpoint_shape`).
- **TLS profile — verified; whether it is *required* is not.** The profile the registration presents is known and fixed. Whether a stock Rust ClientHello is refused is **unverified**: wgcf's Go client used stock `crypto/tls` for years, and the September 2026 failures were **429**s whose cause was never isolated (`warp-registration-tls.md` §2). This spec therefore does not assert that a stock hello will be refused. The ClientHello-impersonating fallback (`wreq` 0.16.3 on BoringSSL, MSRV 1.98) is not shipped; the primary path clears the toolchain floor, and raising the floor for the fallback is a separate decision.
- **Status mapping — one pure function.** `registration_rejected(status, api_version) -> RegistrationRejected { status, api_version }` is the single error variant for a non-2xx registration, and `registration_hint(status)` selects the hint text from the status alone — no transport, clock or identity state — so tests call it directly. **404** → API version drift ("Cloudflare may have changed the API version; check the build constant"); **403** → "likely fingerprint/policy rejection (TLS profile); import a WGCF identity as a workaround"; **429** → "rate limited; try again later (no automatic retry)". The 403 reading is a **hypothesis**: it comes from wgcf 2.2.32's historical code comment ("Match app's TLS config or API will reject us with code 403 error 1020"), and no 403/`1020` was observed in 2026 — the rejection reproduced was a **429** (wgcf issue #626). The hint therefore says "likely"; a 429 is never evidence of a fingerprint mismatch (`warp-registration-tls.md` §6–§7).
- **No retries, no silent registration.** `register(force, cancel)` makes exactly one request per call; a transport failure is `ScanError::Network { target, cause }` (exit 4), and cancellation before or during the request is `ScanError::Cancelled`.
- **No identity, no scan — and the gate runs last.** With no registered identity, `build_plan` returns `ScanError::IdentityMissing` before any socket opens. Registration is always one explicit user action. The check order in `build_plan` is options → range (custom CIDRs) → addresses and ports → core's `validate_plan` → the feasibility floor → identity, matching `01-architecture.md` §3's contract: `cftool warp-scan --cidr 192.0.2.0/31` fails on the allowlist even on a machine that has never registered (observed: `allowlist violation: custom CIDR '192.0.2.0/31' is outside the WARP endpoint pools…`, exit 3), and a plan that breaches the packet ceiling or the floor reports `InvalidPlan` whatever the identity state.
- **Mock identity.** The scripted identity is warp's, not core's: the module's `mock` cargo feature swaps `load_identity()` for `scripted_identity()` (fixed keys, endpoint `162.159.192.1:2408`, `reserved [0, 0, 0]`) in `build_plan`, `probe()` and `validate()`, and `identity register` for `register_mock()`. The identity gate is satisfied under `--mock` with no network, so the tests that need a registered identity run hermetically.
- **Ethical note.** This is the same registration the official client performs, with a legitimately generated keypair — the same packets the official app sends, to endpoints Cloudflare publishes for client use. No automation beyond one registration per user action.

### 5.1 Declared commands and the identity dialog

The module declares five subcommands (`SUBCOMMANDS`) and one dialog. Both frontends dispatch on the declared name alone through `run_command` (`01-architecture.md` §5); neither frontend names a command or a field.

| Command | Declared args | What it does |
| --- | --- | --- |
| `identity register` | `force` (bool, default false) | `register(force, cancel)`: returns the stored identity when one exists and `force` is false (no network); otherwise one registration request, then `store_identity` |
| `identity import` | `file` (text) | `import_wgcf_file`: parse a WGCF-format config, store only if parsing succeeds, no network |
| `identity save` | the dialog's four fields | `store_from_fields(private_key, peer_public_key, endpoint, reserved)` — validate as entered, then store; no WGCF file |
| `identity show` | none | loads the identity and prints nothing (see defect) |
| `export` | `endpoint` (text), `format` (enum `wg`/`awg`/`mihomo`), `awg` (bool), `mtu` (576–1,500), `out` (text) | renders a client config (§7) |

`IDENTITY_DIALOG` is `DialogSpec { id: "identity", title: "WARP identity", fields: [private_key (Secret), peer_public_key, endpoint, reserved], confirm_command: "identity save" }`. `ACTIONS` declares `Identity…` (`OpenDialog { dialog: "identity" }`) and `Register identity` (`RunCommand { command: "identity register" }`).

**WGCF import** (`parse_wgcf`): case-insensitive `PrivateKey`, `PublicKey`, `Endpoint`, `Reserved` keys; section headers, blank lines and `#`/`;` comments ignored; every other key skipped. Keys must decode to 32 bytes; `Endpoint` must contain `:`; `Reserved` is three comma-separated decimal bytes, three-byte base64, or three literal bytes. Errors are `WarpError::Import { field, reason }` naming the field. This is the recovery path when registration is refused (429, `1020`, API drift): an identity generated elsewhere still scans.

**Known defect — `identity show` prints nothing.** `run_command("identity show")` calls `load_identity()?` and returns `Ok(())` without printing (`lib.rs`). The command's declared description ("Show the stored identity (private key masked)") and the `identity.rs` module comment ("`identity show` masks the private key at the CLI boundary") describe an intention that is not implemented: the only observable effect is `IdentityMissing` (exit 3) when no identity is stored. Nothing masks or prints the key anywhere, so no key leaks either — the command is simply inert.

## 6. Options

All ranges and defaults are `OPTIONS_SPEC` and `WarpOptions::try_from_options` in `options.rs`. A wrong type or an out-of-range value is `ScanError::OptionsInvalid { key, reason }` (exit 1).

| Option | Type | Default | Notes |
| --- | --- | --- | --- |
| `pool` | enum | `default` | `default` (all §2.1 rows) / `classic` (the six warp-plus v4 /24s) / `custom` |
| `cidr` | list<cidr> | — | `custom` only; IPv4, ≥ /20, inside the endpoint pools (§2.2). A non-empty list resolves `pool` to `custom` |
| `sample-per-subnet` | int | 8 | 1–256; 256 = the whole /24 |
| `v6-samples` | int | 256 | per /48, 1–65,535; floor 64 when `enable-v6` is set (`InvalidPlan` below that) |
| `enable-v6` | bool | false | adds 2 × `v6-samples` addresses; see the defect in §2.2 |
| `port-mode` | enum | `discovery` | `discovery` / `pinned` (1 port) / `standard` (4) / `full` (54); §3 |
| `port` | int | — | 1–65,535; pins every address to one port, overrides `port-mode` |
| `sweep-ports` | enum | `first` | `first` keeps the fastest answering port per address; `open` reports every answering port and turns `stop_on_first_answer` off |
| `timeout-per-probe` | ms | 1500 | handshake wait per attempt (`per_attempt_timeout`); 200–5,000 |
| `concurrency` | int | 512 | UDP probes in flight, 1–4,096 (`01-architecture.md` §9) |
| `max-rtt` | ms | 2000 | finding filter (warp-plus `MaxDesirableRTT`): slower RTT-ranked findings are marked filtered; ≥ 1, no upper bound |
| `results` | int | 50 | visible rows retained, best first by `sort_rank` (warp-plus `IPQueueSize`); ≥ 1, no upper bound |
| `validate` | bool | false | tier 2 on the top findings (§9) |
| `validate-count` | int | 10 | how many of the top endpoints tier 2 measures, 1–50 |
| `tunnel-concurrency` | int | 10 | concurrent tier-2 tunnels, 1–64 |
| `node` | list<str> | — | keep only these colos (IATA, case-insensitive); empty keeps all |
| `country` | list<str> | — | keep only these exit countries (ISO, case-insensitive); empty keeps all |
| `exclude-node` | list<str> | — | drop these colos; empty drops none |
| `exclude-country` | list<str> | — | drop these exit countries; empty drops none |
| `noise` | enum | `light` | `off`/`light`/`heavy` (§4) |
| `scan-timeout` | s | 90 | wall-clock ceiling; ≥ 1 |

`results` is **50** (the spec once said 8): discovery finds hundreds of alive endpoints, and 8 hid 99% of them behind "Show filtered". `max-rtt` is **2000 ms** (was 400): on a slow network every answering endpoint can be slower than 400 ms — measured, 1,422–1,487 ms for all 12 that answered — and the old default then produced an empty table. A user on a healthy network can lower it to rank a tight field.

### 6.1 Default plan and invariants

**Default plan.** With all defaults and `enable-v6` off: 14 × 8 = **112 addresses**; discovery gives 112 × 54 = **6,048 endpoints**; `charged_packet_count` = 6,048 × (1 + 1 + 5) = **42,336 packets** at `light`; the floor is ceil(112 / 512) = 1 wave × 54 ports × 1,525 ms ≈ **83 s**, inside the 90 s default. Enabling IPv6 adds 2 × 256 = 512 addresses → 624 addresses / 33,696 endpoints / 235,872 charged packets, and the floor rises to 2 waves × 54 × 1.525 s ≈ **165 s**, above the 90 s default — so `--enable-v6` needs a raised `--scan-timeout`.

**Worked non-default plan.** `--port-mode pinned --sample-per-subnet 256` restores the old exhaustive scan: 14 × 256 = **3,584 addresses** on one port → 3,584 endpoints, 3,584 × (1 + 1 + 5) = **25,088 packets** at `light`, and a floor of ceil(3,584 / 512) = 7 waves × 1 port × 1.525 s ≈ **10.7 s**. (The plan error names 11 s.) Discovery at 256 per /24 is infeasible — 3,584 × 54 × 7 is far above the ceiling — which is why the default sample is 8; `sample-per-subnet 256` is the way to scan exhaustively with `pinned` or `standard`.

**Invariants** (validated at plan time; violation = `ScanError::InvalidPlan`, nothing probed):

- `charged_packet_count` = endpoints × (`attempts_per_probe` + `warmups_per_probe` + `noise_datagrams_per_probe`) — one field, one formula (`01-architecture.md` §5). warp makes 1 attempt, charges 1 warm-up, and the noise term is 0 / 5 / 50, so a probe costs 2 / 7 / 52 packets. The count is a worst case: it charges every port of every address, and fewer packets are sent wherever `stop_on_first_answer` truncates an address's port sequence. The field is carried in the plan, never recomputed by consumers.
- `charged_packet_count` ≤ 250,000 packets per scan (`MAX_CHARGED_PACKETS`, `01-architecture.md` §9) and `plan_endpoints` ≤ 64,512 (`MAX_PLAN_ENDPOINTS`: 65,536 result-lane events minus the 1,024-event control/log allowance, `01-architecture.md` §3.1) — both enforced by core's `validate_plan`, in that order after the range check. Observed rejections: `full` over every /24 (`--sample-per-subnet 256`) is 193,536 endpoints and is refused by the endpoint bound ("plan endpoint count 193536 exceeds the plan-time bound 64512"); `--sample-per-subnet 100 --port-mode full --noise off --scan-timeout 300` is 75,600 endpoints, 151,200 charged packets and a 243 s floor — inside every other bound — and is refused by the same message naming 75600. The lane bound is why `ResultLaneOverflow` stays the runtime backstop only.
- `scan-timeout` ≥ ceil(`addresses` / `concurrency`) × `ports-per-address` × `per_probe_timeout`, where `per_probe_timeout` = `probe_overhead` + 1 × `timeout-per-probe` (`01-architecture.md` §5): `off` 1.5 s, `light` ≈ 1.525 s, `heavy` 9 s. Concurrency is measured in endpoints (a permit per in-flight endpoint), so one address's ports are not serialised behind one permit; the floor is per address as a conservative upper bound. Observed: the default plan needs at least 83 s ("warp plan needs at least 83s scan_timeout: ceil(112 addresses / 512) = 1 waves * 54 ports * 1525ms per probe"); `pinned` at 256 per /24 needs 11 s; `heavy` on that plan needs 63 s; the error always names the waves, ports, per-probe milliseconds and the minimum, and nothing is clamped.
- `concurrency` ∈ 1..=4,096, owned by the module's option validation (`OptionsInvalid`, exit 1); core's 4,096 is a runner-construction backstop returning `InvalidPlan` (exit 3) that a correctly declared module never reaches (`01-architecture.md` §5, §9).
- `v6-samples` ≥ 64 when `enable-v6` (`InvalidPlan`: "enable_v6 requires v6_samples >= 64 (got 32)").
- `noise = heavy` charges up to 50 datagrams **and** 7.5 s of delay per probe — one preset, two costs, so the packet charge and the floor agree: `pinned`/`heavy` at 256 per /24 is 7 × 9 s = 63 s and 186,368 packets, inside both ceilings; `standard`/`heavy` would need 252 s and 745,472 packets and is rejected on both.

### 6.2 Timing

Defaults (6,048 endpoints, 512 concurrency, `per_probe_timeout` ≈ 1.525 s): the worst case is bounded by ≈ 83 s (1 address-wave × 54 ports × the 1.525 s per-probe cap); the typical case is far lower, since a probe that answers quickly never consumes its full cap and discovery stops an address at its first answer. The 90 s `scan-timeout` remains the hard ceiling.

**Known defect — no live progress in the CLI.** The CLI prints nothing between start and the final table (`main.rs` drains the result lane only after the run finishes and renders no status line). The rolling top-5 and completed/alive status line described in `04-cli.md` §3 are not implemented there.

## 7. Config export

`cftool warp export --endpoint ip:port [--format wg|awg|mihomo] [--mtu N] [--awg] [--out FILE]` renders a ready-to-import client config for the stored identity (`export.rs`). `endpoint` is required and must parse as a `SocketAddr`; `format` defaults to `wg` (`resolved_default`); `mtu` defaults to 1280; `out` writes a file, otherwise the config goes to stdout.

| Format | Output |
| --- | --- |
| `wg` | wgcf's `profileTemplate` verbatim: `[Interface]` `PrivateKey`, `Address = 172.16.0.2/32, 2606:4700:110:8d87:b0ba:4148:5a61:4873/128`, `DNS`, `MTU`; `[Peer]` `PublicKey`, `AllowedIPs = 0.0.0.0/0, ::/0`, `Endpoint`, `PersistentKeepalive = 25` |
| `awg` | the same `.conf` with AmneziaWG keys after `MTU`: `Jc = 6`, `Jmin = 10`, `Jmax = 50`, `S1`–`S4 = 0`, `H1`–`H4 = 1..4`, `I1` = a DNS-query signature for icloud.com (`AwgParams::DEFAULT`, warpscout's defaults; `I2`–`I5` empty and omitted) |
| `mihomo` | one `proxies:` entry (`type: wireguard`, `private-key`, `ip`, `ipv6`, `peers:` with `server`, `port`, `public-key`, `allowed-ips`, `reserved`, `persistent-keepalive`; `mtu`, `udp: true`, `remote-dns-resolve: true`, `dns`) in mihomo's WireGuard shape; `--awg` adds an `amnezia-wg-option:` block and renames the entry `AWG WARP` |

- `Address`/`ip`/`ipv6` use WARP's fixed `172.16.0.2` and a fallback v6 address because `Identity` stores only key material, not the per-device addresses the registration response carries — the same fallback warpscout keeps.
- `reserved` appears only in the mihomo entry: a wg-quick `.conf` has no key for WARP's three client-id bytes.
- **usque is deliberately absent.** Its `config.json` describes a MASQUE device (an ECDSA private key, `endpoint_pub_key`, `id`, `access_token`), none of which a WireGuard `Identity` carries, so no honest usque config can be rendered from one; `ConfigFormat::parse` rejects `"usque"`.
- **AmneziaWG is export-only.** `export --format awg` writes a valid AmneziaWG config, and the scanner does **not** probe with AmneziaWG obfuscation; the noise presets (§4) are the only on-wire masking the probe performs. There is no junk-parameter (`find-junk`) search.

## 8. Output findings

Per-endpoint finding (`WarpFinding`, implements `01-architecture.md` §4 `ModuleFinding`). The module declares its result columns with `fn columns(&self) -> &[ColumnSpec]` (arch §5); the CLI table and CSV render exactly those columns in declared order, and each finding's `to_row()` emits exactly those keys — there is no auxiliary map, and an inapplicable field is `CellValue::Null`. The keys are defined once and inherited by the table, CSV and JSON:

| Key | Header | Value |
| --- | --- | --- |
| `endpoint` | Endpoint | `address:port`, one row per alive endpoint |
| `rtt_ms` | RTT (ms) | handshake RTT from a type-2 response; null for a cookie finding |
| `tun_rtt_ms` | Tunnel RTT (ms) | tier-2 mean in-tunnel RTT to `1.1.1.1`; null without tier 2 or when no echo answered |
| `loss_pct` | Loss % | tier-2 share of the echo burst lost; null without tier 2 |
| `status` | Status | `alive` / `cookie` / `torn-down` |
| `colo` | Colo | tier-2 exit colo (IATA); null without tier 2 or when the trace fetch failed |
| `exit_country` | Exit country | tier-2 exit country (ISO, `loc`); null likewise |
| `node_location` | Node location | empty string with tier 2, null without: `/cdn-cgi/trace` has no location field, so the value is left empty rather than guessed |
| `noise_preset` | Noise preset | `off` / `light` / `heavy` |

**Pipeline in `finalize`** (`finding.rs`): `collect_findings` builds one `WarpFinding` per `Alive` outcome (`AliveKind::Type2Response` → `status "alive"`, `rank = rtt_us`; `AliveKind::Cookie` → `status "cookie"`, `rank = None`); `tunnel::validate` runs when `validate` is set (§9); `apply_limits` then applies, in order, the first-answer rule, the colo/country filters, the `max-rtt` bound and the `results` cut; `order_findings` sorts ranked findings by `(rank, index)` and lists unranked ones after.

- **Ranking.** `sort_rank` is the stored rank, a `u64`. A type-2 finding ranks by handshake RTT (`rtt_us`); a `torn-down` finding is demoted by a flag bit, `rank | TORN_DOWN_BIT` where `TORN_DOWN_BIT = 1 << 32`, so every torn-down endpoint sorts after every healthy one regardless of RTT while its own RTT still orders the torn-down ones among themselves. A cookie finding returns `None`: unranked, listed after every ranked finding, never dropped (`01-architecture.md` §4).
- **`results` counts only rows a user sees.** The top-N cut skips rows already filtered — by the first-answer rule or an RTT bound — so they do not spend a slot. Without this, one fast address's duplicates crowd the table: measured, 2 rows shown instead of 50. An unranked cookie finding never occupies a slot either.
- **Colo/country filters mark, never drop.** `passes_filters` compares the finding's `colo` and `exit_country` case-insensitively against `node`, `country`, `exclude-node` and `exclude-country`. A finding with no colo (tier 2 off, or the trace fetch failed) passes an empty or absent filter and fails any non-empty include list.
- **Drops are marked by `is_filtered()`, not by a status string.** The first-answer rule, the filters, the `max-rtt` bound and the top-N cut all set `filtered = true` and keep the finding; `status` carries only `alive` / `cookie` / `torn-down` and never encodes filtering.
- **One finding per alive endpoint.** An address that answers on two ports yields two findings; `alive` counts endpoints, so `alive` equals the number of findings. A `Dead` outcome — including one cancelled mid-flight — produces no row: `probed` counts endpoints attempted, `dead = probed − alive` is never serialized, and `filtered ⊆ alive`. `totals.filtered` is the number of findings marked `is_filtered()` — the first-answer rule, the `max-rtt` bound and the top-N cut apply to ranked findings only, so an unranked cookie finding is counted there only when a colo/country filter marks it.
- CSV header/row per arch §4 (headers come from `columns()` in declared order); JSON serializes the same row, so tier-2 fields are `null` when tier 2 is off.

## 9. Tier 2: in-tunnel validation

Handshake-alive ≠ usable on filtered networks (warpscout's core lesson; UMBRA v3.8: "a TCP connect was never proof of an endpoint"). Tier 2 runs inside `finalize`, after tier-1 ranking and before `apply_limits`, on the top `validate_count` ranked, unfiltered findings, at most `tunnel_concurrency` tunnels at once (`tunnel::validate`, `tunnel.rs`). It is **OFF by default** and enabled by `--validate`. It never fails the scan: an unloadable identity leaves the findings untouched, and every failure lands in a report field rather than an error.

**No TUN driver and no elevation.** `boringtun::noise::Tunn` is a pure state machine, so one task owns a UDP socket, the `Tunn` and the IP demux (`TunnelTransport`, `socket_loop`); callers reach it over an mpsc channel (`Command::Send`, `Listen`, `ListenEcho`). There is no TUN interface to create or remove, no administrator rights, and no skip path — tier 2 runs everywhere, including the GUI.

**Wire format, verified live.** WARP carries its client id in the three `reserved` bytes of WireGuard's little-endian u32 message type. boringtun already emits `[type, 0, 0, 0, …]`, so `add_reserved` overwrites bytes 1..4 **in place** and the packet keeps its length. Inserting the id after the type byte instead shifts every field, produces a 151-byte initiation, and the server silently drops it. Inbound datagrams have their reserved bytes **zeroed** (`strip_reserved`) — not stripped, which would shorten a fixed-size handshake reply below the length boringtun requires — before `decapsulate`, which checks that they are zero.

**Bring-up.** `TunnelTransport::open` binds a UDP socket, spawns `socket_loop`, and completes a handshake under `timeout_per_probe`; an initiation that gets no response is retried once with `force_resend`, because the first is still "in progress" from boringtun's point of view and a plain call would return `Done` without writing anything.

**Measurement** (`TunnelProbe::measure`, under a whole-pass cap of `MEASURE_CAP` = **40 s** — the echo burst takes about a second and the TLS exchange through a lossy tunnel costs a round trip per retransmission):

1. **Echo burst:** `ECHO_BURST` = 10 ICMP echo requests to `1.1.1.1` (`ECHO_TARGET`) from `172.16.0.2` (`INNER_SRC`), fired `ECHO_GAP` = 100 ms apart and collected afterwards — each `ping` registers a listener keyed by sequence number and is awaited only after the burst, because a blocking wait per echo would cost the full `IO_WAIT` (3 s) for every lost echo. Replies are matched by sequence number (`route_ipv4`), so a late reply is never credited to a later echo. `tun_rtt_us` is the mean of the answered echoes; `loss_pct` is the lost share of the burst.
2. **Teardown check:** `torn_down(results)` is true when the burst ends in ≥ 3 consecutive losses (`TEARDOWN_RUN`) — a DPI kill stops the flow outright, so the tail goes silent; losses before a late answer are a flaky tunnel, not a kill. A torn-down finding gets `status = "torn-down"` and `rank | TORN_DOWN_BIT`.
3. **Meta fetch** (`meta.rs`, skipped when torn down): reads `GET https://speed.cloudflare.com/cdn-cgi/trace` over a hand-built in-tunnel TCP stack — `TunnelTcp` does the three-way handshake, in-order delivery with a reorder buffer and FIN — carrying rustls (`StreamOwned`, `http/1.1` ALPN, a plain browser `User-Agent` without which the endpoint answers 403). `speed.cloudflare.com` is resolved on the host (the tunnel carries packets, not DNS) and reached through the tunnel's own exit. **`/cdn-cgi/trace`, not `/meta`:** `speed.cloudflare.com/meta` now answers 403 to every client (verified from the host and not only through the tunnel), and `/cdn-cgi/trace` is the supported endpoint carrying the same `colo` and `loc`. `parse_trace` requires status 200 and reads `colo` and `loc`; it has no city or region, so `node_location` is left **empty** (`""`, rendered as an empty cell).

`apply_report` folds the report into the finding. **Known defect:** it sets `loss_pct = Some(report.loss_pct)` unconditionally, so a report that failed (handshake failure, cancelled, timed out — a `TunnelReport::default()` with `loss_pct = 0.0`) leaves `tun_rtt_ms`, `colo`, `exit_country` and `node_location` null but reports `loss_pct = 0`, which reads as a clean tunnel that never carried a packet.

**Teardown.** `TunnelTransport`'s `Drop` aborts the one socket task, so teardown is immediate and cancellation-aware: the validate loop `select!`s the token against each probe and the tunnel task exits on `cancel.cancelled()`. There is no `teardown-timeout` log line because there is no interface to remove and nothing to time out.

**Live tests.** Two `#[ignore]` tests hit Cloudflare and need a registered identity on disk: `live_handshake_against_engage_endpoint` (`probe.rs`, tier 1: `162.159.192.1:2408`, 3 s timeout, asserts only that the outcome `is_alive()`) and `live_tier2_against_engage_endpoint` (`tunnel.rs`, tier 2: the same endpoint, asserts a tunnel that comes up answers at least one echo). The endpoint flaps — a handshake timeout is a network result, not a test failure. Neither was run while this document was written. Note that the tier-1 test is weaker than the index rule deserves: a cookie reply is also `Alive`, so it does not by itself prove a type-2 response; `response_index_rule` is the hermetic test that pins the receiver-index check.

## 10. Non-goals (module)

- No MASQUE/TCP-443 fallback probes (research §4 flags this as needed where UDP is fully dropped). MASQUE is not a transport choice on the WireGuard identity, and **the `transport` option does not exist** — an option accepted and silently behaving as WireGuard would be a false claim in the UI. See the future-work note below.
- No AmneziaWG junk-parameter search; AWG is export-only (§7).
- No usque config format (§7).

### 10.1 Future work: where MASQUE would start

MASQUE needs an ECDSA P-256 key enrolled through a different registration API, its own address pools and ports, a CONNECT-IP client over QUIC, and a patched `h3` that accepts Cloudflare's `cf-connect-ip` protocol name and the deprecated `0x276` datagram setting. None of that ships. So the work is not rediscovered:

- `h3` 0.0.8's `:protocol` pseudo-header is a closed enum (`src/ext.rs`): only `webtransport` and `connect-udp`, with `ProtocolInner` private and the values hard-coded in both `as_str` and `FromStr`. Cloudflare's `cf-connect-ip` cannot be sent through the published crate; it takes a vendored copy under a `[patch.crates-io]` entry with one `ConnectIp` variant added in that file.
- `SettingId::H3_DATAGRAM = 0x33` is hard-coded in `is_supported()` (`src/proto/frame.rs`), and Cloudflare wants `0x276`: a second edit to the same vendored copy.
- `quinn 0.11.12` is already in `Cargo.lock` through `reqwest` for other targets; `h3 0.0.8` and `h3-quinn 0.0.10` are the crates to add.
- A vendored `h3` under a path dependency is held to the workspace's `-D warnings` gate where a registry crate is not, so its manifest needs a `[lints]` table allowing upstream's own lints.

## 11. Tests

Hermetic: `t1_lcg_full_period`, `t2_custom_cidr_rules`, `t2_order_range_before_budget`, `t3_default_plan_invariants`, `t3_discovery_dispatches_every_primary_port_before_any_extended_one`, `t3_pinned_plan_is_single_port`, `t3_port_pin_overrides_port_mode`, `t3_sweep_open_keeps_probing_after_an_answer`, `t3_full_default_rejected`, `t3_result_lane_bound`, `t6_registration_status_mapping`, `t6_registration_response_decodes_new_endpoint_shape`, `t9_wgcf_parse`, `t9_key_helpers`, `t9_dialog_confirm_command_matches_its_fields`, `t9_register_is_a_declared_action`, `t9_store_from_fields_rejects_bad_input` (`tests/warp_t.rs`); the in-crate `response_index_rule`, the `t8_*` finalize tests (`t8_rank_order`, `t8_filters_mark_not_drop`, `t8_torn_down_sorts_after_every_healthy_endpoint`, `t8_first_answer_keeps_one_port_per_address`, `t8_open_sweep_keeps_every_answering_port`, `t8_results_counts_only_rows_a_user_sees`, `t8_node_and_country_filters`, `t8_row_carries_tier_2_columns`), the `export.rs` and `meta.rs` tests, and the `tunnel.rs` framing/demux tests. Live (`#[ignore]`, §9): the two tests above.
