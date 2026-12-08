# Classify release bumps with cargo-semantic-release

* Status: accepted — re-applied, pinned to the `2.0.0-rc.1` prerelease
  published to crates.io to unblock this while `2.0.0` itself is still
  pending review at
  [cargo-semantic-release#42](https://github.com/8-bit-hunters/cargo-semantic-release/pull/42).
  Bump the pin once a stable `2.0.0+` lands.
* Date: 2026-12-08

Technical Story: #59

## Context and Problem Statement

`.github/workflows/brt.yml`'s `release` job bumps the patch version by a
hardcoded `+1` on every push to `main`, regardless of what actually
changed — a docs-only or formatting-only push gets a full release just
like a feature or breaking-change commit does. The project already
follows a gitmoji commit convention (`CONTRIBUTING.md`) that implies a
real semver intent per commit (✨ minor, 🐛 patch, 💥 major, ...). How
should the release job derive the right bump, instead of always patch?

## Decision Drivers

* The bump size should reflect what actually changed, not always patch.
* A push whose commits don't warrant any release (e.g. only 📝/🎨) should
  not force one anyway.
* Minimal new surface: reuse an existing, maintained tool rather than
  hand-rolling gitmoji-to-semver classification logic in bash.
* Must not disturb the release job's other established behavior: the
  `[skip release]` commit-message convention and the `CHANGELOG.md`
  generation (neither of which the candidate tool provides itself).

## Considered Options

* Hand-roll gitmoji classification in the existing bash step
* `cargo-semantic-release`'s own CLI commit/tag/push flow, used as-is
* `cargo-semantic-release version --noop`, used only to compute the next
  version, keeping every other step of the release job unchanged

## Decision Outcome

Chosen option: "`cargo-semantic-release version --noop`, used only to
compute the next version", because it gets the real major/minor/patch
classification (and the existing "Cargo.toml bumped by hand without a
tag yet" edge case, handled natively as a catch-up tag) from a tool that
already has it, confirmed by reading its source directly
(`src/changes.rs::define_action_for_semantic_version`,
`src/command/version.rs::next_version`) — including confirming that its
default commit classifier matches this repo's literal Unicode gitmoji
(✨🐛💥) out of the box, since it resolves both a commit's leading
character and each configured tag to the same canonical `Gitmoji` value
before comparing (`src/repo/commit/gitmoji.rs`). Using the CLI's own
commit/tag/push flow directly was rejected: it writes a hardcoded
`:bookmark:`-shortcode commit message with no `[skip release]` marker
and touches only `Cargo.toml` (not `Cargo.lock`/`CHANGELOG.md`), which
would break this repo's commit-message convention and its CI-recursion
guard. `--noop` makes no filesystem or git changes at all, so the
existing bash steps (version write, `Cargo.lock` refresh, changelog,
commit, tag, push, `cargo publish`, GitHub release) stay exactly as they
are, just driven by a real "next version" instead of a hardcoded `+1`.

### Consequences

* Good, because a release's size now matches what actually changed,
  with no new classification logic to maintain by hand.
* Good, because a push with nothing release-worthy since the last tag
  (e.g. only docs/formatting commits) now correctly skips the release
  entirely — no bump, no tag, no crates.io publish, no GitHub release —
  gated by a new `should_release` job output threaded through to the
  dependent `upload-assets` job.
* Bad, because the release job gains a new build-time dependency
  (`libgit2-dev`, `pkg-config`, `libssl-dev` via `apt-get`, then
  `cargo install cargo-semantic-release`) that wasn't needed before —
  the tool isn't vendored, so it links against system libgit2.
* Bad, because this couldn't be fully dry-run in this environment (no
  `sudo`/apt access in the sandbox this was implemented in) — the first
  real push to `main` is the actual end-to-end test of the install step.

## Links

* Addresses #59
