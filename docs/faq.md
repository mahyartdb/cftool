# FAQ

## Why do I need to register an identity?

WARP servers ignore handshakes that are not signed by a registered key. An identity is a key pair that Cloudflare has on record. Without one, every endpoint looks dead.

Registration is one request to Cloudflare's own registration API — the same one the official WARP client makes — and it is the only network request cftool makes that is not a scan.

## Does registering break the rules?

Registration creates a Cloudflare WARP account, which means you accept Cloudflare's terms of service. cftool does nothing the official client does not: one registration per explicit request, probes sent only to endpoints Cloudflare publishes for client use, and a hard cap on how many packets a scan sends.

cftool is a community tool and is not affiliated with Cloudflare.

## Registration was refused. What now?

The error names an HTTP status.

- **404** — Cloudflare changed the API version. Update cftool.
- **403** — the request's TLS fingerprint was refused. Get a profile from [wgcf](https://github.com/ViRb3/wgcf) and import it: `cftool warp identity import --file wgcf-profile.conf`.
- **429** — you are rate limited. Wait and try again. cftool never retries on its own.

## Why is my WARP table empty?

In order of likelihood:

- **Everything answered slower than `--max-rtt`.** The default is 2000 ms, which is deliberately loose, but a very slow network can exceed it. Check with `--show-filtered`.
- **Your network blocks UDP**, or WireGuard specifically. Try `--noise heavy`.
- **No identity.** The scan would have refused to start; this is not the cause of an empty table.
- **IPv6 only.** cftool scans IPv4 by default.

## What is a `cookie` status?

The endpoint answered, but with a rate-limit reply instead of a completed handshake. It is up, and it will probably work, but cftool has no timing for it. `cookie` rows are listed after every `alive` row.

## What does `torn-down` mean?

You ran with `--validate`, the tunnel came up, and then the connection died during the ping test. On censored networks this is the signature of a middlebox that lets a connection start and then kills it. A `torn-down` endpoint will look fine in a handshake-only scan and then drop your traffic. Avoid it.

## Why would I use `--validate`?

Without it, a scan proves only that an endpoint completes a handshake. Some networks let the handshake through and then block the data. `--validate` sends real traffic through each top endpoint, so the rows that survive are the ones that work.

It adds a few seconds per endpoint. Validate the top ten and you add under a minute.

## Handshake RTT or tunnel RTT — which should I trust?

Tunnel RTT. It is measured through an established tunnel, so it includes the encapsulation and routing a real connection sees. Handshake RTT is a quicker, rougher ranking.

## What do I do with a CDN result?

Make your client connect to the IP you picked while still asking for the real hostname. The method depends on the client: curl's `--resolve`, a hosts-file entry, or a "preferred IP" field in a proxy tool.

## Does cftool connect me to WARP?

No. cftool finds endpoints and writes configs. Import the config into a VPN client such as WireGuard's own app, or a proxy tool such as mihomo, to actually connect.

## Which export format should I use?

- **`wg`** for the official WireGuard apps and anything else that reads a wg-quick `.conf`.
- **`awg`** for the AmneziaWG client, if plain WireGuard is blocked for you.
- **`mihomo`** for mihomo or Clash Meta. It has a field for WARP's reserved bytes, which a wg-quick `.conf` cannot express.

## Is there a config file?

There is, and it is optional. See [configuration](configuration.md).

## Does the desktop app have my scan options?

Every option the CLI has, the app has too. The two are built from the same declarations.

## Is it free?

Yes. MIT licensed, with no telemetry, no accounts and no paid tiers.

## Known limitations

These are real gaps in the current release. Each one is tracked as a linked issue.

- **The CLI shows no progress during a scan.** A default scan is silent for up to 90 seconds, then prints the table. [#16](https://github.com/mahyartdb/cftool/issues/16)
- **`--quiet` does nothing.** [#15](https://github.com/mahyartdb/cftool/issues/15)
- **`cftool warp identity show` prints nothing.** It exits `0` if an identity is stored and `3` if not. [#14](https://github.com/mahyartdb/cftool/issues/14)
- **`cdn-scan --mode http` is refused unless you pass `--attempts 1`.** [#13](https://github.com/mahyartdb/cftool/issues/13)
- **Config files are not validated.** A mistyped option name is silently ignored, and `cftool config init` writes a template whose example keys are not real option names. [#17](https://github.com/mahyartdb/cftool/issues/17)
- **The config file does not set defaults for options that already have one,** such as `concurrency` and `scan-timeout`. It works for options you would otherwise leave unset. [#17](https://github.com/mahyartdb/cftool/issues/17)
- **`--speed-max-bytes` limits each download, not the whole scan.** Ten addresses at the default can transfer several gigabytes. [#18](https://github.com/mahyartdb/cftool/issues/18)
- **The desktop app cannot export results as CSV or JSON,** has no settings screen, and shows results only when a scan ends. [#22](https://github.com/mahyartdb/cftool/issues/22)
- **The desktop app's identity dialog closes if it rejects your keys,** instead of showing the error beside the form. The reason appears in the notice line under the header. [#21](https://github.com/mahyartdb/cftool/issues/21)
- **There is no package manager install** — no Homebrew, winget or apt package yet.
- **Rust's package index lists a `cftool-gui` crate.** It is a leftover from an early release and is not updated. Get the app from [GitHub releases](https://github.com/mahyartdb/cftool/releases).
- **With `--validate`, an endpoint whose tunnel failed reports `0` loss** instead of none. [#20](https://github.com/mahyartdb/cftool/issues/20)
- **When one address answers on two ports, a cookie reply beats a timed one,** hiding the measured endpoint. [#19](https://github.com/mahyartdb/cftool/issues/19)
- **Switching scanner in the app discards the results you were looking at.** [#22](https://github.com/mahyartdb/cftool/issues/22)
- **The macOS app is not notarized.**

## Legal

cftool is an independent, open-source tool. It is not affiliated with, sponsored by, or endorsed by Cloudflare, Inc. "Cloudflare" and "WARP" are trademarks of Cloudflare, Inc.

Using cftool to interact with Cloudflare's network is subject to Cloudflare's terms of service. You are responsible for your own use.
