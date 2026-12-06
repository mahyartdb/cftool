# Changelog

All notable changes to cftool are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

Every release before 1.0.0 is a pre-release: defaults, flags and output columns
can change between releases.

## [Unreleased]

Nothing yet.

## [0.1.0-beta.4] - 2026-12-05

This release ships the desktop app rebuilt on Tauri, plus three WARP features
that were on `main` but unreleased in beta.3.

### Added

- **Desktop app rebuilt on Tauri and Svelte 5.** The app is about a quarter of
  its previous size and starts much faster. Options are grouped by purpose,
  results carry the tier-2 columns, and a button on every WARP row exports a
  client config for that endpoint.
- **Port discovery is the WARP scanner's default.** Each address is tried on
  the four ports WARP endpoints answer most reliably, then on the other 50,
  stopping at the first answer. The default sample drops to 8 addresses per
  `/24` to fit the packet budget.
- **In-tunnel validation: `cftool warp-scan --validate`.** Brings up a real
  userspace WireGuard tunnel to the top endpoints, with no TUN driver and no
  administrator rights. Measures in-tunnel latency and loss, reads the exit
  data centre and country, and marks endpoints a middlebox tore down.
- **Config export: `cftool warp export`.** Renders a WireGuard, AmneziaWG or
  mihomo config for the stored identity on any endpoint. New options
  `--format`, `--mtu`, `--awg` and `--out`.
- **CDN download test now runs.** The six `--speed*` options existed in
  beta.3 but never downloaded anything. `cftool cdn-scan --speed` now measures
  the top addresses and fills the `Speed (MB/s)` and `Truncated` columns.
- `cftool warp identity save` stores an identity from its four keys, with no
  WGCF profile file.
- `--sweep-ports`, `--port`, `--validate-count`, `--tunnel-concurrency`,
  `--node`, `--country`, `--exclude-node` and `--exclude-country` for the WARP
  scanner.

### Changed

- WARP defaults: `--port-mode discovery` (was `pinned`), `--results 50`
  (was 8), `--max-rtt 2000` (was 400).
- `--max-rtt 400` emptied the table on slow networks, where every answering
  endpoint can be slower than 400 ms.

### Fixed

- Every numeric flag (`--concurrency`, `--port`, `--results`, …) crashed with
  a panic instead of parsing.
- `cftool warp identity import --file` never reached the module, so the only
  no-registration identity path always failed.
- Registration failed to parse Cloudflare's current response, which moved the
  endpoint from a string to an object. Both shapes are accepted now.

### Known limitations

- The CLI shows no progress during a scan.
- `--quiet` has no effect.
- Config files are not validated; unknown keys are silently ignored.
- The desktop app cannot export results as CSV or JSON.

## [0.1.0-beta.3] - 2026-11-24

### Fixed

- The Linux build failed: the desktop app's font stack needs fontconfig at
  build time.
- The release workflow now checks out the tag it is releasing, so re-running
  an older tag no longer fails on a version mismatch.
- The workflow's tag input is validated before it is used as a checkout ref.

## [0.1.0-beta.2] - 2026-11-23

Not released: the build failed before publishing. Its changes are in
beta.3.

## [0.1.0-beta.1] - 2026-11-20

First pre-release.

### Added

- `cftool warp-scan`: WARP endpoint scanner with real WireGuard handshakes,
  identity registration, and WGCF profile import.
- `cftool cdn-scan`: CDN edge IP scanner with TCP and HTTPS modes, latency and
  loss filters, and colo pinning.
- Table, JSON and CSV output, shared between the CLI and the desktop app.
- Release binaries for Windows x64, macOS Apple Silicon and Linux x64, with
  `SHA256SUMS` and build provenance.
