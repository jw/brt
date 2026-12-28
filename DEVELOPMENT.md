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
