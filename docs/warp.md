# WARP scanner

`cftool warp-scan` finds the fastest WARP endpoint that accepts *your* identity, from where you are.

It does not ping. For each candidate it performs a real WireGuard handshake using a registered identity, because WARP servers silently drop handshakes that are not signed by a registered key — a plain ping tells you nothing. An endpoint that completes a handshake will accept a connection.

It needs an identity first: `cftool warp identity register`. See [getting started](getting-started.md#your-first-warp-scan).

## How a scan works

1. **Targets.** Addresses are drawn from Cloudflare's WARP endpoint pools — fourteen IPv4 `/24`s, plus two IPv6 `/48`s if you enable them. By default 8 addresses are sampled from each `/24`.
2. **Ports.** Each address is tried on the port most likely to answer first, then on the rest of the 54 ports WARP uses, stopping at the first one that answers.
3. **Probe.** One handshake initiation per endpoint, after a short burst of masking packets that helps on networks where middleboxes drop cold handshakes.
4. **Rank.** Endpoints that completed a handshake are ranked by round-trip time. Endpoints that answered with a rate-limit cookie are listed after them, untimed.
5. **Validate** (only with `--validate`). A real tunnel is brought up to the top endpoints to check that traffic flows.
6. **Filter.** Rows slower than `--max-rtt`, or beyond `--results`, are marked filtered and hidden.

## Options

| Option | Default | Effect |
| --- | --- | --- |
| `--pool <POOL>` | `default` | `default` for every pool, `classic` for the six oldest, or `custom` to use `--cidr`. Passing `--cidr` selects `custom` for you. |
| `--cidr <cidr,…>` | none | Explicit IPv4 ranges to scan instead of the built-in pools. Must sit inside Cloudflare's WARP pools and be `/20` or narrower. |
| `--sample-per-subnet <N>` | `8` | Addresses sampled from each `/24`, from 1 to 256. `256` scans the whole subnet. |
| `--port-mode <MODE>` | `discovery` | Which UDP ports to try. See [port modes](#port-modes). |
| `--port <PORT>` | none | Try every address on this one port. Overrides `--port-mode`. |
| `--sweep-ports <MODE>` | `first` | `first` keeps one row per address; `open` reports every port that answers. |
| `--enable-v6` | off | Also probe IPv6 endpoints. Needs IPv6 connectivity. |
| `--v6-samples <N>` | `256` | IPv6 endpoints sampled, from each of the two pools. At least 64 when `--enable-v6` is set. |
| `--concurrency <N>` | `512` | Handshakes in flight at once, up to 4096. |
| `--timeout-per-probe <MS>` | `1500` | How long to wait for a reply, from 200 to 5000 ms. |
| `--noise <PRESET>` | `light` | Masking packets sent before each handshake: `off`, `light` or `heavy`. |
| `--max-rtt <MS>` | `2000` | Mark endpoints slower than this as filtered. |
| `--results <N>` | `50` | How many rows to show. The rest are kept but hidden. |
| `--validate` | off | Bring up a real tunnel to the top endpoints. See [validation](#validation). |
| `--validate-count <N>` | `10` | How many top endpoints to validate, from 1 to 50. |
| `--tunnel-concurrency <N>` | `10` | Tunnels open at once during validation, from 1 to 64. |
| `--node <CODES>` | none | Keep only endpoints that exit through these data centres, by IATA code. |
| `--country <CODES>` | none | Keep only endpoints that exit in these countries, by ISO code. |
| `--exclude-node <CODES>` | none | Hide endpoints that exit through these data centres. |
| `--exclude-country <CODES>` | none | Hide endpoints that exit in these countries. |
| `--scan-timeout <SECONDS>` | `90` | Wall-clock limit for the scan. |

List options take comma-separated values: `--node FRA,AMS`.

### Port modes

| Mode | Ports tried | Stops at first answer |
| --- | --- | --- |
| `discovery` | `2408`, `500`, `1701`, `4500` first, then the other 50 | yes |
| `pinned` | `2408` only | — |
| `standard` | `500`, `1701`, `2408`, `4500` | no |
| `full` | all 54, in shuffled order | yes |

`discovery` is the default because it finds the most endpoints for the least traffic: nearly everything answers on one of the first four ports, and the wider sweep is paid only where none of them do.

### Noise presets

Some networks block WireGuard by recognising its handshake. Before each real handshake, cftool sends a few WireGuard-shaped packets to warm up the path.

| Preset | Packets | Added delay per probe |
| --- | --- | --- |
| `off` | 0 | none |
| `light` | 5 | about 25 ms |
| `heavy` | 50 | about 7.5 s |

`heavy` makes a scan much slower and uses far more of the packet budget. Start with `light`.

### Validation

`--validate` turns a handshake result into proof. For each of the top `--validate-count` endpoints it opens a userspace WireGuard tunnel — no driver, no administrator rights — then:

- sends a burst of ten pings through it and records in-tunnel latency and loss;
- fetches Cloudflare's trace endpoint through it to learn which data centre and country the traffic exits from;
- marks the endpoint `torn-down` if the last three pings all went unanswered, which is the signature of a middlebox killing the connection after letting it start.

Validated endpoints are not re-ranked by in-tunnel latency; they keep their handshake order. A `torn-down` endpoint is moved below every healthy one.

The colo and country filters (`--node`, `--country`, `--exclude-node`, `--exclude-country`) need `--validate`, because that is the only way cftool learns them. Without it, every row has no colo, so a `--node` or `--country` filter hides every row.

## Result columns

| Column | Meaning |
| --- | --- |
| Endpoint | `address:port` |
| RTT (ms) | Handshake round-trip time. Empty for a `cookie` reply. |
| Tunnel RTT (ms) | In-tunnel ping time. Empty unless validated. |
| Loss % | Share of the ping burst that was lost. Empty unless validated. |
| Status | `alive`, `cookie`, or `torn-down`. |
| Colo | Data centre the tunnel exits through. Empty unless validated. |
| Exit country | Country the tunnel exits in. Empty unless validated. |
| Node location | Always empty. Cloudflare's trace endpoint no longer reports a location. |
| Noise preset | The `--noise` preset used for the scan. |

## Status values

| Status | Meaning |
| --- | --- |
| `alive` | Completed a handshake. Ranked by RTT. |
| `cookie` | Answered with a rate-limit reply instead of a handshake. The endpoint is up, but cftool has no timing for it. Listed after every `alive` row. |
| `torn-down` | Validated, but the tunnel died during the ping burst. Ranked below every healthy endpoint. |

## Filtering and `--results`

A scan marks rows as *filtered* rather than dropping them. Filtered rows are hidden from the table and CSV unless you pass `--show-filtered`, and they are always present in `--json`.

A row is filtered when its RTT exceeds `--max-rtt`, when it falls outside the top `--results`, when its colo or country fails your filters, or when it lost to a faster port on the same address.

`--results` counts the rows you actually see. A row that is already hidden for another reason does not use up one of the slots.

## Exporting a config

Once you have an endpoint you like:

```console
$ cftool warp export --endpoint 162.159.192.9:2408 --format wg --out warp.conf
```

Three formats:

| `--format` | For | Notes |
| --- | --- | --- |
| `wg` | WireGuard, wg-quick | The same shape wgcf produces. |
| `awg` | AmneziaWG | Adds AmneziaWG junk-packet settings. |
| `mihomo` | mihomo, Clash Meta | Has a field for WARP's three reserved bytes, which a wg-quick `.conf` has no key for. |

See [CLI reference: warp export](cli.md#cftool-warp-export) for the other flags.

## Limits

Every plan is checked before any packet is sent. A plan is refused, with exit code `3`, if it would:

- probe an address outside Cloudflare's WARP pools;
- emit more than 250,000 packets;
- need more time than `--scan-timeout` allows. The error names the minimum that would work.

The default plan is 112 addresses on up to 54 ports, and needs at least 83 seconds.

## What it does not do

- It does not connect you. cftool finds and exports; your VPN client does the tunnelling.
- It does not scan arbitrary ranges. Only Cloudflare's own WARP pools.
- It does not probe with AmneziaWG. `--format awg` exports a config; the scan itself always uses plain WireGuard.
- It has no MASQUE support.
