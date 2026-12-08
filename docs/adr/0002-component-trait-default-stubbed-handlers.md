# Give every `Component` trait method a default no-op implementation

* Status: accepted
* Date: 2026-12-08

## Context and Problem Statement

`Component` (`src/components.rs`) is implemented by every top-level panel
(`Header`, `CpuComponent`, `MemComponent`, `DiskComponent`,
`ProcessesComponent`, `DebugPanel`, `Footer`, ...). It exposes seven
methods: `register_action_handler`, `register_config_handler`, `init`,
`handle_events`, `handle_key_event`, `handle_mouse_event`, `update`, and
`draw`. In practice, most components only care about `update` and `draw`
— `BatteryComponent` and `FpsCounter`, for instance, implement neither
`register_action_handler` nor any of the event handlers. Should
implementors be required to write out every method, or only the ones they
actually use?

## Decision Drivers

* Most components only need `update`/`draw`; the rest is noise to them.
* Adding a new component should require touching only what that
  component actually does, not boilerplate shared by every other one.
* `draw` is genuinely required of every component (there's no sensible
  default for "how does this render"), so it shouldn't get a default.

## Considered Options

* Default-stub every method except `draw`, which stays required
* Require every method to be implemented explicitly, every time
* Split the trait into a required "core" trait plus optional sub-traits

## Decision Outcome

Chosen option: "default-stub every method except `draw`, which stays
required", because it lets each component's `impl Component for X` read
as a short list of only the behavior that component actually has — see
`BatteryComponent` or `FpsCounter`, which implement just `update` and
`draw`. The defaults are genuine no-ops (e.g. `fn update(...) { let _ =
action; Ok(None) }`), not stand-ins that silently do the wrong thing, so
skipping a method is always safe. `draw` has no reasonable default and is
left as the trait's one required method, enforcing that every component
can actually render itself.

### Consequences

* Good, because adding a component that only needs `update`/`draw` (the
  common case) means writing exactly those two methods, nothing more.
* Good, because the defaults double as documentation of each hook's
  "do nothing" behavior, right at the trait definition.
* Bad, because a misspelled method name silently compiles as a new dead
  method instead of a missing trait-impl error, since nothing forces
  every method to be named exactly right to "count".
* Bad, because every default body includes a `let _ = ...;` line purely
  to appease Clippy's unused-parameter lint, rather than a plain `{}`.

## Links

* Considered splitting into sub-traits instead, which was rejected as
  more structure than this codebase's component count (under a dozen)
  currently justifies; revisit if the trait grows much larger.
