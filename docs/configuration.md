# Configuration

cftool stores two kinds of thing on your machine: a config file, which is optional, and the WARP identity, which the WARP scanner needs.

## Config directory

Everything lives in one directory, in the standard per-user config location:

| Operating system | Path |
| --- | --- |
| Windows | `%APPDATA%\cftool\` |
| macOS | `~/Library/Application Support/cftool/` |
| Linux | `~/.config/cftool/` |

To see the exact path on your system:

```console
$ cftool config path
C:\Users\you\AppData\Roaming\cftool\cftool.toml
```

## Config file

The config file is `cftool.toml`. If it does not exist, cftool uses its built-in defaults, which is the usual case.

It has three tables:

```toml
[engine]

[modules.warp]
results = 20

[modules.cdn]
max-rtt = 150
```

| Table | Holds |
| --- | --- |
| `[engine]` | Not read yet. Anything here is ignored. |
| `[modules.<id>]` | Default values for that scanner's options, by option name without its leading `--`. `warp` and `cdn` are the two ids. |
| `[gui]` | Not read yet. Anything here is ignored. |

A value in `[modules.<id>]` is used only when you leave that option unset on the command line. A flag always wins.

Only options a scanner declares are read. A key that matches no option — a typo, or a name from an older release — is silently ignored. cftool does not warn about unknown keys.

### The template is partly wrong

`cftool config init` writes a commented template, but several of its example keys are not real option names:

| Template key | Reality |
| --- | --- |
| `[engine] scan-timeout`, `[engine] concurrency` | Not read. |
| `[modules.warp] enabled`, `threads` | Not options. Ignored. |
| `[modules.cdn] enabled`, `provider` | Not options. Ignored. |
| `[gui] theme`, `window`, `last_module` | Not read. |

A config file with those keys does no harm — they are ignored — but they do nothing either. If you write a config file by hand, use the option names from the [WARP](warp.md#options) and [CDN](cdn.md#options) option tables.

## WARP identity

The WARP scanner needs a registered identity. It is stored as `identity.json` in the config directory and holds four fields:

| Field | What it is |
| --- | --- |
| `private_key` | Your WireGuard private key. The secret that matters. |
| `peer_public_key` | Cloudflare's WARP server key. |
| `endpoint` | The endpoint Cloudflare assigned at registration. |
| `reserved` | Three bytes that identify your client inside the tunnel. |

cftool creates it by registration, by importing a WGCF profile, or from typed-in keys. See [CLI reference: identity](cli.md#cftool-warp-identity-register) and [desktop app: WARP identity](gui.md#warp-identity).

**Protect this file.** Anyone who has it can connect as you. On Linux and macOS cftool writes it readable only by you. On Windows it relies on your user profile's permissions, which is already the case for everything under `%APPDATA%`.

cftool never prints the private key, never writes it to a log, and never sends it anywhere but Cloudflare. The one exception is [config export](cli.md#cftool-warp-export), whose whole purpose is to write it into a client config.

To remove an identity, delete `identity.json`.

## Scanning behaviour

A few facts about how cftool behaves on your network:

- Every plan is checked before any packet is sent, and refused if it would leave Cloudflare's ranges or exceed 250,000 packets.
- One scan runs at a time per process.
- Nothing is uploaded. Results stay on your machine until you export them.
