# CDN scanner

`cftool cdn-scan` measures the latency of Cloudflare's CDN edge IPs from where you are, so you can point a client at the fastest one for your network. It follows the method of [CloudflareSpeedTest](https://github.com/XIU2/CloudflareSpeedTest), on cftool's own engine.

It needs no identity and scans only Cloudflare's published IP ranges.

## How a scan works

1. **Targets.** One random address is drawn from each `/24` of Cloudflare's published IPv4 ranges — about 5,956 addresses.
2. **Probe.** Each address gets a warm-up connection, then the measured tries.
3. **Filter.** Rows that fail the latency and loss limits are marked filtered.
4. **Speed test** (only with `--speed`). The fastest unfiltered addresses are download-tested.

## Modes

| Mode | What it measures | Tries per address |
| --- | --- | --- |
| `tcp` | The time to open a TCP connection | 4 |
| `http` | The time for an HTTPS request to complete | 1 |

`tcp` is the default and is the one to use on a censored or hostile network, because it judges reachability without needing a response body.

`http` sends a request to `speed.cloudflare.com` pinned to the scanned IP, and records which data centre answered in the `Colo` column. It is the only mode where `--cfcolo` works.

## Options

| Option | Default | Effect |
| --- | --- | --- |
| `--mode <MODE>` | `tcp` | `tcp` or `http`. |
| `--port <PORT>` | `443` | The port to probe. |
| `--attempts <N>` | `4` | Tries per address. Must equal the mode's fixed count: `4` for `tcp`, `1` for `http`. |
| `--concurrency <N>` | `200` | Probes in flight at once. Up to 512 in `tcp` mode, 200 in `http` mode. |
| `--timeout-per-probe <MS>` | `1000` | How long each try may take. At least 200 ms. |
| `--max-rtt <MS>` | `200` | Mark addresses slower than this as filtered. |
| `--min-rtt <MS>` | `0` | Mark addresses faster than this as filtered. `0` turns the lower bound off. |
| `--max-loss <PCT>` | `20` | Mark addresses with more packet loss than this as filtered. |
| `--cfcolo <CODES>` | none | Keep only addresses served by these data centres. Needs `--mode http`. |
| `--sample-per-subnet <N>` | `1` | Addresses sampled from each `/24`, from 1 to 256. |
| `--v6` | off | Also scan Cloudflare's published IPv6 ranges. |
| `--v6-samples <N>` | `16` | IPv6 addresses sampled from each published range. |
| `--all-ips` | off | Scan every address. Always refused — see below. |
| `--speed` | off | Run a download test on the fastest addresses. |
| `--speed-count <N>` | `10` | How many addresses to download-test, from 1 to 10. |
| `--speed-time <SECONDS>` | `10` | How long each download test may run. |
| `--speed-min <MB/s>` | `0` | With a floor set, the speed test stops assigning downloads once `--speed-count` addresses have reached it. It never tests *more* addresses than `--speed-count`: the floor can only end the test early. |
| `--speed-max-bytes <MB>` | `512` | The most one download test may transfer, from 1 to 512 MB. |
| `--speed-url <URL>` | Cloudflare's speed test | An `https://` URL to download from. |
| `--scan-timeout <SECONDS>` | `180` | Wall-clock limit for the scan, speed test included. |

### A note on `--mode http`

`http` mode fixes the try count at 1, but `--attempts` defaults to 4, so `cftool cdn-scan --mode http` on its own is refused with exit code `1`. Pass the count explicitly until this is fixed:

```console
$ cftool cdn-scan --mode http --attempts 1
```

### `--all-ips` is always refused

Scanning every one of Cloudflare's 1.5 million addresses is about 30 times the packet budget, so the plan is always refused — with a message naming a plan that does work:

```console
$ cftool cdn-scan --all-ips
error: invalid plan: --all-ips plans 1,524,736 targets and 7,623,680 charged packets, over the 250,000 charged-packet ceiling; use --sample-per-subnet 2 --scan-timeout 300
```

To scan more thoroughly, raise `--sample-per-subnet` and give the scan more time:

```console
$ cftool cdn-scan --sample-per-subnet 2 --scan-timeout 300
```

### Speed test

With `--speed`, the download test runs on the best unfiltered addresses after the latency scan.

- The rate is sampled once a second and smoothed, so one slow second does not dominate.
- An address that fails to download, or averages under 0.01 MB/s, is marked `origin-suspect`: it passed the latency probe but does not serve content. Such addresses are listed last.
- A download cut off by `--speed-max-bytes` marks its row `Truncated`.

The byte limit applies **per address**, not per scan. With the default of 10 addresses and 512 MB, a full speed test can transfer several gigabytes. Lower `--speed-max-bytes` on a metered connection.

Any scan with `--speed` needs a time limit of at least 250 seconds, so the default 180 is refused — even with fewer addresses or a floor set. The error names the minimum:

```console
$ cftool cdn-scan --speed --scan-timeout 250
```

## Result columns

| Column | Meaning |
| --- | --- |
| IP | The address that was measured |
| RTT (ms) | Mean of the successful tries |
| Loss (%) | Share of tries that failed |
| Attempts | Tries made: 4 in `tcp` mode, 1 in `http` mode |
| Port | The port probed |
| Colo | Data centre that answered. Empty unless `--mode http`. |
| Speed (MB/s) | Download rate. Empty unless `--speed` tested this address. |
| Truncated | The byte limit cut this address's download |
| Status | `ok` or `origin-suspect` |

## Status values

| Status | Meaning |
| --- | --- |
| `ok` | Answered the latency probe. |
| `origin-suspect` | Passed the latency probe but failed the download test. Listed after every `ok` row. |

## Filtering

A row is filtered when its RTT is above `--max-rtt`, below `--min-rtt`, its loss is above `--max-loss`, or its colo is not in `--cfcolo`. Filtered rows are hidden from the table and CSV unless you pass `--show-filtered`, and they are always present in `--json`.

## Using a result

Take an `IP` you like and make your client connect to it while still sending the real hostname. Exactly how depends on the client — a `--resolve` flag in curl, a hosts-file entry, or a "preferred IP" setting in a proxy client.

## Limits

A plan is refused, with exit code `3`, if it would emit more than 250,000 packets or need more time than `--scan-timeout` allows. The default plan needs at least 150 seconds.
