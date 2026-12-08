# Architecture Decision Records

One file per decision, [MADR](https://adr.github.io/madr/)-style. Copy
`template.md` for a new one.

* [0001](0001-scan-processes-on-a-dedicated-os-thread.md) — Scan /proc for
  the process list on a dedicated OS thread, not a tokio task
* [0002](0002-component-trait-default-stubbed-handlers.md) — Give every
  `Component` trait method a default no-op implementation
* [0003](0003-coverage-tooling-cargo-llvm-cov.md) — Use cargo-llvm-cov for
  test coverage
