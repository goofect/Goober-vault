# W8 — ZIM reader evaluation

Status: **accepted and built** (2026-12-28): the library's own reader, without a GPL
dependency. See `docs/superpowers/specs/2026-12-28-zim-reader-design.md`. The comparison
with downloaded ZIM files and `zimdump` has not run. What follows is the research that led
there; it predates the build.

## What a reader must do

Read the ZIM header, MIME list, URL and title pointer lists, directory entries
(articles and redirects) and clusters compressed with zstd (current files) or xz
(older files), lazily and with bounded memory: Wikipedia ZIMs are tens of gigabytes.
The importer then feeds entries through the same passes as folder and EPUB sources,
with the same hostile-input limits (entry size, ratio, path rules) and the same Rust
sanitizer.

## Options

| Option | Licence | Notes |
|---|---|---|
| `zim` crate 0.5.0 (crates.io, published 2026-07-20) | MIT or Apache-2.0 | Pure Rust reader over a memory map; zstd and xz. Pulls CLI-only dependencies into the library (clap, indicatif, pbr, rayon, stopwatch) and uses `memmap` 0.7, which is unmaintained. Few downloads; one maintainer. |
| `libzim-rs` (Codeberg, arthrp) | check before use | Pure Rust, targets ZIM 6.3+; maturity and licence not yet checked. |
| openzim `libzim` (C++) through FFI | GPL (reported in distribution packaging; verify) | Reference implementation, used by Kiwix. A GPL dependency would change the app's licence terms, and adds a C++ build to every platform. |
| Own reader in `crates/library/src/source/zim.rs` | the app's | The format is documented and small for reading only: header, pointer lists, dirents, clusters. Needs `zstd` (and `xz2` or `lzma-rs` for old files), both widely used. Most work, most control over limits. |

## Recommendation

Write the reader in the library crate (last row), using `zstd` and a pure-Rust xz
decoder, and read the file through bounded reads rather than a memory map so a
cloud-evicted file fails as unavailable instead of faulting (INV-SYNC-02). Use the
`zim` crate's source and the openZIM format description as references and as a
differential test oracle on small public ZIM files. Do not take a GPL dependency
without the owner's decision.

Open questions for the owner: whether a GPL reader is acceptable at all, and which
public ZIM file to use as the L3 fixture (it must be small and freely licensed).

Sources: [zim on lib.rs](https://lib.rs/crates/zim), [zim on docs.rs](https://docs.rs/zim),
[libzim-rs](https://codeberg.org/arthrp/libzim-rs), [openzim Zimlib](https://openzim.org/Zimlib),
[Debian libzim copyright](https://sources.debian.org/src/libzim/9.2.3-1.1/debian/copyright).
