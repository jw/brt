# Using brt

brt is a terminal system monitor: it shows CPU, memory, disk, network and
process information, refreshed at a configurable interval.

## Installing and starting

```sh
cargo install brt
brt
```

Quit with `q`, `Ctrl-c`, `Ctrl-d` or `Ctrl-q`.

## Command-line options

```
brt [OPTIONS]
```

| Option | Meaning | Default |
|---|---|---|
| `-t`, `--tick-rate <FLOAT>` | Clock ticks per second (internal bookkeeping, such as timing out multi-key combos) | `1` |
| `-f`, `--frame-rate <FLOAT>` | Screen redraws per second | `30` |
| `-u`, `--update-rate <FLOAT>` | Data refreshes per second | from `update_ms` in the config (1000 ms, so `1`) |
| `-h`, `--help` | Print help | |
| `-V`, `--version` | Print the version | |

All rates must be positive, finite numbers; `0` or a negative value is
rejected at startup.

`--update-rate` is in refreshes per *second*, while the config's `update_ms`
is an interval in *milliseconds*: `--update-rate 2` is the same as
`update_ms = 500`. When both are given, `--update-rate` wins.

## Keys

| Key | Action |
|---|---|
| `q`, `Ctrl-c`, `Ctrl-d`, `Ctrl-q` | Quit |
| `Ctrl-z` | Suspend to the shell; resume with `fg` (not on Windows) |
| `Up` / `Down` | Move the process selection one row |
| `PageUp` / `PageDown` | Move the process selection one page |
| `r` | Reverse the process sort order (CPU% descending ↔ ascending) |
| `+` | Refresh less often (interval +100 ms) |
| `-` | Refresh more often (interval −100 ms, down to 100 ms) |
| `d` | Show or hide the debug panel (fps/tick readout plus recent logs; only when `debug = true`, see below) |
| `1` `2` `3` `4` `5` | Show or hide that numbered row (cpu/mem/disk/net/proc); hiding all five shows an about screen instead. Saved to `brt.toml` right away, so it's kept the next time you start brt |
| `m` | Enter move mode, to reorder the numbered rows |

The current refresh interval is shown in the CPU panel. The cpu, mem, disk,
net and proc panels each show their number as a small superscript digit in
their title, e.g. `²mem`.

A menu bar at the bottom of the screen reads `Options | Help | Move |
Quit`, with each item's key letter in red. `Move` and `Quit` are the `m`
and `q` keys above; `Options` and `Help` aren't implemented yet.

## Move mode

The five numbered rows — cpu(`1`), mem(`2`), disk(`3`), net(`4`),
proc(`5`) — can be reordered top to bottom. Press `m` to enter move mode:

| Key | Action |
|---|---|
| `1` `2` `3` `4` `5` | Pick up that row |
| `Up` / `Down` | Shift the picked-up row one slot, wrapping past the top/bottom instead of stopping there |
| `m`, `Enter`, `Space` | Drop the row and keep the new order |
| `Esc` | Cancel: drop the row and restore the order from before you pressed `m` |

The menu bar shows a hint in place of its usual `Options | Help | Move |
Quit` text while move mode is active. The debug panel and the menu bar
itself always stay at the bottom; only the five numbered rows move.

The resulting order is written to `brt.toml` as `component_order` and
`hidden_components` (see below) when you confirm with `m`/`Enter`/`Space`,
so it's kept the next time you start brt — hidden rows keep their own
position too, so showing one again later puts it back where it was.
Canceling with `Esc` writes nothing: any reordering done during that
move-mode session is discarded.

`m` does nothing with every numbered row hidden (so the about screen is
showing instead): there's nothing to pick up and move.

## Configuration

brt works without a configuration file. To change its defaults, create
`brt.toml` in the config directory:

| Platform | Config directory |
|---|---|
| Linux | `~/.config/brt/` |
| macOS | `~/Library/Application Support/com.jw.brt/` |
| Windows | `%LOCALAPPDATA%\jw\brt\config\` |

Set `BRT_CONFIG` to use another directory instead.

`brt.toml` only needs to contain what you want to change; everything else
keeps its built-in default. Top-level keys must come before any `[section]`.

### Settings

| Key | Meaning | Default |
|---|---|---|
| `update_ms` | Data refresh interval in milliseconds; must be greater than 0 | `1000` |
| `debug` | Log at debug level and enable the debug panel (`d`) | `false` |
| `component_order` | Top-to-bottom stacking order of the numbered rows: `1`=cpu, `2`=mem, `3`=disk, `4`=net, `5`=proc. Without `hidden_components` set, any number left out starts hidden, same as pressing its number key right after launch — e.g. `[1, 2, 5]` shows only cpu/mem/proc, in that order. Rewritten automatically (now listing all five, hidden ones included, each at its own position) whenever you hide/show a row or drop one in move mode | `[1, 2, 3, 4, 5]` |
| `hidden_components` | Which numbered rows start hidden. Unset (the default) means "derive from `component_order`: whatever it leaves out" (the shorthand above). Set it (even to `[]`) to instead treat `component_order` as the full order including hidden rows, each kept at its own position — this is the form brt itself writes, so a hidden row reappears where it was, even after a restart | unset |
| `move_highlight_color` | Border color of the row currently picked up in move mode | `"yellow"` |

If you're upgrading a `brt.toml` written before a numbered row existed
(e.g. before `net` was added as `4`, which pushed `proc` from `4` to
`5`), note that an old, shorter `component_order` (with no
`hidden_components` set) now hides whatever number it doesn't mention
— including `5`/proc, if your old list happens to only go up to the
old `4`. Add the missing number(s) back to the list, or press the
matching key, to show them again.

Recognized colors: `black`, `red`, `green`, `yellow`, `blue`, `magenta`,
`cyan`, `white`, their `"bright_"`-prefixed brighter variants (e.g.
`"bright_red"`), `"color(N)"` (0-255, an 8-bit palette index), `"rgb(R,G,B)"`
(each 0-255), `"#rrggbb"` hex, and `"default"` for the terminal's own color.
Color names are case-insensitive. An unrecognized value is rejected at
startup.

### Theme

Colors for panel borders, the bar/braille graphs, and the process list's
highlights live under `[theme]`, in the same color syntax as
`move_highlight_color` above. `brt.toml` only needs to list the colors
you want to change — any key you leave out keeps its built-in default,
the same as every other setting.

| Key | Meaning | Default |
|---|---|---|
| `cpu_box` | cpu panel's border color | `"#556d59"` |
| `mem_box` | mem panel's border color | `"#6c6c4b"` |
| `disk_box` | disk panel's border color | `"#6c5d4b"` |
| `net_box` | net panel's border color | `"#5c588d"` |
| `proc_box` | proc panel's border color | `"#805252"` |
| `proc_misc` | process list's pid/threads/memory/cpu-sparkline highlight | `"#0de756"` |
| `kill_confirm_bg` | process list's selected-row background | `"#d45454"` |
| `meter_bg` | a bar/braille meter's near-idle grey (load at or below 1%) | `"#404040"` |
| `gradient_low` | bar/braille gradient's low (green) end | `"#77ca9b"` |
| `gradient_mid` | bar/braille gradient's midpoint | `"#cbc06c"` |
| `gradient_high` | bar/braille gradient's high (red) end | `"#dc4c4c"` |

These border colors only apply while a panel isn't picked up in move
mode; `move_highlight_color` (above) still wins over `[theme]` while
it's picked up.

```toml
# A bluer cpu border, and a sharper red alarm color at high load.
[theme]
cpu_box = "#3a5f8a"
gradient_high = "#ff0000"
```

### Keybindings

Keybindings live under `[keybindings.<mode>]` — `home` for normal use,
`move` for [move mode](#move-mode) — and map a key to an action. Your
bindings are added to the defaults: you can bind an action to another key or
rebind a key, but a default binding you don't mention stays in place.

Key syntax: a key name in angle brackets, optionally with `ctrl-`, `alt-`
and/or `shift-` prefixes, such as `<q>`, `<ctrl-c>` or `<alt-enter>`. Named
keys are `esc`, `enter`, `tab`, `backtab`, `backspace`, `delete`, `insert`,
`space`, `left`, `right`, `up`, `down`, `home`, `end`, `pageup`, `pagedown`
and `f1` to `f12`. Chain keys for a sequence: `<g><g>`.

Actions: `Quit`, `Suspend`, `Up`, `Down`, `PageUp`, `PageDown`,
`ToggleProcessSortOrder`, `IncreaseUpdateInterval`, `DecreaseUpdateInterval`,
`ToggleDebug`, `EnterMoveMode`, `ExitMoveMode`, `MoveComponentUp`,
`MoveComponentDown`. `ToggleComponent` and `PickComponent` take the row
number as a value, e.g. `"<2>" = { ToggleComponent = 2 }`.

### Example

```toml
# Refresh twice a second and turn on the debug panel.
update_ms = 500
debug = true

[keybindings.home]
"<j>" = "Down"
"<k>" = "Up"
"<s>" = "ToggleProcessSortOrder"

[theme]
cpu_box = "#3a5f8a"
gradient_high = "#ff0000"
```

The built-in defaults are in [`.config/config.toml`](.config/config.toml).

## Logs

brt always writes a log file, `brt.log`, in its data directory
(`~/.local/share/brt/` on Linux; set `BRT_DATA` to use another directory).
The file is replaced on every start.

The log level is `info`, or `debug` when `debug = true`. Override it with
`RUST_LOG` or `BRT_LOG_LEVEL`, for example `BRT_LOG_LEVEL=trace brt`.

## Environment variables

| Variable | Effect |
|---|---|
| `BRT_CONFIG` | Directory to read `brt.toml` from |
| `BRT_DATA` | Directory to write `brt.log` to |
| `RUST_LOG`, `BRT_LOG_LEVEL` | Log level / filter (`RUST_LOG` takes precedence) |
