# Scan /proc for the process list on a dedicated OS thread, not a tokio task

* Status: accepted
* Date: 2026-12-08

## Context and Problem Statement

`ProcessesComponent` needs a fresh snapshot of every process under `/proc`
roughly 5 times a second. Reading and parsing `/proc/<pid>/stat` for every
process on the system is a synchronous, CPU-bound filesystem walk —
`procfs::process::all_processes()` makes no async-friendly promises about
how long it takes. The rest of `brt` runs on tokio (the terminal event
loop, the data-refresh clock, `App::run`). How should this scan be driven
without it blocking the UI?

## Decision Drivers

* A slow or large `/proc` scan must never stall rendering or input handling.
* The scan needs to run on its own cadence (`scan_interval_ms`,
  independent of the render loop) and survive the occasional failed read.
* Simplicity: this is one isolated, self-contained piece of work, not
  something that needs to compose with other async tasks.

## Considered Options

* A `tokio::task::spawn_blocking` task
* A plain `std::thread::spawn` loop with a `std::sync::mpsc` channel
* Do the scan inline on `Action::Update`, on the main task

## Decision Outcome

Chosen option: "a plain `std::thread::spawn` loop with a `std::sync::mpsc`
channel", because it needs no runtime cooperation at all — `processes_thread`
(`src/components/processes.rs`) just loops forever: scan, send the result
down an `mpsc::channel`, sleep for the current `scan_interval_ms`, repeat.
`ProcessesComponent::init` spawns it once and keeps the receiving half;
`Action::Update` drains whatever's arrived without ever blocking on the
thread. `spawn_blocking` would have worked too, but would still need the
same channel plumbing to get results back out, for no benefit over a
plain thread here since this work never needs to await anything or share
a tokio-specific resource.

### Consequences

* Good, because the scan's cost (CPU time, syscalls) is fully isolated
  from the async runtime — a slow scan degrades only `ProcessesComponent`'s
  own freshness, never the rest of the app.
* Good, because the thread's own sleep interval can be retargeted live
  from the main task via the shared `Arc<AtomicU64>` (`scan_interval_ms`),
  with no channel round-trip needed just to change the cadence.
* Bad, because this is one more concurrency primitive (`std::thread` +
  `std::sync::mpsc`) alongside tokio's own, rather than everything going
  through one async story — a reader has to know both.
