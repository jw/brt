# Development

## Architecture Decision Records

Non-obvious architectural decisions are recorded under `docs/adr/`
([index](docs/adr/index.md)), one file per decision, managed with
[`pyadr`](https://pyadr.readthedocs.io/) (run via `uvx`, no install needed):

```
uvx pyadr propose Split the transport protocol into its own crate
```
Writes a `docs/adr/XXXX-<slug>.md` skeleton from `docs/adr/template.md`
with status `proposed`. The `XXXX` placeholder stays until the decision
is actually settled — don't `accept` just to grab a number.

```
uvx pyadr accept -t docs/adr/XXXX-<slug>.md
uvx pyadr reject -t docs/adr/XXXX-<slug>.md
```
Assigns the next free ID, renames the file, sets the status/date, and
(`-t`) regenerates `docs/adr/index.md`. Run one only when the decision's
status genuinely changes.

To deprecate or supersede an accepted record, hand-edit its `Status:`
line (e.g. `superseded by [ADR-0004](0004-foo.md)`), then run
`uvx pyadr toc` to refresh the index.

```
uvx pyadr check-adr-repo
```
Sanity-checks filenames/slugs; worth running before merging a PR that
touches `docs/adr/`.
