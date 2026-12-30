# CLAUDE.md

Instructions for AI agents working on this repo. Consolidates the `jj`, `rust-pre-commit`, and `tdd` skills.

## Version Control: jj (Jujutsu)

This repo uses jj colocated with git (`.jj/` alongside `.git/`). Use jj for all history operations; do not run mutating `git` commands (commit, rebase, checkout, reset, stash).

### House rules
- **Short changesets.** Each change does one thing. If a change mixes concerns, `jj split` it.
- **One-line descriptions, always.** Single line via `-m`. No body, no trailers, no co-authors, no AI attribution.
- **Gitmoji-prefixed.** Every description starts with a unicode gitmoji character matching the change's intent (see CONTRIBUTING.md and https://gitmoji.dev/).
- **Two long-lived bookmarks: `main` and `nightly`.** New work starts from and lands on `nightly`. Never move or push `main` without explicit user request.

### Everyday commands
| Goal | Command |
|---|---|
| Status / diff | `jj st`, `jj diff` |
| History | `jj log`, `jj log -r 'nightly::@'` |
| Describe current change | `jj describe -m "✨ one line"` |
| Finish change, start next | `jj commit -m "✨ one line"` |
| Start new change on top | `jj new <rev>` |
| Squash into parent | `jj squash` |
| Split a change | `jj split -m "✨ one line" <paths>` |
| Undo | `jj undo` |

### Flow
1. `jj git fetch`, then `jj new nightly`.
2. Make one small change; `jj commit -m "✨ one line"`. Repeat.
3. Clean up: `jj squash`, `jj absorb`, `jj split` so each change stays short.
4. Advance nightly: `jj bookmark set nightly -r @-`, then `jj git push --bookmark nightly` (only with user go-ahead).

### Safety
- Never use `git reset`, `git checkout`, `git stash` in a jj repo.
- Never push, and never move `main`, without the user's go-ahead.
- Before multi-step rewrites, note `jj op log -n 1` so it can be restored.

## Pre-commit Checks (Rust)

jj does not run git hooks. Run these checks explicitly before describing a changeset or pushing.

### Format
```sh
cargo fmt --all
cargo fmt --all -- --check   # must be clean
```

### Lint
```sh
cargo clippy --workspace --all-targets --all-features -- -D warnings
```
Fix warnings properly. Use `#[allow(...)]` only with a short justification comment.

### Project tasks
This repo uses `cargo make`. Run the full CI suite:
```sh
cargo make ci
```
Individual tasks: `cargo make lint-format`, `cargo make lint-typos`, `cargo make lint-docs`, `cargo make clippy`, `cargo make check`, `cargo make test`.

## Test-Driven Development (TDD)

Work in strict red → green → refactor cycles. One behaviour per cycle. Never write production code that no failing test asks for.

### Before the first cycle
- Run the existing suite once: `cargo make test` (or `cargo test`). Know the baseline.
- Break the request into behaviours, smallest first: happy path → edge cases → errors.

### The cycle
1. **Red.** Write exactly one test for the next behaviour. Name it after the behaviour. Run it; confirm it fails for the expected reason.
2. **Green.** Write the minimum production code to pass. Run the test, then the full suite.
3. **Refactor.** With everything green, clean up duplication. No behaviour changes. Run the suite after each step.
4. One short changeset per finished cycle: `jj commit -m "✅ one line"`.

### Rules
- Never edit, weaken, skip, or delete a test to make it pass.
- Never add `#[ignore]` or `.skip` without the user's go-ahead.
- Keep tests fast and deterministic: no real network, clock, or randomness.
- Test through public behaviour, not private internals.
- For a bug: first write a test that reproduces it and fails, then fix.
- Rust specifics: unit tests in `#[cfg(test)] mod tests` next to the code; async with `#[tokio::test]`; assert error variants with `matches!`.

### Test layout in this repo
Unit tests live inline in each source file's `#[cfg(test)] mod tests`. Key test files: `app.rs` (34 tests), `config.rs` (30), `components/processes.rs` (24), `components/cpu.rs` (23).

## Commit Message Convention

See CONTRIBUTING.md. Single line: gitmoji character + short description. No body, no trailers.

## Architecture: Components

Each UI concern is its own small `Component` (`src/components/`), and
components can nest — e.g. a process row's CPU% carries its own
history/sparkline subcomponent. `CpuComponent` (`src/components/cpu.rs`)
is the template: self-contained state, its own `Action::Update`
handling, and a Braille history graph via `src/components/graph.rs`.

Before implementing a new **top-level** component (e.g. a new stat
panel), use `EnterPlanMode` and write a plan first — don't jump straight
into exploring/implementing. A new component usually involves a design
choice (which data source/crate to use), multi-file wiring
(`src/components.rs`, `src/app.rs`, the new component file), and a
row-sizing decision (see Row Layout below) — exactly what planning is
for. Don't scaffold components speculatively or restructure broadly on
your own initiative; propose one small step at a time and let the user
drive sequencing and pick the next component.

## Architecture: Row Layout

`App::render` (`src/app.rs`) always lays out its rows (the 4 movable
panels, the debug panel, the menu bar) to use the *complete* terminal
window, with the menu bar always the last line — never leave unused
vertical space, and never strand the menu bar mid-screen.

Each row is sized by its own `Component::row_size() -> RowSize`
(`min`, `max: Option<u16>`, `percent`), combined by `layout_rows`. A
**movable row must never pin `max` to the same fixed value as `min`** —
that disables growth and, if its sibling rows are later hidden, leaves
dead space below it instead of filling the window. Instead:
- Compute `min` as today: the row's own natural/minimum content height.
- Set `max: None` and a non-zero `percent` (reuse
  `components::STAT_PANEL_FLEX_WEIGHT` unless there's a specific reason
  for a different weight, the way `ProcessesComponent` uses a much
  larger one so the process list keeps claiming most of the leftover
  space whenever it's visible).

With every movable row flexible this way, `layout_rows`'s existing
clamp-and-reflow pass naturally makes a lone visible row fill the whole
window, and multiple visible rows of equal weight split whatever's left
evenly (subject to each one's own `min` as a floor) — see
`src/app.rs`'s `a_lone_visible_stat_panel_fills_the_rest_of_the_window`
and `two_visible_stat_panels_split_the_rest_of_the_window_evenly` tests.

## Performance

No formal benchmarks exist yet. Don't add a `criterion` (or similar)
benchmark harness unprompted — the user wants real performance
benchmarking later, not now. When asked, `Action::Update` in
`src/components/processes.rs` (the per-tick process-list
refresh/filter/sort path) is the natural first target.

## Logging Conventions

`tracing` call sites (`info!`/`debug!`/`trace!`/`warn!`/`error!`) must
follow this, not whatever level/wording was convenient when a line was
written (see issue #115 and `DEVELOPMENT.md`'s "Logging" section for
the fuller rationale):

- **Level**: `error!` for failures affecting correctness/data loss.
  `warn!` for recoverable-but-notable conditions — never something that
  re-fires every tick for an otherwise-normal state (that's `debug!`,
  however the condition got there). `info!` for infrequent state
  transitions (startup, config load, mode changes). `debug!`/`trace!`
  for anything firing every tick/key/frame, or step-by-step internal
  narration.
- **Message style**: no trailing period; full sentences, not bare
  markers like `"Thing::init start"`; captured-identifier format args
  (`{err:?}`) over positional (`"...{:?}", err`).
- **Error formatting**: a raw external-crate/std error, or this crate's
  own `color_eyre::Result`'s `eyre::Report`, logs as `{:?}` (Debug) —
  for `eyre::Report` specifically, Debug gives the fuller multi-section
  report, more useful in a log file than Display's one-liner. An
  already-built `String` message logs as `{}`/`{message}` with no added
  `"Error: "` prefix (the log level already says `ERROR`).

## Architecture Decision Records

Non-obvious architectural decisions are recorded under `docs/adr/`, managed with `pyadr` (run via `uvx`). See DEVELOPMENT.md for the workflow.
