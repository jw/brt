<div align="center">

  <img src="https://github.com/jw/brt/blob/main/docs/brt.svg?raw=true" width="20%" alt="brt"/>

This is going to be btop in rust.

**Linux-only for now.** cpu/mem/processes read Linux's `/proc`
filesystem directly (the `procfs` crate's own build script refuses to
compile on anything else); disk and battery already use cross-platform
crates. A cross-platform rewrite of the `/proc`-based panels is planned,
but hasn't started — see [#129](https://github.com/jw/brt/issues/129).

[![Crate Badge]][Crate] [![Deps.rs Badge]][Deps.rs] [![OpenSSF Scorecard Badge]][OpenSSF Scorecard] [![Codecov Badge]][Codecov]

  <img src="https://github.com/jw/brt/blob/main/docs/screenshots/screenshot-0.14.2.png?raw=true" 
       width="100%" 
       alt="brt screenshot"/>

See [USAGE.md](USAGE.md) for command-line options, keys and configuration.

</div>

[Deps.rs Badge]: https://deps.rs/repo/github/jw/brt/status.svg?style=flat-square
[Deps.rs]: https://deps.rs/repo/github/jw/brt
[Crate Badge]: https://img.shields.io/crates/v/brt?logo=rust&style=flat-square
[OpenSSF Scorecard Badge]: https://api.scorecard.dev/projects/github.com/jw/brt/badge
[OpenSSF Scorecard]: https://scorecard.dev/viewer/?uri=github.com/jw/brt
[Codecov Badge]: https://codecov.io/gh/jw/brt/graph/badge.svg
[Codecov]: https://codecov.io/gh/jw/brt
[Crate]: https://crates.io/crates/brt
