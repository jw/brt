# Development

## Architecture Decision Records

Non-obvious architectural decisions are recorded under `docs/adr/`
([index](docs/adr/index.md)), one file per decision, managed with
[`pyadr`](https://pyadr.readthedocs.io/) (run via `uvx`, no install needed):

```
uvx pyadr propose Split the transport protocol into its own crate
```
Writes a `docs/adr/XXXX-<slug>.md` skeleton from `docs/adr/template.md`
with status `proposed`. The `XXXX` placeholder stays until the decision
is actually settled — don't `accept` just to grab a number.

```
uvx pyadr accept -t docs/adr/XXXX-<slug>.md
uvx pyadr reject -t docs/adr/XXXX-<slug>.md
```
Assigns the next free ID, renames the file, sets the status/date, and
(`-t`) regenerates `docs/adr/index.md`. Run one only when the decision's
status genuinely changes.

To deprecate or supersede an accepted record, hand-edit its `Status:`
line (e.g. `superseded by [ADR-0004](0004-foo.md)`), then run
`uvx pyadr toc` to refresh the index.

```
uvx pyadr check-adr-repo
```
Sanity-checks filenames/slugs; worth running before merging a PR that
touches `docs/adr/`.

## Platform Support

There's no stated cross-platform goal yet (tracked in
[#119](https://github.com/jw/brt/issues/119)); this section just
records the current, as-found state.

**Cross-platform already**, via crates with their own
Linux/macOS/Windows backends:
- `disk.rs` — `sysinfo::Disks`
- `battery.rs` — `battery::Manager`

**Linux-only today**, via direct `/proc`/`/sys` reads (the `procfs`
crate has no non-Linux implementation) or a Unix-only crate:
- `cpu.rs` — `/proc/stat`, `/proc/cpuinfo`, `/proc/loadavg` via
  `procfs`; temperature/power via `/sys/class/hwmon` and
  `/sys/class/powercap` (see Hardware Support below)
- `mem.rs` — `/proc/meminfo` via `procfs`
- `processes.rs` — `procfs::process::all_processes` for the process
  list; `uzers::get_user_by_uid` (Unix-only) for the owning user's name

On macOS/Windows, each read above fails, is logged, and the affected
panel just shows its all-zero/empty default state forever — no crash,
but no data either, and nothing tells the user why.

**What's needed for Windows/macOS support:** replace the `procfs`-based
reads in `cpu.rs`/`mem.rs`/`processes.rs` with `sysinfo`-based
equivalents (`sysinfo` already covers CPU, memory, and process info
cross-platform, and is already a dependency via `disk.rs`), and replace
`uzers`'s process-owner lookup with `sysinfo`'s own (cross-platform)
user-id-to-name resolution. The hwmon/powercap sensor paths in `cpu.rs`
have no cross-platform equivalent in `sysinfo` and would need their own
per-OS approach, or stay Linux-only with that explicitly documented as
a known gap.

## Hardware Support

What's actually implemented per CPU vendor/platform, all in `cpu.rs`:

| Feature | Intel | AMD | ARM / other |
|---|---|---|---|
| Usage %, load average | ✅ (vendor-agnostic, `/proc/stat`) | ✅ | ✅ (once Platform Support's Linux-only gap is addressed) |
| Model name shortening (`short_model_name`) | ✅ | ✅ (documented shortcut: picks the last digit-bearing token, which gives the wrong substring for some AMD model strings) | ❌ (`/proc/cpuinfo` uses different keys on ARM; explicitly out of scope for now) |
| Temperature | ✅ (`coretemp` hwmon driver, "Package id 0" label) | ✅ (`k10temp` hwmon driver, "Tctl" label) | ❌ (any other hwmon driver name is skipped entirely — no generic fallback) |
| Power draw (watts) | ✅ (`intel-rapl:` under `/sys/class/powercap`) | ❌ (no RAPL-equivalent exposed under `powercap`; not implemented) | ❌ |

Every "❌" above degrades gracefully (the field just stays unset/blank,
per `cpu.rs`'s existing error handling), never a crash.

## Logging

`src/logging.rs` sets up `tracing` to always write `brt.log` at `INFO`
by default (`DEBUG` with `--debug`), plus an in-memory `LogBuffer` the
debug panel reads from. Before #115, the actual `info!`/`debug!`/
`warn!`/`error!` call sites had no consistent rule: some per-tick/
per-key chatter logged at the default-visible `INFO` level while a
conceptually identical line nearby was `DEBUG`, and message wording
(trailing punctuation, `{:?}` vs `{}`, bare markers like
`"Thing::init start"`) varied call site to call site — whatever was
convenient when each line was written, not a deliberate choice.

The convention adopted to fix that (CLAUDE.md's "Logging Conventions"
section states it as a short directive; this is the fuller reasoning):

- Anything that fires on every tick, keypress or frame has no business
  at `INFO` or above by default — even a condition that's genuinely
  worth flagging (e.g. `battery.rs` finding no battery hardware) stops
  being "notable" once it re-fires every single update tick forever on
  a perfectly normal battery-less desktop. There's no rate-limiting/
  log-once infrastructure in this codebase; such a condition goes to
  `debug!` instead, rather than adding that infrastructure.

  ```rust
  // Before: WARN, every single Action::Update tick, forever, on any
  // desktop with no battery — not a one-off, not actually "notable".
  warn!("Unable to find any batteries");

  // After: still logged (visible with --debug), just not at the
  // default level.
  debug!("Unable to find any batteries");
  ```

  Two per-keypress `info!` calls in `processes.rs::jump()` collapsed
  into one `debug!` line the same way, dropping the trailing periods
  along with the level:

  ```rust
  // Before: two INFO lines per navigation keypress.
  info!("Move {} steps in [{}..{}] when current location is {}.",
      steps, 0, length, location);
  // ...
  info!("New location is {}.", new_location);

  // After: one DEBUG line, no trailing period.
  debug!("Jumped {steps} steps from row {location} to row {new_location} of {length}");
  ```

- `error!`/`warn!` stay reserved for failures and genuinely one-off,
  worth-seeing-by-default conditions — this crate doesn't de-duplicate
  repeated errors either, so a persistent real failure (e.g.
  `battery.rs`'s `Err` branch, a permissions problem) is accepted to
  keep logging every tick at `error!`; that's a separate, larger
  de-duplication concern, not addressed here.
- `color_eyre::Result`'s `eyre::Report` logs with `{:?}` (Debug), not
  `{}` (Display) — color-eyre overrides `Report`'s `Debug` impl to be
  the rich multi-section report (the same one a bubbled-up `main()`
  error prints on exit), while `Display` is just the top-level message.
  Raw external-crate/std error types follow the same `{:?}` choice,
  since most don't implement a particularly readable `Display` either.

  ```rust
  // app.rs: `err` here is an `eyre::Report` (from `save_component_order`,
  // a `color_eyre::Result`) — logged with `{err:?}`, not `{err}`, for
  // the fuller report.
  warn!("Failed to save component_order to brt.toml: {err:?}");

  // processes.rs: `err` here is a raw `procfs::ProcError` — same `{err:?}`
  // choice, and the message follows the dominant "Failed to …" phrasing
  // used across cpu.rs/mem.rs/disk.rs/net.rs's own error sites.
  error!("Failed to list processes: {err:?}");

  // errors.rs: a `message: String` that's already fully composed gets
  // no added "Error: " prefix — the log level already says ERROR.
  error!("{}", strip_ansi_escapes::strip_str(msg));
  ```
