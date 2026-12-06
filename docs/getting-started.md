# Getting started

cftool finds the fastest healthy Cloudflare WARP endpoint, or CDN edge IP, for the network you are on right now. It comes as a command-line tool (`cftool`) and a desktop app (`cftool-gui`). Both run the same scanner core and produce the same results.

## What it does

On many networks, Cloudflare's nearest endpoint is not its fastest for you — and on some, most endpoints barely answer at all. cftool measures them directly:

- **WARP scanner** — sends a real WireGuard handshake to each endpoint in Cloudflare's WARP pools and ranks the ones that answer by round-trip time. Optionally it then opens a real tunnel to the best ones and checks that traffic actually flows.
- **CDN scanner** — times a TCP connect (or an HTTPS request) to Cloudflare's published edge IPs, and can run a download test on the fastest.

It only ever probes ranges Cloudflare publishes for client use, and every scan is capped at 250,000 packets.

## Install

cftool is pre-release software. Expect rough edges; see [known limitations](faq.md#known-limitations).

### Prebuilt binaries

Every release ships an archive holding both `cftool` and `cftool-gui`:

| Operating system | Archive |
| --- | --- |
| Windows x64 | `cftool-<version>-windows-x86_64.zip` |
| macOS (Apple Silicon) | `cftool-<version>-macos-aarch64.tar.gz` |
| Linux x64 | `cftool-<version>-linux-x86_64.tar.gz` |

Download the one for your system from the [releases page](https://github.com/mahyartdb/cftool/releases/latest), unpack it, and run the binary. There is no installer; put it somewhere on your `PATH` if you want to.

On macOS, the app is not notarized. The first time you open it, right-click the file and choose **Open**.

On Linux, the desktop app needs WebKitGTK 4.1. Most current distributions ship it; if the app fails to start, install the `webkit2gtk-4.1` package for your distribution.

### Verify the download

Each release carries a `SHA256SUMS` file. Check your archive against it before running it:

```sh
sha256sum -c SHA256SUMS
```

```powershell
Get-FileHash .\cftool-<version>-windows-x86_64.zip
```

### From source

Building the CLI needs Rust 1.97 or newer:

```sh
cargo install --locked cftool
```

Building the desktop app from source additionally needs Node 22, because its frontend is built before the Rust crate compiles. See [contributing](contributing.md#building-from-source).

There is no Homebrew or winget package yet.

## Your first WARP scan

WARP endpoints only answer handshakes signed by a registered identity, so register one first. This makes one request to Cloudflare's registration API — the same request the official client makes — and stores the result in `identity.json` in your [config directory](configuration.md#config-file). It creates a Cloudflare WARP account for you, which means accepting Cloudflare's terms of service.

```console
$ cftool warp identity register
```

Then scan:

```console
$ cftool warp-scan
| Endpoint             | RTT (ms) | Tunnel RTT (ms) | Loss % | Status | Colo | Exit country | Node location | Noise preset |
|----------------------|----------|-----------------|--------|--------|------|--------------|---------------|--------------|
| 162.159.192.9:2408   | 41.125   |                 |        | alive  |      |              |               | light        |
| 188.114.98.201:2408  | 44.5     |                 |        | alive  |      |              |               | light        |
| …                    |          |                 |        |        |      |              |               |              |
```

The table shows the endpoints that completed a handshake, fastest first. To learn whether they actually carry traffic, add `--validate`:

```console
$ cftool warp-scan --validate
```

This brings up a real tunnel to each of the top ten endpoints, measures latency and loss through it, and looks up which data centre and country the traffic exits from.

Finally, export a config for the one you want:

```console
$ cftool warp export --endpoint 162.159.192.9:2408 --format wg --out warp.conf
```

Import `warp.conf` into any WireGuard client. See [WARP scanner](warp.md) for the other formats and every option.

## Your first CDN scan

The CDN scanner needs no identity:

```console
$ cftool cdn-scan
| IP            | RTT (ms) | Loss (%) | Attempts | Port | Colo | Speed (MB/s) | Truncated | Status |
|---------------|----------|----------|----------|------|------|--------------|-----------|--------|
| 104.16.88.21  | 12.25    | 0        | 4        | 443  |      |              | false     | ok     |
| 172.64.201.9  | 12.5     | 0        | 4        | 443  |      |              | false     | ok     |
| …             |          |          |          |      |      |              |           |        |
```

Use the winning IP as the address your client connects to, with your real hostname sent over TLS as usual. See [CDN scanner](cdn.md).

## The desktop app

Start `cftool-gui`. Pick a scanner in the sidebar, adjust options if you want to, and press **Start scan**.

- For WARP, press **Register identity** first if the sidebar shows `none`.
- Results appear when the scan finishes. Tick **Show filtered** to see the rows the filters hid.
- On a WARP result, the icon next to each endpoint opens the config export dialog.

Read more in [desktop app](gui.md).

## Where to go next

- [CLI reference](cli.md) — every command, flag and exit code
- [WARP scanner](warp.md), [CDN scanner](cdn.md) — options and result columns
- [Configuration](configuration.md) — the config file and where things are stored
- [FAQ](faq.md)
