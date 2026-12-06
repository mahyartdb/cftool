# Contributing

Bug reports, fixes and docs improvements are welcome. cftool is small on purpose, so the bar for a new feature is: does it belong in a Cloudflare endpoint scanner, and does it stay inside the [product's limits](#what-is-out-of-scope)?

- **Questions and usage help** — [Discussions](https://github.com/mahyartdb/cftool/discussions)
- **Bugs** — [open an issue](https://github.com/mahyartdb/cftool/issues/new?template=bug_report.yml)
- **Feature ideas** — [request one](https://github.com/mahyartdb/cftool/issues/new?template=feature_request.yml)
- **Security** — [report privately](https://github.com/mahyartdb/cftool/security/advisories/new); see [SECURITY.md](https://github.com/mahyartdb/cftool/blob/main/SECURITY.md)

Everyone is expected to follow the [code of conduct](https://github.com/mahyartdb/cftool/blob/main/CODE_OF_CONDUCT.md).

## What is out of scope

Requests in these areas will be closed:

- scanning networks other than Cloudflare's own published ranges;
- evading Cloudflare's rate limits, or automating mass registration;
- anything that makes cftool a general-purpose network scanner.

## What to know before you change code

The workspace is four layers with a strict direction of dependency:

```
cftool-core        engine: plans, runner, events, results, ranges, output
  ↑
cftool-warp        WARP scanner module
cftool-cdn         CDN scanner module
  ↑
cftool             CLI (binary + library)
cftool-gui         desktop app (Tauri)
```

- Core knows nothing about scanners or frontends.
- A module depends only on core. Modules never depend on each other.
- Frontends depend on core and the modules. Neither frontend formats results itself; both call core's writer, so a CSV from the CLI and one from the GUI are byte-identical.
- A module describes its options, commands, dialogs and result columns as data. Both frontends are built from those declarations, so a new option needs no frontend change.

A design that fits those rules is in the [`docs/specs/`](https://github.com/mahyartdb/cftool/tree/main/docs/specs) directory, which describes the product as shipped.

## Building from source

You need:

- **Rust 1.97 or newer** — the version in `Cargo.toml` is the floor.
- **Node 22** — the desktop app's frontend is built before its Rust crate compiles.
- **On Linux**, the web view libraries:

  ```sh
  sudo apt install -y --no-install-recommends libwebkit2gtk-4.1-dev libxdo-dev libayatana-appindicator3-dev librsvg2-dev
  ```

Build everything and run the tests:

```sh
cargo build --workspace
cargo nextest run --workspace --all-features --locked
cargo test --doc --workspace --all-features --locked
```

To build the frontend on its own:

```sh
npm ci --prefix crates/gui/ui
npm run build --prefix crates/gui/ui
```

## Before you open a pull request

Run the same checks CI runs. All of them must pass:

```sh
cargo fmt --all
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo nextest run --workspace --all-features --locked
cargo test --doc --workspace --all-features --locked
```

Also:

- A bug fix comes with a test that failed before the fix and passes after it.
- Do not weaken, skip or delete a test to get a green build.
- One logical change per pull request.
- Fill in the pull request template, including what you did **not** check.

The [release process](https://github.com/mahyartdb/cftool/blob/main/AGENTS.md) is automated. Do not create releases or tags by hand.

## Testing without a network

Several live tests contact Cloudflare and are marked `#[ignore]`; CI never runs them. To run them yourself you need a registered identity:

```sh
cargo test -p cftool-warp -- --ignored
cargo test -p cftool-cdn -- --ignored
```

A `mock` feature lets the CLI replay a script of canned probe results instead of scanning:

```sh
cargo run --features mock -- --json --mock script.json warp-scan
```

`script.json` is a list of targets and the verdict each should report:

```json
{ "targets": [
  { "ip": "162.159.192.1", "port": 2408, "verdict": "alive", "rtt_ms": 38 },
  { "ip": "188.114.96.3", "port": 2408, "verdict": "cookie" },
  { "ip": "188.114.97.9", "port": 500, "verdict": "dead" }
] }
```

`rtt_ms` is required for `alive` and omitted for the others. The script replaces the plan's targets after validation, so a scripted scan needs no identity and sends no packets.

## Improving the docs

The user guides live in `docs/*.md` and are published at [mahyartdb.github.io/cftool](https://mahyartdb.github.io/cftool/). The landing page is hand-written HTML in `docs/site/`.

A documentation fix that changes a claim about behaviour should cite the code that makes it true — a flag name, a default or a limit comes from the source, not from memory. If the docs and the code disagree, that is a bug: fix whichever is wrong and say which in your pull request.

## Style

- Match the code around yours: its naming, its comment density, its idioms.
- A comment earns its place by naming a failure mode, a non-obvious constraint or an ordering dependency. Do not narrate the next line.
- No new dependency without raising it first.
- Commit subjects are 50 characters or fewer, in the imperative: `Add identity save command`.
