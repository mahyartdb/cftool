# cftool — GUI Spec

- Status: Shipped (0.1.0-beta.3)
- Date: 2026-12-05
- Depends on: `00-vision.md`, `01-architecture.md` (§3.1, §3.3, §5, §7), `04-cli.md` (option and exit-code semantics); module specs for option and finding-column declarations
- Stack: Tauri 2.13 (`tauri` 2.13.0, `tauri-plugin-dialog` 2.9.0, `tauri-build` 2.8.0 — `crates/gui/Cargo.toml`); Svelte 5.59, shadcn-svelte 1.8, Tailwind 4, Effect 4 (`effect` ^4.1.7), `bits-ui` ^2.20 over `@lucide/svelte` icons, `mode-watcher`, `svelte-sonner`, Vite 8 — version ranges from `crates/gui/ui/package.json`. The Rust side is a thin Tauri shell; the whole interface is HTML/CSS rendered in the platform web view (WebView2 on Windows, WebKit elsewhere). The GUI was rebuilt on this stack from a native toolkit: cftool is a form, a button and a table, which is where HTML/CSS wins, and Svelte 5 with shadcn-svelte supplies the design system while Effect 4 types the Tauri boundary.

## 1. Shell

**Sidebar workspace** (persistent navigation beside a changing detail view):

```
┌──────────────────────────────────────────────────────────────┐
│ ● cftool                                                     │
│ Cloudflare endpoint scanner                                 │
│ ┌──────────────────────────┐  ┌────────────────────────────┐ │
│ │ WARP endpoint scanner    │  │ WARP endpoint scanner       │ │
│ │ CDN edge IP scanner      │  │ (description)   [Identity…] │ │
│ │                          │  │                    [Register│ │
│ ├──────────────────────────┤  │                     identity]│ │
│ │ WARP identity   [none]   │  │ ─────────────────────────── │ │
│ └──────────────────────────┘  │ options form (own scroll)   │ │
│                               │ [Start scan]                 │ │
│                               │ ─────────────────────────── │ │
│                               │ results (own scroll)         │ │
└──────────────────────────────────────────────────────────────┘
```

- The sidebar is generated from the module registry (`list_modules`, §4): adding or removing a module changes the nav with no GUI edit. It shows the brand (`cftool`, with an orange dot), one button per module named from `ModuleMeta.name`, and — below a separator — a WARP identity line with a `Badge` reading `registered` or `none`; under `none`, a hint that WARP scans need an identity. Module buttons carry `aria-current="page"` on the selection and are disabled while a scan runs.
- The sidebar is a fixed `w-60` column (`shrink-0`); the main column is `min-w-0 flex-1`. A module name or description that does not fit truncates with an ellipsis, so a long name never pushes the detail view. The root is `h-screen w-screen overflow-hidden` — the window itself never scrolls.
- **Two scroll owners, one each:** the options form scrolls its own region (`max-h-[45vh] overflow-y-auto`), and the results region fills the remaining height and scrolls its table. The reason is documented in `Shell.svelte`: the table stays reachable at any window height and any module's field count. A third, internal owner exists inside the table for narrow windows (horizontal overflow of the table container).
- There is no title bar, status bar, Settings view or About view (§3.2, §3.4, §8).

## 2. Theme

- No theme switch exists: the app follows `prefers-color-scheme`. `ModeWatcher` (`mode-watcher`) tracks the media query and toggles a `.dark` class on the root; `app.css` defines `@custom-variant dark (&:is(.dark *))` so Tailwind's `dark:` utilities follow. `mode-watcher` would persist a user override under the `mode-watcher-mode` localStorage key, but the app exposes no control that sets one.
- The look is one token set in `app.css` — the shadcn-svelte convention: `:root` holds light values, `.dark` the dark ones, each an `oklch` colour assigned to a semantic role (`--background`, `--foreground`, `--primary`, `--muted`, `--card`, `--sidebar-*`, `--ring`, `--radius` …), mapped into Tailwind by `@theme inline`. Views use the role names (`bg-background`, `text-muted-foreground`, `bg-sidebar`); the one literal palette colour is the brand dot's `bg-orange-500`. Type is Geist (`@fontsource-variable/geist`), bundled locally so the CSP's `font-src 'self'` holds.
- The base layer applies the shadcn-svelte contract (`border-border outline-ring/50` on every element, so table and panel separators take the theme border rather than `currentColor`), sets `color-scheme: light dark`, and stops scroll gestures chaining to the page behind a native modal dialog (`dialog:modal` and its `::backdrop`, `overscroll-behavior: contain`). That last rule is defensive: the comment in `app.css` says bits-ui uses `<dialog>`, but the installed bits-ui renders dialog content as a `div`, so nothing matches it today.
- Forced colours (Windows High Contrast) restore what backgrounds and shadows otherwise carry: a `CanvasText` bottom border on every `[data-slot="table-row"]` and a `ButtonText` border on every `[data-slot="switch"]`.

## 3. Views

### 3.1 Module view (generic, one for every module)

There is one generic module view, not one hand-built view per module. It is driven only by the module's declaration as sent by `list_modules` (§4): `name` and `description`, `options` (arch §5 `OptionsSpec`), the declared finding `columns` (rendered in declared order), `actions` and `dialogs`. A new module therefore appears in the sidebar with a working form, its declared actions and dialogs, and a results table with no GUI edit — as long as it needs nothing module-specific (the exceptions are in §3.3 and §3.5).

- **Header:** module name + one-line description, then the module's declared action buttons (`outline`, `sm`), in declared order, disabled while a scan runs. An `open-dialog` action opens the owning module's declared dialog (§3.3); a `run-command` action calls `run_command` (§4). Before them sits a **Skip to results** link — visible only on keyboard focus — that moves focus to the results region; the reason is in §5.
- **Notice line:** an optional one-line `role="status"` strip under the header, carrying the outcome of a declared command (an error text, since successful commands print nothing) with a **Dismiss** button. It is cleared by the next action.
- **Options form** (`OptionsForm.svelte`, in its own scroll region, §1): one field per `OptionsSpec` entry, grouped into `<fieldset>`s by concern — **Targets**, **Ports and transport**, **Probing**, **Validation**, **Speed test** — so a long form reads as sections. The grouping is a key map: an option named in a group lands there, and anything unlisted falls into a trailing **Other** group, so a module can add options without touching the map. Widget by kind: `bool` → `Switch`, `enum` → `Select` (one item per declared variant), and `number` / `list` / `text` / `secret` → `Input` (`type="password"` for `secret`). Each field shows the option's declared help text through `aria-describedby`, and its label is the key with `-`/`_` replaced by spaces. Every control is disabled while a scan runs — options commit at Start.
- **Edits and defaults:** user edits are kept per module in `edits` (`AppState`, §4) and survive navigation between modules for as long as the app is open; they are not persisted. A field's shown value is the edit, else `defaultOf(option)`: the declared static `default` when there is one, else the module's `resolved_default` (arch §5). An emptied field clears the edit (`editOption(.., undefined)`), which returns the option to its default. A number that does not parse is ignored rather than stored.
- **Scan bar** (fixed, under the form): `Start scan` (the view's one primary button). While a scan runs it is replaced by `Cancel` (`secondary` — cancelling is reversible: re-run), a native `<progress>` element (`max` = the plan's endpoint total, `value` = endpoints completed, `aria-label="Scan progress"`) and a `role="status"` counter `completed / total probed · alive alive`. On `Done`, the button returns and the counter reads `Done in Xs · probed · alive · filtered`, plus `· cancelled` when the summary says so; on `Failed`, the error text is shown inline in the destructive colour with `role="alert"`. Every running counter counts endpoints (`address:port`), the probe unit; `filtered` is not one of them — it is knowable only after `finalize`, so it appears in the totals line once the scan completes.
- **One scan at a time:** `Start scan` is available only when no scan runs, and the sidebar, the action buttons and every option are disabled meanwhile. The rule is enforced twice: `start_scan` refuses while a scan is live under its mutex (§4), and core's process-wide permit (arch §3.3) is the backstop.
- **Results region** (`ResultsTable.svelte`, fills the rest of the column, §1): a plain HTML table over the module's declared columns, in declared order, with the declared `header` on each `<th scope="col">`. Numeric columns (`rtt_ms`, `tun_rtt_ms`, `loss_pct`, `attempts`, `port`, `speed_mb_per_s`) are right-aligned with tabular digits; other cells use a monospace font. A `null` or absent cell renders an em dash. The `status` column renders as a `Badge` whose variant follows the status vocabulary (`torn-down` and `origin-suspect` destructive, `cookie` outline, `alive` and `ok` secondary); a `torn-down` badge carries a warning icon, so the state survives for colour-blind and screen-reader users. The table renders one row per finding, best first, once the scan finalizes (§4). **Not implemented:** no column sorting and no virtualization — every row is rendered.
  - *Filtered findings:* the default view renders every finding except the filtered ones; a `Checkbox` labelled **Show filtered** in the results header reveals them, with a `Badge` showing how many are hidden. "Filtered" is the row's `filtered` flag, sent from Rust as `ModuleFinding::is_filtered()` (arch §4) — asked of the finding, never inferred from the `status` column. An endpoint whose verdict is `Dead` is not a finding and has no row. The CLI's equivalent is `--show-filtered` (`04-cli.md` §3).
  - *Empty and running states:* one full-width row. Before any scan: `Run a scan to see results`. While a scan runs: `Probing…` — **no rows appear during a scan** (§4). After a scan whose visible set is empty: `No endpoints passed the filters`.
  - *Row actions:* on the `endpoint` or `ip` column, a **Copy** button per row writes the value to the clipboard and swaps its icon to a check, with a screen-reader-only `Copied` status. On WARP only, a second per-row button opens the **Export config** dialog for that endpoint (§3.5). Both are 24×24 px (§5).
  - *Observed in the running app:* a default WARP scan on a real network finished in 17.3 s with `5461 probed · 410 alive · 360 filtered` — 50 rows visible (the `results` default) and 360 hidden behind **Show filtered**.

### 3.2 Settings view

**Not implemented.** There is no Settings view. Nothing the design meant to put there exists: no theme switch (§2), no engine defaults (the GUI owns none — it sends the form, §4), no config-folder action, and no `[gui]` persistence (`theme` / `window` / `last_module` are never read or written; `04-cli.md` §5).

### 3.3 Identity dialog (warp)

- Opened from the module-declared action — warp's `ModuleMeta.actions` declares `ActionSpec { id: "identity", label: "Identity…", kind: OpenDialog { dialog: "identity" } }` (§3.1). The GUI implements one generic dialog shell and no identity dialog of its own: on `open-dialog` it resolves the target id against the owning module's declared `dialogs` and renders that `DialogSpec { id, title, fields, confirm_command }` (`01-architecture.md` §5) — its `title` and one `Input` per declared field, `password` + `autocomplete="new-password"` where the field's kind is `Secret`, the first field autofocused. On confirm it calls `run_command(moduleId, spec.confirm_command, values)` with every value tagged `Text` (§4) — for warp that is `identity save`, whose declared args are exactly the dialog's fields (`private_key`, `peer_public_key`, `endpoint`, `reserved`). The shell's view code contains no registration request, no WGCF parser and no `cftool_warp` reference, so a module's dialog is a declaration like its actions. The identity semantics stay in the module: registration and import are commands it declares (registration is the separate **Register identity** `run-command` action), and the dialog's fields are its declared `DialogSpec.fields` — typed-in keys are the recovery path when registration is refused. The dialog's description states the keys are stored locally and sent nowhere but Cloudflare.
- The dialog stays open on failure with the module's error inline (`role="alert"`) and closes on success; the submit button reads `Save`, then `Saving…` with `aria-busy` while the command runs, and the form cannot be dismissed meanwhile. The confirm button is the form's submit, so Enter submits. One wrinkle: `run_command` resolves even when the module fails — the bridge folds the error into the `notice` line — so the dialog's `catch` never fires and its inline error stays empty; the message reaches the user through the notice line behind the modal instead.

### 3.4 About

**Not implemented.** There is no About view: no version display, no module list beyond the sidebar, no licence or non-affiliation notice anywhere in the GUI.

### 3.5 Export dialog (per row, WARP only)

- Opened from the per-row **Export config** button (§3.1). It previews, copies or saves a ready-to-import client config for the stored identity on that one endpoint: formats `wg` (WireGuard `.conf`), `awg` (AmneziaWG `.conf`) and `mihomo` (Clash Meta YAML), matching the backend's `ConfigFormat::NAMES` (`02-warp-scan.md` §7); the default file name is `cftool-<ip>_<port>.conf` or `.yaml`. The text comes from the `export_config` command (§4), which is the same renderer `cftool warp export` uses, with `mtu` 1280 and no AmneziaWG junk parameters; the dialog offers no MTU or AWG option.
- The preview masks the private key until **Show private key** is ticked — a default that puts a secret on screen is a leak. The mask is a regular-expression replace on the rendered text (`PrivateKey = …` and `private-key: …` lines → `••••••••`); **the peer public key is not masked** and is visible in the masked preview (observed in the running app). The preview element's `aria-label` says whether the key is shown.
- **Copy** writes the full config — private key included — to the clipboard; **Save…** calls `export_file`, which opens the native save dialog and returns whether a file was written; the dialog closes only when it was. Errors from the backend (no identity, unknown format) render inline. The dialog is modal and traps focus (§5).

## 4. State & async model

- **Rust side is a thin Tauri shell** (`crates/gui/src/main.rs`): no view code, no tokio runtime of its own — commands run on Tauri's async runtime (arch §3.3). It owns the registry (a `OnceLock<ModuleRegistry>` registering warp and cdn), the scan runner and the identity store. One plugin, `tauri-plugin-dialog` (the save dialog). Managed state is one `Mutex<ScanState>` holding the running scan's `CancellationToken`, so `cancel_scan` can reach it.
- **Seven `#[tauri::command]`s** are the whole surface:
  - `list_modules` — sends each module's `ModuleDecl`: id, name, description, `options` (each with `kind`, `variants`, `default` when static, `resolved_default`, `help`), `columns`, `actions` (`open-dialog` / `run-command` and their target), and `dialogs` (with `confirm_command`). Declarations, not branches: the frontend's Shell, OptionsForm, ResultsTable and IdentityDialog are generic over them and hold no module `if`.
  - `identity_status` — whether a WARP identity is stored (`present: bool`).
  - `run_command(module_id, command, args)` — runs a module-declared command; the module's error text comes back so the UI can show it inline. The command name is leaked once per distinct name because the trait takes `&'static str`.
  - `start_scan(module_id, options)` — refuses if a scan is live (`a scan is already running`), else plans, constructs the `ProbeRunner` (concurrency and ceiling resolved as in `04-cli.md` §2 without the flag step), runs it, and emits the events below. It returns when the scan ends; a plan error (bad option, missing identity) rejects here and becomes `Failed`. This is the one command that takes a module id from the frontend, and `module(id)` resolves it with a `match` whose `_` arm is cdn, so an unknown id would run as cdn; the frontend only ever sends an id that `list_modules` returned.
  - `cancel_scan` — fires the running scan's token.
  - `export_file(default_name, content)` — native save dialog, then writes the bytes the frontend already serialized.
  - `export_config(endpoint, format)` — renders one endpoint's client config through `cftool_warp`.
- **Exceptions to "declarations, not branches":** three places name a module. `ResultsTable.svelte` has `canExport = module.id === "warp"`, because the config exporter renders the WARP identity and cdn has none; the Rust `export_config` command calls `cftool_warp` directly; and `identity_status` calls `cftool_warp::load_identity` directly. The principle holds for the form, the table's columns and the dialog — not for export or identity status. Rust also has two per-module `match` arms (`module(id)` and `resolved_default`), as arch §5.1 records.
- **Events.** Rust emits three — `scan-progress`, `scan-rows` and `scan-done`. (The crate's doc comment names a `scan-result` event; nothing emits it. The names below are what `app.emit` and `bridge.ts` actually use.)
  - `scan-progress` — `{ completed, alive, total }`, forwarded from core's progress `watch` lane (arch §3.1), which already coalesces at 50 ms; the GUI consumes the latest snapshot and never re-throttles. `total` is the plan's `plan_endpoints`.
  - `scan-rows` — the finalized rows, all at once, after the run: each row is its `to_row()` cells (key → JSON value, `CellValue::Null` → `null`) plus the `filtered` flag.
  - `scan-done` — `{ ok, error, probed, alive, filtered, cancelled, wall_ms }`.
  The result lane is drained and discarded (`while results_rx.recv().await.is_some() {}`) — it must be drained or the runner aborts with an overflow, but no `Result` event becomes a row. **Consequence: no provisional rows during a scan** — the table shows `Probing…` until the scan ends (§3.1). **Known gap:** rows streaming in during a scan was a design goal that no frontend implements; a user sees no endpoint until the whole scan has finished.
- **One scan at a time**, enforced twice: `start_scan` returns `a scan is already running` when the mutex holds an un-cancelled token — before any socket opens — and core's process-wide permit (arch §3.3) returns `Busy` if the two ever race. The token is cleared under the mutex when the run returns.
- **State model.** One `SubscriptionRef<AppState>` from Effect 4 (`bridge.ts`) is the single owner of UI state; `App.svelte` mirrors its change stream into a Svelte `readable` store, so `$app` re-renders on every update (`changes` emits the current value first, so no separate seed is needed). `AppState`: `modules`, `selectedId`, `edits` (per module), `phase` (`Idle` | `Running { completed, alive, total }` | `Done { summary }` | `Failed { message }`), `rows`, `showFiltered`, `identityPresent`, `notice` (an Effect `Option<string>`).
- **Boundary.** `bridge.ts` is the one place that talks to Rust — nothing else imports `@tauri-apps/api`. Every payload from Rust decodes through an Effect `Schema` at the boundary (`lib/schemas.ts` for declarations, `lib/bridge/schemas.ts` for events and commands), so a malformed message fails at the edge with a precise error rather than deep in a component; `Option<T>` fields arrive as `null` and decode into `Option` (`OptionFromNullOr`). A Rust field is snake_case on the wire (`resolved_default`, `confirm_command`, `wall_ms`). Options travel back as serde's externally-tagged enum: `{"Number": 512}`, `{"Text": "x"}`, `{"Bool": true}`, `{"List": [...]}`, each tagged by the option's declared kind. State edits run synchronously at the call site (`Effect.runSync`); a failed command or scan is folded into `Failed` or `notice` by `Effect.catch`.
- **Listeners live for the page's lifetime.** `init` subscribes the three event listeners once and never releases them. The comment in `bridge.ts` records why: an `Effect.scoped` there would unsubscribe as soon as `init` resolved, and every scan would then show `0 / 0` forever — a bug the first end-to-end drive of the real app found (§7).
- `selectModule` resets `phase` to `Idle` and `rows` to empty: **switching module discards the current results** (§8). `identityPresent` is refreshed after every `scan-done` and after every `run_command`.
- **No window-close handler.** Closing the window ends the process with the scan task still alive; a running scan is neither cancelled nor awaited (§8).
- No scan logic in the GUI: the GUI calls the same `ScannerModule`/`ProbeRunner` API the CLI does. Zero business rules in view code (render helpers are presentation only).

## 5. Keyboard & accessibility

- Every control is a native HTML element or a bits-ui primitive over one, so keyboard reach is the browser's: buttons, inputs, switches, checkboxes and selects tab and activate natively. Every focusable control shows a visible focus ring (`focus-visible:` ring utilities). The row **Copy** and **Export config** buttons are real `<button>`s with `aria-label`s.
- **Focus rings at full opacity.** The vendored shadcn primitives draw focus rings at full opacity, and the `--ring` token is darker than shadcn's default grey to keep headroom. The reason is in `app.css` and the commit that fixed it: at 50 % opacity the 0.708 grey measured 2.58:1 on white, and the rings themselves 1.46–1.98:1 — below the 3:1 of WCAG 2.4.11. At full opacity they measure 4.48–6.86:1 in both schemes.
- **24×24 row action buttons** (`size-6`, WCAG 2.5.8's 24 px minimum); they were 20×20 before the running app was measured. The switch and the checkbox already complied through their hit-area pseudo-elements.
- **Skip link to the results region.** The results table owns roughly 100 focus stops — a Copy and, on WARP, an Export button per row — so a keyboard user would tab through all of them to reach anything below. The header's **Skip to results** link is screen-reader-only until focused and moves focus to the results region, which carries `tabindex="-1"` and `role="region"` labelled by the results heading.
- **Results table semantics:** a real `<table>` with `scope="col"` headers, a screen-reader-only `<caption>` (`<module> results, N rows`), and a screen-reader-only `role="status"` line announcing `N rows[, M filtered hidden]` — an `aria-live` row count. The `Show filtered` checkbox is described by the hidden-count badge (`aria-describedby`).
- **Status not by colour alone:** the `torn-down` badge carries a warning icon (WCAG 1.4.1). The identity status (`registered` / `none`) is text.
- **Dialogs:** bits-ui's dialog content wraps a `FocusScope` with `trapFocus` and `loop` on by default — focus moves to the first tabbable on open, Tab cycles inside, and on close focus returns to the element focused before the scope opened — and Escape or a click outside closes it (both dialogs veto dismissal while their command runs). Forms submit with Enter (the identity dialog's **Save** is `type="submit"`). The content element itself is a bits-ui `div`, not a literal `<dialog>` (§2).
- **Labels and descriptions:** every option field has a `<label>` bound to its control and the declared help text as `aria-describedby`; the progress bar has `aria-label`; status counters are `role="status"`, errors `role="alert"`.
- There are no custom key bindings and no `Enter`-to-start shortcut: Start scan is a button reached by Tab. Nothing is mouse-only. A `svelte-sonner` `<Toaster>` is mounted at bottom-right but nothing ever raises a toast — no code path imports the toast API — so it is vestigial.

## 6. Platform

- Tauri 2 hosts the UI in the platform web view: WebView2 on Windows, WebKit on macOS and Linux. Default window 1100×760, minimum 760×520 (`crates/gui/tauri.conf.json`); identifier `dev.mahyartdb.cftool`. The window uses the OS's own title bar and controls; the crate's one platform attribute is `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]`, which hides the console window in release builds.
- Capabilities (`crates/gui/capabilities/main.json`) grant the `main` window exactly `core:event:default` and `dialog:allow-save` — events in, save dialog out, nothing else.
- **CSP:** `default-src 'self'`; `connect-src ipc: http://ipc.localhost`; `style-src 'self' 'unsafe-inline'`; `img-src 'self' data:`; `font-src 'self' data:`. The `connect-src` entry is required: without it Tauri's IPC falls back to `postMessage`, and the app cannot call commands reliably — a failure the first end-to-end drive of the real app found. `'unsafe-inline'` on `style-src` covers inline `style` attributes, which shadcn's components set (the vendored progress primitive, for one).
- Build: the frontend is a Vite build (`ui/dist`, `base: "./"` so it loads wherever the app is installed) that `tauri-build` embeds. Release builds need `--features cftool-gui/custom-protocol` or the app loads the dev server (`http://localhost:1420`); `tauri build` turns the feature on itself. A GUI build therefore needs Node as well as Rust, and CI builds the frontend before every Rust build (`06-qa.md` §1). The built UI is one 480 kB JS chunk and 84 kB of CSS (the acceptance record's build).
- `cftool-gui` is a binary, not a library, and is **not** published to crates.io by the release workflow; it ships in the GitHub release archives with `cftool`.
- The UI's build target is `chrome130` on Windows and `safari15` elsewhere (`vite.config.ts`), the two evergreen web views Tauri ships on; the app uses no API beyond them.

## 7. Testing

- The automated GUI tests are three Rust tests in `crates/gui/tests/gui_t.rs`, none of which drives the web view:
  - `g1_registry_exposes_both_modules` — the registry holds warp and cdn, each with a non-empty name, columns and options.
  - `g8_json_export_is_byte_identical` — `cftool_cli::export_json` over a fixture yields `"wall_time":1500` and `"module":"cdn"`.
  - `g8_csv_export_uses_declared_columns_and_lf` — `cftool_cli::export_csv` emits the declared headers, LF-only line endings and `12.125` float text.
  What the "parity" in the two `g8` names actually pins is the writer's format: both the "gui" and "cli" buffers are written by the same `cftool_cli::export_*` wrapper over core's writer, so the test compares one implementation with itself, not two independent frontend paths. The GUI has no CSV/JSON export of findings to compare against (§8).
- The GUI was verified by driving the real app: the actual WebView over CDP with Playwright during development — clicking every button, typing into every field and running real scans; the suite passed 37/37. That suite is **not in the repo**, so it is not a repo test and CI does not run it. The same drive found the `connect-src`, listener-lifetime and un-run-Effect bugs recorded in §4 and §6; the accessibility measurements in §5 were taken against the running app with axe-core 4.13.0 and computed contrast ratios (the commit record of `8195baa`).
- The GUI's `mock` cargo feature (`cftool-core/mock` + `cftool-warp/mock`) only swaps the identity for the scripted one; the GUI has no `--mock` flag, no script loader and no wired scripted probe source, so a GUI scan always performs real network probes. `npm run check` (`svelte-check`) covers the frontend's types; CI does not run it (`06-qa.md` §5).
- Live-window manual QA with real mouse and keyboard is part of the acceptance record (`docs/qa/acceptance-v1.md`, `06-qa.md` §6) — automated tests do not establish visual quality.

## 8. Non-goals and known gaps (GUI)

Designed but not built:

- No **Settings** view (§3.2) and no **About** view (§3.4).
- No `[gui]` config persistence: `theme`, `window` geometry and `last_module` are never read or written, and option edits are not saved when the app closes.
- No **CSV/JSON export of findings** — only the per-row client-config export (§3.5). `Copy CSV` / `Save CSV…` / `Save JSON…` do not exist.
- No **provisional rows** during a scan: the table shows `Probing…` until the scan ends (§4).
- No **window-close handler**: closing the window ends the process with the scan task (§4).
- **Switching module discards the current results** (`selectModule` resets `rows`; observed in the running app).
- No **theme switch** — the app follows `prefers-color-scheme` (§2).
- No **column sorting** and no **virtualization** — the table renders every row (§3.1).
- No multi-window or dock layouts, no chart views, no in-GUI config-file editing, no dynamic module discovery UI (modules are compile-time, arch §5).
