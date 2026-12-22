# Give every movable row a flexible weighted row_size instead of a fixed max

* Status: accepted
* Date: 2026-12-22

## Context and Problem Statement

`App::render` lays out its 6 rows (the 4 movable panels ¹cpu/²mem/³disk/⁴proc,
the debug panel, the menu bar) via `layout_rows`, sized by each
`Component::row_size() -> RowSize` (`min`, `max`, `percent`). Only
`ProcessesComponent` reported a flexible size (`percent: 100, max: None`);
`CpuComponent`, `MemComponent`, `DiskComponent` all pinned `max` to the
exact same value as `min` (their own natural content height), so they
could never grow past it. This worked as long as the processes row
stayed visible — it was the one row absorbing whatever vertical space
was left over. But hiding it (`Action::ToggleComponent(4)`) left nothing
flexible: any still-visible stat panels stayed pinned at their natural
minimum, the remaining vertical space went unused, and the menu bar
ended up stranded mid-screen instead of pinned to the last line. How
should a movable row's size be reported so the app always fills the
complete terminal window, with the menu bar always the last line,
regardless of which rows are currently hidden?

## Decision Drivers

* The app must always use the complete terminal window — no unused
  vertical space, in any combination of hidden/visible movable rows.
* The menu bar must always render on the last line.
* The default appearance (all 4 rows visible) must not change: cpu/mem/
  disk keep their natural compact size, and the process list keeps
  absorbing the remainder, as today.
* Minimal, low-risk change: reuse existing layout machinery rather than
  add new layout logic.

## Considered Options

* Give every movable row's `row_size()` a flexible weight (`max: None`,
  non-zero `percent`) instead of pinning `max` to `min`
* Have `App::render` explicitly recompute each row's `Constraint`
  (`Fill` vs `Length`) based on which rows are currently hidden
* Leave `row_size()` alone and special-case "all slack goes to whichever
  single visible row is last in `component_order`" in `App::render`

## Decision Outcome

Chosen option: "give every movable row's `row_size()` a flexible
weight", because `layout_rows`'s existing clamp-and-reflow pass
(`src/app.rs`) already does exactly what's needed once every *visible*
row reports a non-zero `percent`: a lone visible row's `Fill` share
naturally claims 100% of the leftover space, and multiple equally
weighted visible rows split it evenly, each still floored at its own
`min`. `effective_row_size` already forces a *hidden* row out of the
flexible pool (`percent: 0`), so hidden rows never compete for the
leftover at all. No change was needed to `layout_rows` or
`effective_row_size` themselves — only `CpuComponent`, `MemComponent`,
and `DiskComponent`'s `row_size()` changed, from `max: Some(height),
percent: 0` to `max: None, percent: STAT_PANEL_FLEX_WEIGHT` (a new
shared constant, `src/components.rs`, equal across all three).
`ProcessesComponent`'s much larger existing weight (100) is unchanged,
so it still claims nearly all of the leftover whenever it's visible,
preserving today's default layout.

### Positive Consequences

* The fix is three one-line `row_size()` changes plus one shared
  constant — no new layout algorithm, no new `Action`, no app-level
  branching on which rows are hidden.
* The invariant ("always fill the window, menu bar last") now holds for
  *any* combination of hidden/visible movable rows, not just the ones
  originally reported.
* Documented in `AGENTS.md`/`CLAUDE.md` as a standing rule: any future
  movable row's `row_size()` must follow the same `max: None` + weighted
  `percent` pattern, so the invariant doesn't quietly regress.

### Negative Consequences

* The weight values (`STAT_PANEL_FLEX_WEIGHT = 1` vs. the process list's
  `100`) are a magic ratio relied on to keep the *default* appearance
  unchanged (cpu/mem/disk's naive `Fill(1)` share is reliably far below
  their `min` whenever the process list is also visible, so the clamp
  always pins them back to their natural size) — correct today, but an
  implicit assumption a future component could accidentally violate by
  picking a competing weight.

## Links

* Builds on [ADR-0002](0002-give-every-component-trait-method-a-default-no-op-implementation.md)'s `Component` trait, which `row_size()` is part of.
