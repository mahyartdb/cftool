# Design specifications

These documents describe cftool's internal design: how the engine, the two
scanner modules and the two frontends fit together, and why they are built the
way they are. They describe the product as shipped, and are updated with the
code.

They are **not** user documentation. To use cftool, read the guides in
[`docs/`](../), published at [mahyartdb.github.io/cftool](https://mahyartdb.github.io/cftool/).

| Document | Covers |
| --- | --- |
| [`00-vision.md`](00-vision.md) | What cftool is for, its principles, its hard limits, and what is out of scope |
| [`01-architecture.md`](01-architecture.md) | The workspace, the scan pipeline (plan → run → finalize), events, the result model, the module system, configuration, errors and budgets |
| [`02-warp-scan.md`](02-warp-scan.md) | The WARP scanner: endpoint pools, port discovery, the handshake probe, identity registration, tier-2 in-tunnel validation, config export |
| [`03-cdn-scan.md`](03-cdn-scan.md) | The CDN scanner: published ranges, sampling, the TCP and HTTP probes, filters, the download test |
| [`04-cli.md`](04-cli.md) | The command-line frontend: command surface, output formats, exit codes, the config file |
| [`05-gui.md`](05-gui.md) | The desktop app: the Tauri shell, the declaration-driven frontend, state, accessibility |
| [`06-qa.md`](06-qa.md) | How the project is verified: CI gates, the test suites, live tests, the mock scan |

Supporting material:

- [`../research/`](../research/) — the research the scanners were built from.
- [`../qa/acceptance-v1.md`](../qa/acceptance-v1.md) — the record of the v1 acceptance run.

## Reading order

Start with `00-vision.md` for the product's boundaries, then `01-architecture.md`
for the engine every part sits on. The module and frontend specs can be read in
any order after that; each opens with a `Depends on:` line naming what it
assumes.

## Conventions

- An **address** is one network address. An **endpoint** is an address and a
  port — the unit a probe measures. A **finding** is one endpoint that answered.
- A section reference such as `01-architecture.md §5` points at that document's
  section. Section numbers in the architecture and module specs are stable.
- Where the code does not do what a design intended, the document says so in a
  **Known defect** or **Not implemented** note rather than describing the
  intention as fact.

## Changing the design

A change that alters behaviour described here — a default, a limit, an exit
code, a result column, a flag — should update the relevant spec in the same
pull request, and the user guide that documents it. A spec that disagrees with
the code is a bug: fix whichever is wrong, and say which in the pull request.
