# cftool

[![CI](https://github.com/mahyartdb/cftool/actions/workflows/ci.yml/badge.svg)](https://github.com/mahyartdb/cftool/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/mahyartdb/cftool?include_prereleases)](https://github.com/mahyartdb/cftool/releases)
[![crates.io](https://img.shields.io/crates/v/cftool)](https://crates.io/crates/cftool)
[![License: MIT](https://img.shields.io/crates/l/cftool)](LICENSE)
[![MSRV](https://img.shields.io/crates/msrv/cftool)](https://github.com/mahyartdb/cftool/blob/main/Cargo.toml)

**cftool finds the fastest Cloudflare WARP endpoint, or CDN edge IP, for the network you are on right now.**

It scans Cloudflare's own ranges with real handshakes — not pings — ranks what answers, proves the winners with a live tunnel, and writes a config your VPN client can import. It comes as a command-line tool and a desktop app for Windows, macOS and Linux.

[Documentation](https://mahyartdb.github.io/cftool/) · [Download](https://github.com/mahyartdb/cftool/releases/latest) · [CLI reference](https://mahyartdb.github.io/cftool/docs/cli/)

> cftool is pre-release software (0.1.0-beta). It is a community project and is not affiliated with Cloudflare.

![The cftool desktop app after a WARP scan](docs/site/img/gui-warp.png)

## Why

Cloudflare's nearest endpoint is often not its fastest for you — and on some networks, most endpoints barely answer at all. The tools that solve this are each standalone, each with its own engine and interface.

cftool gathers the techniques in one place: one probe engine, two scanners, two frontends, one result format.

## What it does

| | |
| --- | --- |
| **WARP scanner** | Sends a real WireGuard handshake to each endpoint in Cloudflare's WARP pools and ranks the ones that answer. With `--validate`, opens a real tunnel to the best ones and checks that traffic flows. |
| **CDN scanner** | Times a TCP connect or HTTPS request to Cloudflare's published edge IPs, and can download-test the fastest. |
| **Config export** | Turns any WARP result into a WireGuard, AmneziaWG or mihomo config with your identity already in it. |
| **CLI and GUI** | The same core behind a scriptable CLI (JSON, CSV, exit codes) and a native desktop app. |

## Install

Download the archive for your operating system from the [latest release](https://github.com/mahyartdb/cftool/releases/latest). Each one holds both `cftool` and `cftool-gui`. Verify it against the release's `SHA256SUMS`.

Or build the CLI from source — it needs [Rust](https://rustup.rs) 1.97 or newer:

```sh
cargo install --locked cftool
```

## Quick start

```sh
# Register a WARP identity (one request to Cloudflare's registration API)
cftool warp identity register

# Scan and rank the endpoints
cftool warp-scan

# Prove the best ones carry traffic
cftool warp-scan --validate

# Write a config for the endpoint you want
cftool warp export --endpoint 162.159.192.9:2408 --format wg --out warp.conf
```

The CDN scanner needs no identity:

```sh
cftool cdn-scan --max-rtt 150 --csv results.csv
```

## How it works

A WARP endpoint ignores any handshake that is not signed by a registered key, so a ping tells you nothing. cftool registers an identity and performs a real handshake with every endpoint, which is why its results are endpoints that will actually accept a connection.

Handshake-alive is not the same as usable: some networks let a handshake through and then drop the data. `--validate` brings up a real userspace tunnel — no driver, no administrator rights — and sends traffic through it.

Every plan is checked before a packet is sent. cftool probes only ranges Cloudflare publishes for client use, and every scan is capped at 250,000 packets. There is no arbitrary scanning and no rate-limit evasion. See the [FAQ](https://mahyartdb.github.io/cftool/docs/faq/) for what that means for you.

## Documentation

| | |
| --- | --- |
| [Getting started](https://mahyartdb.github.io/cftool/docs/getting-started/) | Install and run your first scan |
| [CLI reference](https://mahyartdb.github.io/cftool/docs/cli/) | Every command, output format and exit code |
| [WARP scanner](https://mahyartdb.github.io/cftool/docs/warp/) | Options, port modes, validation, result columns |
| [CDN scanner](https://mahyartdb.github.io/cftool/docs/cdn/) | Modes, filters, the download test |
| [Desktop app](https://mahyartdb.github.io/cftool/docs/gui/) | Layout, identity, config export |
| [Configuration](https://mahyartdb.github.io/cftool/docs/configuration/) | The config file and where things are stored |
| [FAQ](https://mahyartdb.github.io/cftool/docs/faq/) | Including known limitations |
| [Contributing](https://github.com/mahyartdb/cftool/blob/main/docs/contributing.md) | Build, test, open a pull request |

API documentation for the Rust crates is on [docs.rs](https://docs.rs/cftool-core).

## Status

Pre-release. The scanners, export and both frontends work, and some rough edges are listed under [known limitations](https://mahyartdb.github.io/cftool/docs/faq/#known-limitations).

## License

[MIT](LICENSE)
