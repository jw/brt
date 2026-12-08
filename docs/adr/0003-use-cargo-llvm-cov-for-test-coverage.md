# Use cargo-llvm-cov for test coverage

* Status: accepted
* Date: 2026-12-08

## Context and Problem Statement

CI (`.github/workflows/brt.yml`) has a `coverage` job that needs some
tool to measure how much of `brt` its test suite exercises. Which Rust
coverage tool should `cargo make coverage` (see issue #9) wrap?

## Decision Drivers

* Must work in a plain `ubuntu-latest` GitHub Actions runner, no
  privileged container settings.
* Should produce `lcov`-format output, so results can later feed a
  service like Codecov without a format-conversion step.
* Low setup cost: installable via `taiki-e/install-action`, the same
  mechanism already used for `cargo-make` itself in this workflow.

## Considered Options

* `cargo-tarpaulin`
* `kcov`
* `cargo-llvm-cov`

## Decision Outcome

Chosen option: "`cargo-llvm-cov`", because it uses LLVM's own
source-based coverage instrumentation (`-C instrument-coverage`) via the
`llvm-tools` rustup component, which needs no `ptrace` access and so runs
cleanly in a standard container — `cargo-tarpaulin`'s default ptrace-based
mode is Linux-only and can be flaky or blocked under sandboxed/nested
containers, and `kcov` is unmaintained and requires its own separately
built binary with ptrace as well. `cargo-llvm-cov` emits `lcov` directly
(`cargo llvm-cov --lcov --output-path lcov.info`), which `Makefile.toml`'s
`coverage` task uses as-is, and CI already installs `llvm-tools` +
`cargo-llvm-cov` via `taiki-e/install-action` (`.github/workflows/brt.yml`),
so no new install mechanism was needed.

### Consequences

* Good, because the same `cargo llvm-cov` invocation works identically
  locally and in CI — no container-specific ptrace configuration to keep
  in sync.
* Good, because `lcov.info` is immediately usable by `codecov/codecov-action`
  (see the `coverage` job's "Upload to codecov.io" step) with no conversion.
* Bad, because source-based coverage instrumentation makes the
  instrumented build measurably slower than an uninstrumented one — fine
  for a CI job, but not something to run on every local `cargo test`.
