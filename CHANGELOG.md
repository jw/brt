# Changelog

## 0.18.0 — 2027-01-01

- ✨ stop the net graph one column left of the stats box
- 🐛 fill a net graph's partial transition row toward its own baseline edge
- ✨ give the net box white bold border titles and split its graph at the centerline
- ✅ add format_bits_per_sec, a binary-scaled bit/s formatter for the net box
- ✨ give the net panel twice the flex weight of its sibling stat panels
- 🐛 forward register_config_handler from MenuBar to its nested battery component
- 🐛 braille_graph now shows a dot at 0% load too, matching btop

## 0.17.0 — 2027-01-01

- 📝 document the [theme] table and brt.toml overrides in USAGE.md (#15)
- 🎨 wire Theme into every bar/braille gradient, panel border, and the process list (#15)
- ✨ add a Theme color palette and [theme] defaults to config.toml (#15)
- ✨ color braille_graph dots grey below 1% load, then green-to-red by percentage
- ✨ braille_graph shows at least one dot for any nonzero percentage, not just a blank cell
- ♻️ simplify braille_graph's odd-count split, dropping the now-impossible unpaired-pair guard
- ✅ cover the 5-sample odd-count case: lone leading char, then two full pairs
- ✅ cover the 3-sample odd-count case pairing the two newest samples
- ✅ braille_graph's odd-count leftover sample is now the oldest, shown right-dot-only
- ✨ disable move mode when fewer than two rows are visible
- ✅ cover MenuBar::update forwarding Action::Update to its nested battery component (#121)
- 🐛 reverse mem panel bar gradient so green is low usage (left), red is high (right)
- 🐛 filter out AppImage self-mounts (/tmp/.mount_*) from the disk panel (#128)
- 🐛 pad disk panel's used/total text to a common width so every bar is the same length (#128)
- ✨ persist component_order and hidden_components on every hide/show, not just move mode
- ✨ cancel move mode with Esc (reverts order), confirm with Enter/Space (saves)
- ✨ allow hiding components via brt.toml's component_order (#131)

## 0.16.0 — 2026-12-31

- 🐛 make LogBuffer::write() trim against its own capacity, not the global constant (#104)
- 🔇 normalize tracing levels and message style across the codebase (#115)
- 🐛 fix PageUp/PageDown jumping one row short of a full page (#122)
- 📝 document brt as Linux-only for now (#119)
- 🐛 parse CLI args before touching the config/log filesystem, so --help/--version have no side effects (#89)
- ✅ decouple battery.rs's formatting/update logic from real hardware for testing (#117)
- 🐛 hide the menu bar's leading pipe when there is no battery to show
- ✨ add a net component (download/upload: current, top, total)
- 🔏 sign release binaries with Sigstore build provenance in upload-assets

## 0.15.0 — 2026-12-30

- 📝 fix brt.yml's clippy step name to match the task it actually runs (#95)
- 🔥 remove unused BRT_GIT_INFO env var from Makefile.toml (#96)
- 🐛 log and recover from battery manager/list errors instead of stopping the app (#85)
- 🔇 silence per-scan and per-keypress log noise (#88)
- 🐛 show the debug panel's most recent log lines instead of the oldest (#118)
- 🐛 log Action::Error via tracing::error! instead of silently dropping it (#87)
- 🐛 clamp initial update_interval_ms to MIN_UPDATE_INTERVAL_MS for an update rate above 2000 (#86)
- 🐛 fix parse_key_sequence's stray strip_prefix('>') to strip_suffix('>') (#83)
- ♻️ extract RowArrangement and Rates sub-structs out of App (#106)
- ♻️ store App's top-level components in one number-indexed array (#109)
- ✨ bind Ctrl-q to Quit
- ✨ fall back to home's keymap for Ctrl/Alt-modified keys unbound in the current mode (#111)
- ✨ show a MENU/MOVE/FILTER mode indicator in the menu bar (#110)
- ♻️ seed process scan interval from config.update_ms instead of a hardcoded default (#124)
- 🎨 wrap README screenshot img tag attributes
- 🖼️ update README screenshot to 0.14.2

## 0.14.2 — 2026-12-28

- ⬆️ bump lru, rustix, serde_json to fix RUSTSEC-2026-0253/0486/0649/0650/0659

## 0.14.1 — 2026-12-28

- ⏪ leave dtolnay/rust-toolchain unpinned so it keeps tracking latest stable/nightly
- 🔒️ pin GitHub Actions to commit SHAs across all workflows

## 0.14.0 — 2026-12-28

- 🐛 pass release notes/version through env instead of ${{ }} shell interpolation
- 🔖 Release 0.13.0 [skip release]
- 🔀 merge dependabot cargo bump (PR #112) into main
- 🔖 Release 0.12.0 [skip release]
- :arrow_up: Bump the cargo group with 3 updates

## 0.13.0 — 2026-12-28

- 🔀 merge dependabot cargo bump (PR #112) into main
- 🔖 Release 0.12.0 [skip release]
- :arrow_up: Bump the cargo group with 3 updates

## 0.12.0 — 2026-12-28

- 📝 document platform/hardware support gaps in DEVELOPMENT.md
- 💡 document MenuBar's move_hint field
- 💄 add a " | " separator before the interval control in the menu bar
- 🧹 drop stale "moved here from" asides in menu.rs doc comments

## 0.11.1 — 2026-12-26

- 🔧 use Tui's Deref to call clear() instead of tui.terminal.clear()
- 💡 explain why Ok(()) not _ guards update_rate_rx.changed()
- 🔧 name LOG_BUFFER_CAPACITY's unit: LOG_BUFFER_CAPACITY_LINES
- 💡 comment the named color behind each Color::Indexed in config.rs tests
- 🐛 reject an unparsable keybinding in brt.toml instead of panicking
- 🔇 allow cargo::unused_dependencies for the debug/release-only panic crates
- 🔧 use elevenbits as the ProjectDirs organization
- 🐛 make AppConfig::default's update_ms match config.toml's 1000
- 📝 document positive_range
- 🔧 rename positive_finite to positive_range
- 📝 document issue #15's theming scaffolding and a known syntax mismatch
- 📝 document the component-per-concept architecture and plan-first rule
- 📝 note that perf benchmarking is deferred until explicitly asked for
- 🐛 clamp the process table's selection when the list shrinks (#91)
- 📝 point Cargo.toml's documentation field at USAGE.md
- ♻️ replace lazy_static globals with std::sync::OnceLock
- ♻️ make braille_graph take a slice instead of &VecDeque (#98)

## 0.11.0 — 2026-12-23

- 💄 move the filter indicator beside the proc label
- ✨ wire the f key to editing the process filter
- ✨ show the process filter in the table's border
- ✨ filter the process list by a case-insensitive substring
- ✨ move the battery and update-interval readout to the menu bar
- 🔥 drop the clock from the cpu panel's top border
- ✨ show a centered clock on the menu bar

## 0.10.0 — 2026-12-22

- 🐛 stop move mode from picking up a hidden row
- ✨ let movable rows flex-fill the window when siblings are hidden
- ✨ gray out Move in the menu bar while the about screen is shown
- ✨ add a btop-style process sort-column cycler and visible reverse toggle
- 📝 document the accepted tick/frame/update rate range in --help
- ✨ show the brt logo and version when every row is hidden
- ✅ add no_table_visible helper for the all-rows-hidden state
- 🐛 bound tick/frame/update rate to 0.001..=10000 instead of Duration edge cases
- ➕ add brt braille logo asset

## 0.9.1 — 2026-12-22

- ⬆️ Bump the cargo group across 1 directory with 8 updates

## 0.9.0 — 2026-12-22

- 🐛 fix CI lint failures blocking the release (ambiguous doc link, typo)
- 📝 update README with a new screenshot
- 🐛 reject a tick/frame/update rate too small for Duration to represent
- 🐛 fix parse_style's split_at panic on Unicode that shrinks when lowercased
- 📝 add AGENTS.md consolidating jj, rust-pre-commit, and tdd skills
- ♻️ rewrite parse_color on the parse-style crate, switching to rich-style color syntax
- ➕ add the parse-style crate

## 0.8.0 — 2026-12-17

- 📝 document the menu bar and the debug panel's fps line
- ✨ show the fps/tick counter as the debug panel's first line
- ✨ replace the footer with a menu bar
- ✨ add the highlighted_key helper for menu-style key labels

## 0.7.0 — 2026-12-17

- 📝 document move_highlight_color
- ✨ highlight the picked row's border in move mode
- 🐛 fix wraparound in move mode to rotate, not swap with the far end
- 📝 document the numbered-row toggle and move mode
- 💾 persist the move-mode row order to brt.toml
- ✨ reorder the numbered rows with move mode
- ✨ toggle a numbered component's visibility with its number key
- ✨ add a red superscript number to each bordered component's title

## 0.6.1 — 2026-12-10

- :arrow_up: Bump the cargo group across 1 directory with 10 updates

## 0.6.0 — 2026-12-10

- 👷 Prefix Dependabot commits with ⬆️ and group cargo updates
- 📝 Add a usage guide
- ✨ Add update_ms to the config

## 0.5.5 — 2026-12-09

- 🐛 Fix Tui tests failing in CI by using a Fixed viewport instead of querying the real terminal size
- ✅ Add tests for logging init and the trace_dbg! macro
- ✅ Add tests for Component's default trait methods
- ✅ Add tests for App's event and action handling
- 🐛 Fix Tui's update-rate retargeting silently no-oping before start(), with tests

## 0.5.4 — 2026-12-08

- ♻️ Route the lint job's typo check through cargo make lint-typos, drop the unconfigured cargo-deny step

## 0.5.3 — 2026-12-08

- 🔧 Don't block coverage upload on Dependabot PRs (no CODECOV_TOKEN access)

## 0.5.2 — 2026-12-08

- 👷 Add a CodeQL workflow for Rust SAST and bump scorecard's upload-sarif to v4
- 🔧 Default brt.yml to read-only permissions, narrowed per job
- 🔧 Add Dependabot config for cargo and github-actions
- 📄 Add SECURITY.md pointing at GitHub private vulnerability reporting
- 📄 Add LICENSE (EUPL-1.2), matching Cargo.toml's declared license

## 0.5.1 — 2026-12-08

- 👷 Build upload-assets with cargo-zigbuild to fix the aarch64-gnu link failure
- ⬆️ Bump libc to 0.2.191 to fix the missing musl statx bindings

## 0.5.0 — 2026-12-08

- 🔥 Drop the uptime widget from cpu's top border
- ✨ Give CpuComponent a bordered per-core table, absorbing Header's clock/battery/uptime/interval controls
- ⬆️ Pin crate-ci/typos to v1.53.0 to drop the deprecated floating v1 tag warning
- 🖼️ Show the 0.4.0 screenshot in the README

## 0.4.0 — 2026-12-08

- ✨ Re-wire release-job classification to cargo-semantic-release 2.0.0-rc.1 (#59)

## 0.3.10 — 2026-12-08

- ⬆️ Bump actions/checkout and codecov/codecov-action to v7 to drop the Node 20 deprecation warnings

## 0.3.9 — 2026-12-08

- ⏪️ Revert cargo-semantic-release release-job integration, deprecate ADR-0004 (#59)
- 📝 Record ADR-0004 for the cargo-semantic-release release classification (#59)
- ✨ Classify release bumps with cargo-semantic-release instead of always patch (#59)
- 🚚 Move screenshots into docs/screenshots and update the README's (commented-out) image path
- 📝 Document the pyadr ADR workflow in a new DEVELOPMENT.md
- 🔨 Adopt pyadr for ADR lifecycle (propose/accept/reject/toc), renaming records to match
- 📝 Add ADRs for the process-scan thread, Component's default stubs, and coverage tooling (#56)

## 0.3.8 — 2026-12-08

- 🐛 Pin ossf/scorecard-action to v2.6.0 since the action has no floating v2 tag

## 0.3.7 — 2026-12-08

- ✨ Sort the process list by CPU% and add a key to reverse it (#37)
- ⬆️ Upgrade sysinfo to 0.40, adapting DiskComponent to its fallible Disks::new and Deref-based list access
- ✨ Publish coverage to Codecov and show a badge in the README
- 🐛 Add the missing coverage cargo-make task that CI's coverage job already calls
- 🔧 Add OpenSSF Scorecard workflow and README badge
- 🔨 Make pre-commit run only cargo make lint-style, leaving the full ci suite on pre-push
- ⚰️ Remove BrtProcess.ppid, the last dead field hidden by processes.rs's old allow(dead_code)

## 0.3.6 — 2026-12-06

- ✨ Add DiskComponent: a disks panel showing per-mount used/total/percent
- ✨ Add MemComponent: a mem panel showing Total/Used/Available/Cached/Free
- 🎨 Run cargo fmt on processes.rs
- 📝 Document ProcessesComponent
- ⚡️ Keep the process-scan thread's cadence in step with the user's configured update rate
- 📝 Document Header
- ⚰️ Remove Header's unused _interval field
- 📝 Document FpsCounter
- 📝 Document DebugPanel
- 📝 Document CpuComponent
- 📝 Document BatteryComponent
- ♻️ Replace config.json5 with config.toml and remove config.rs's dead code
- 📝 Document the Action enum and its variants
- 📝 Document logging::init and the module's purpose
- 📝 Document Tui/Event and narrow tui.rs's dead-code allow to mouse/paste
- 📝 Document what errors::init's panic hook does
- 🐛 Push the release commit to nightly as well as main
- ♻️ Drop redundant crate:: prefixes in main.rs

## 0.3.5 — 2026-12-06

- 👷 Automate patch-bump release: CHANGELOG, tag, crates.io, GitHub release, cross-built binaries
- 📝 Add the 0.3.4 screenshot to docs/ and README
- 📝 List the str::replace cleanup under 0.3.4 in CHANGELOG.md

## 0.3.4 — 2026-12-05

- ✨ Add a live-adjustable update interval shown after the battery block
- ✨ Add --update-rate CLI flag for the data-refresh interval
- ♻️ Refresh the battery on the same Action::Update cadence as CPU and processes
- ✨ Show CPU package temperature and power draw next to the load bar
- ✨ Replace the CPU load graph with a width-following gradient bar
- ✨ Show the CPU model name beside the Cpu% graph
- ♻️ Collapse two chained str::replace calls into one

## 0.3.3 — 2026-11-29

- ✨ Promote CpuComponent out of Footer into its own row
- ✨ Give App a single shared vertical layout; make the debug panel a collapsible row instead of a popup
- ✅ Add a test for LogBuffer's capacity trimming
- 🔥 Remove the dead Action::Help variant
- 🐛 Cache the battery::Manager instead of recreating it every tick
- 🐛 Only capture log lines into the debug-panel buffer when debug is enabled
- 🐛 Isolate config tests from the real BRT_CONFIG directory
- 🐛 Skip a failed /proc scan cycle instead of crashing the whole app
- 🐛 Reject non-positive --tick-rate/--frame-rate instead of panicking in the event loop
- ✨ Add a toggleable debug panel showing recent log output
- ✨ Wire the debug config setting to the log level
- ✨ Add a debug setting loaded from brt.toml
- ✨ Add a system-wide Cpu% gauge with history graph to the footer
- 🐛 Sample the per-process history graph once per second instead of every tick, and extract its Braille renderer into a shared module
- 🐛 Downgrade the missing-config-file log from error to info since built-in defaults are expected
- ✨ Widen the Cpu% averaging window to ~1s for much finer resolution than ~5% steps
- 🐛 Stop the scrollbar from overlapping and eating the last column's final character
- 🐛 Right-align the Cpu% column
- 🐛 Display Cpu% with one decimal place instead of two
- 🐛 Round elapsed time to whole kernel ticks so a fully-busy core reaches 100%
- ✨ Add a per-process CPU%-over-time Braille graph beside the Cpu% column
- ✨ Simplify --version to just the version, with the git describe suffix shown only when present
- 🐛 Clean up the panic handler: drop the duplicate release-mode trace and the Tui-constructing terminal restore
- 👷 Pin crate-ci/typos CI action to v1 instead of floating `@master`
