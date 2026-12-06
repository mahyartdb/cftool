# Desktop app

`cftool-gui` is the desktop frontend. It wraps the same scanner core the CLI uses, so an option here does exactly what the flag of the same name does there.

It is built with [Tauri](https://tauri.app), so the window is your system's native web view: WebView2 on Windows, WebKit on macOS and Linux. The app is about 10 MB and starts instantly.

![The desktop app after a WARP scan](site/img/gui-warp.png)

## Layout

The window has three regions.

- **Sidebar.** Lists the scanners, and shows whether a WARP identity is stored.
- **Options and scan bar.** The selected scanner's options, grouped by purpose, with **Start scan** underneath.
- **Results.** A table using the scanner's result columns.

## Running a scan

1. Pick a scanner in the sidebar.
2. Leave the options as they are, or change them. Each field shows the same help text the CLI's `--help` does.
3. Press **Start scan**. The button becomes **Cancel**, with a progress bar beside it.
4. When the scan finishes, the results table fills in and the scan bar reports how many endpoints were probed and how many answered.

Only one scan can run at a time. While one is running, the scanner buttons and options are disabled.

Options keep their values while the app is open, but are not saved when you close it.

Switching scanner throws away the results of the scan you were looking at. Export or copy anything you want to keep before you switch.

### The other scanner

![The desktop app showing the CDN scanner's options](site/img/gui-cdn.png)

## WARP identity

WARP scans need an identity. The sidebar shows whether one is stored.

- **Register identity** asks Cloudflare for a new one. This makes one request, and it is the same request the official client makes.
- **Identity…** opens a dialog where you can type the four parts of an identity you already have: private key, peer public key, endpoint and the reserved bytes. This is the manual alternative when registration is refused.

The identity is stored in `identity.json` in the [config directory](configuration.md#config-file).

If the keys are rejected, the dialog closes and the reason appears in a one-line notice under the header, which you can dismiss. Reopen **Identity…** to correct the keys.

## Results

- Rows appear when the scan finishes, best first.
- **Show filtered** reveals the rows the filters hid, with a count of how many there are.
- The icon next to an endpoint or IP copies it to the clipboard.

## Exporting a config

On a WARP result, the second icon next to each endpoint opens the export dialog for that endpoint.

1. Pick a format: **WireGuard (.conf)**, **AmneziaWG (.conf)** or **mihomo / Clash Meta (YAML)**.
2. The config is previewed with the private key masked. Tick **Show private key** to see it.
3. **Copy** puts it on the clipboard, or **Save…** writes it to a file.

The saved config contains your private key. Keep it to yourself.

![The export dialog, previewing a WireGuard config with the private key masked](site/img/gui-export.png)

## What the app does not do yet

- It cannot export results as CSV or JSON. Use the CLI's `--csv` and `--json` for that.
- It has no settings screen. There is nothing to configure yet beyond the scan options.
- It does not show partial results while a scan runs; the table fills in when the scan ends.
- It does not read the [config file](configuration.md).
- It has no theme setting. It follows your system's light or dark preference.
- If the identity dialog rejects your keys, it closes instead of showing the error beside the form; the reason appears in the notice line instead.
