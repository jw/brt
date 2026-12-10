# Using brt

brt is a terminal system monitor: it shows CPU, memory, disk and process
information, refreshed at a configurable interval.

## Installing and starting

```sh
cargo install brt
brt
```

Quit with `q`, `Ctrl-c` or `Ctrl-d`.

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
| `q`, `Ctrl-c`, `Ctrl-d` | Quit |
| `Ctrl-z` | Suspend to the shell; resume with `fg` (not on Windows) |
| `Up` / `Down` | Move the process selection one row |
| `PageUp` / `PageDown` | Move the process selection one page |
| `r` | Reverse the process sort order (CPU% descending ↔ ascending) |
| `+` | Refresh less often (interval +100 ms) |
| `-` | Refresh more often (interval −100 ms, down to 100 ms) |
| `d` | Show or hide the debug panel (only when `debug = true`, see below) |

The current refresh interval is shown in the CPU panel.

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

### Keybindings

Keybindings live under `[keybindings.home]` and map a key to an action. Your
bindings are added to the defaults: you can bind an action to another key or
rebind a key, but a default binding you don't mention stays in place.

Key syntax: a key name in angle brackets, optionally with `ctrl-`, `alt-`
and/or `shift-` prefixes, such as `<q>`, `<ctrl-c>` or `<alt-enter>`. Named
keys are `esc`, `enter`, `tab`, `backtab`, `backspace`, `delete`, `insert`,
`space`, `left`, `right`, `up`, `down`, `home`, `end`, `pageup`, `pagedown`
and `f1` to `f12`. Chain keys for a sequence: `<g><g>`.

Actions: `Quit`, `Suspend`, `Up`, `Down`, `PageUp`, `PageDown`,
`ToggleProcessSortOrder`, `IncreaseUpdateInterval`, `DecreaseUpdateInterval`,
`ToggleDebug`.

### Example

```toml
# Refresh twice a second and turn on the debug panel.
update_ms = 500
debug = true

[keybindings.home]
"<j>" = "Down"
"<k>" = "Up"
"<s>" = "ToggleProcessSortOrder"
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
