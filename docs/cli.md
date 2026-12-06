# CLI reference

`cftool` is the command-line frontend. Every command and flag below is generated from the scanners' own declarations, so `cftool <command> --help` is always accurate for the version you are running.

```
cftool [OPTIONS] [COMMAND]
```

## Commands

| Command | Purpose |
| --- | --- |
| [`cftool warp-scan`](#cftool-warp-scan) | Scan Cloudflare's WARP endpoint pools |
| [`cftool cdn-scan`](#cftool-cdn-scan) | Measure Cloudflare's published CDN edge IPs |
| [`cftool warp export`](#cftool-warp-export) | Render a client config for one endpoint |
| [`cftool warp identity register`](#cftool-warp-identity-register) | Register a new WARP identity |
| [`cftool warp identity import`](#cftool-warp-identity-import) | Import a WGCF profile |
| [`cftool warp identity save`](#cftool-warp-identity-save) | Store an identity from its keys |
| [`cftool warp identity show`](#cftool-warp-identity-show) | *(prints nothing — see note)* |
| [`cftool modules`](#cftool-modules) | List the registered scanners |
| [`cftool config init`](#cftool-config-init) | Write a config template |
| [`cftool config path`](#cftool-config-path) | Print the config file path |
| [`cftool ranges refresh`](#cftool-ranges-refresh) | No-op: ranges are compiled in |

## Global options

These are accepted on every command.

| Option | Effect |
| --- | --- |
| `--config <PATH>` | Use this config file instead of the default. |
| `--json` | Print the scan result as one JSON document. |
| `--csv <PATH>` | Write CSV to a file, or to stdout with `-`. |
| `--show-filtered` | Include filtered rows in the table and CSV. |
| `--timeout <SECONDS>` | Wall-clock limit for the whole scan. Overrides `--scan-timeout`. |
| `--verbose` | Print the scan's log events to stderr after it ends. |
| `--quiet` | Accepted, but currently has no effect. |
| `-h, --help` | Help for the command. |
| `-V, --version` | Print the version. |

The scanner options belong to their commands and are documented with each scanner: [WARP](warp.md#options), [CDN](cdn.md#options).

## Output

Three formats, all written to stdout so you can pipe them:

- **Table** (default) — a Markdown table using the scanner's declared columns.
- **`--json`** — one `ScanSummary` document. Always includes filtered rows.
- **`--csv <PATH>`** — the same columns as the table. Hide or show filtered rows with `--show-filtered`.

If you pass both `--json` and `--csv`, JSON is written and CSV is ignored.

Numbers are printed with at most three decimals and no trailing zeros. Lines always end in `\n`.

### JSON shape

```json
{
  "module": "warp",
  "started_at": "2026-12-04T20:31:33.2512855Z",
  "wall_time": 63,
  "totals": { "probed": 4, "alive": 3, "filtered": 0, "cancelled": false },
  "findings": [
    {
      "endpoint": "162.159.192.1:2408",
      "rtt_ms": 38.0,
      "tun_rtt_ms": null,
      "loss_pct": null,
      "status": "alive",
      "colo": null,
      "exit_country": null,
      "node_location": null,
      "noise_preset": "light"
    }
  ]
}
```

| Field | Meaning |
| --- | --- |
| `module` | The scanner's id, `warp` or `cdn`. |
| `started_at` | When the scan started, RFC 3339. |
| `wall_time` | How long the scan took, in milliseconds. |
| `totals.probed` | Endpoints that were probed. |
| `totals.alive` | Endpoints that answered. Equals the number of `findings`. |
| `totals.filtered` | Findings hidden by a filter. A subset of `alive`. |
| `totals.cancelled` | The scan stopped early, by Ctrl-C or by the time limit. |
| `findings` | One object per answering endpoint, keyed by the scanner's column names. Best first. |

## Exit codes

| Code | Meaning |
| --- | --- |
| `0` | Success. The table may still be empty. |
| `1` | An option had an invalid value, or a command was missing an argument. |
| `2` | Unknown command or flag. |
| `3` | The scan was refused before it started: an address outside Cloudflare's ranges, a plan over the packet budget, a time limit below the plan's floor, or no WARP identity. |
| `4` | A network error, or the output file could not be written. |
| `5` | The scan was cancelled or hit its time limit. Partial results are still printed. |
| `6` | An internal error. Please [report it](https://github.com/mahyartdb/cftool/issues/new?template=bug_report.yml). |
| `130` | You pressed Ctrl-C twice. |

## Interrupting a scan

- **Ctrl-C once** stops the scan, prints the results gathered so far with `"cancelled": true`, and exits `5`.
- **Ctrl-C twice** exits immediately with code `130` and prints nothing.

## cftool warp-scan

Scans Cloudflare's WARP endpoint pools with real WireGuard handshakes. Needs a registered identity. Every option is listed in [WARP scanner: options](warp.md#options).

```console
$ cftool warp-scan --validate --node FRA,AMS
```

## cftool cdn-scan

Measures Cloudflare's published CDN edge IPs. Every option is listed in [CDN scanner: options](cdn.md#options).

```console
$ cftool cdn-scan --max-rtt 150 --csv results.csv
```

## cftool warp export

Renders a ready-to-import client config for the stored identity on one endpoint.

```
cftool warp export --endpoint <ip:port> [OPTIONS]
```

| Option | Default | Effect |
| --- | --- | --- |
| `--endpoint <ip:port>` | *required* | The endpoint to connect to. Take it from a scan result. |
| `--format <FORMAT>` | `wg` | `wg`, `awg` or `mihomo`. |
| `--mtu <N>` | `1280` | Tunnel MTU, from 576 to 1500. |
| `--awg` | off | Add AmneziaWG junk parameters to a `mihomo` config. |
| `--out <FILE>` | stdout | Write to a file instead of printing. |

The output contains your private key. Treat it like a password.

## cftool warp identity register

```
cftool warp identity register [--force]
```

Registers a fresh WARP identity and stores it. With `--force` it registers again even if one is already stored; without it, an existing identity is kept and no request is made.

Registration makes exactly one request and never retries on its own. If Cloudflare refuses it, the error names the HTTP status:

| Status | What it usually means | What to do |
| --- | --- | --- |
| `404` | Cloudflare moved the API version. | Update cftool. |
| `403` | The request's TLS fingerprint was refused. | [Import a WGCF profile](#cftool-warp-identity-import) instead. |
| `429` | You are rate limited. | Wait, then try again. |

## cftool warp identity import

```
cftool warp identity import --file <FILE>
```

Reads a WGCF-style WireGuard profile and stores its identity. This is the recovery path when registration is refused, and it makes no network request. The file needs `PrivateKey`, `PublicKey`, `Endpoint` and `Reserved` entries.

## cftool warp identity save

```
cftool warp identity save --private_key <KEY> --peer_public_key <KEY> \
    --endpoint <host:port> --reserved <a,b,c>
```

Stores an identity from its four parts, with no profile file. This is what the desktop app's identity dialog calls. All four arguments are required.

## cftool warp identity show

Loads the stored identity and prints nothing. It exits `0` if one exists and `3` if not, so it works as an existence check — but it does not display the identity.

## cftool modules

Lists the registered scanners, one per line: id, version and description.

## cftool config init

Writes a config template to the config path and prints where. Be aware that the template's example keys are not all real option names; see [configuration](configuration.md#config-file).

## cftool config path

Prints where the config file is looked up — the path `--config` overrides.

## cftool ranges refresh

Prints a line saying no refresh is needed. Cloudflare's ranges are compiled into the binary.
