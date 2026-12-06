# Security policy

## Supported versions

cftool is pre-1.0. Only the latest published version receives security fixes.

| Version | Supported |
| --- | --- |
| latest release | yes |
| older releases | no — upgrade |

## Reporting a vulnerability

Use GitHub's private vulnerability reporting for this repository
(**Security** tab → **Report a vulnerability**). Do not open a public issue.

You will get an acknowledgement within a few days. If a fix is warranted, it
ships in the next release and the reporter is credited in the release notes
unless they ask not to be.

## What counts

cftool stores one credential — the WARP identity (`identity.json`, which holds
a WireGuard private key) — and can write that key into exported client configs.
Reports that matter most to us:

- the private key, or a config carrying it, reaching a log, an error message, a
  scan result or any network destination other than Cloudflare's registration
  API;
- a way to make cftool probe addresses outside Cloudflare's published ranges;
- arbitrary file write or read through `--out`, `--csv`, `--config`, the
  WGCF import or the GUI's save dialogs;
- dependency advisories with a reachable path into the binaries.

Out of scope: Cloudflare's own services and WARP's terms of service. cftool is
an independent client and has no say over either.

## Safe harbour

Good-faith research into your own cftool install is welcome. Do not scan
third-party networks, do not test against Cloudflare beyond what cftool already
does by design, and do not touch other users' machines.
