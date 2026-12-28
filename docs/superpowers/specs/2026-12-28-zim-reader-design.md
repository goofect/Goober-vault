# ZIM reader for the reference library

Date: 2026-12-28. Status: design, waiting for approval. Nothing is built.

## Intent

A user can add a ZIM file (the offline format used by Kiwix) as a reference work, then
search it, read it, and cite it like a folder or EPUB work. It works offline, the file is
never changed, and the app takes on no GPL code.

Approving this design is the owner acceptance that `docs/spikes/w8-zim-readers.md` waits
for.

## Goals

- Add a `.zim` file; read articles and their images in place, without extracting.
- Same search, suggestions, citations and sanitizer as other works.
- Bounded memory and hostile-input limits.

## Not in this version

- ZIM files with more than 2,000,000 articles and redirects (the current library limit).
  **The full English Wikipedia is refused.** Smaller selections and most other ZIMs fit.
- xz-compressed ZIMs and the pre-6.1 namespace layout (both used by old downloads). They
  are refused with a message saying so.
- Link-graph ranking, category filter, work grouping and priorities (rest of stage L3).
- The ZIM's own built-in search index. Writing ZIMs. Downloading ZIMs.
- Video, audio, and images whose path has no image extension.

## Constraints

- No GPL dependency. `tools/check-licences.mjs` must pass.
- `REQ-LIB-01`: the source is read-only. `REQ-LIB-04`: its content is untrusted.
- `INV-SYNC-02`: an unreadable or evicted file is unavailable, never empty or deleted.

## Approaches

1. **Own reader, about one module (picked).** Reads only what the library needs, with our
   limits and errors. Costs us the parsing code and its tests.
2. **`zim` crate (MIT/Apache).** Less code. It memory-maps the file, so a file that
   disappears can crash the app instead of being reported unavailable, and it brings in an
   unmaintained `memmap` and command-line-only dependencies.
3. **`libzim-rs` (new, pure Rust).** One visible author, no releases, licence unconfirmed.
4. **libzim, or a wrapper of it.** GPL. Excluded.

## Design

### Reading

New module `crates/library/src/source/zim.rs`, implementing the existing `Source` trait.

- Positioned reads of the open file. No memory map.
- Opening reads the header and MIME list only. It happens once per image shown, so it
  must stay cheap.
- An article is found by binary search over the path pointer list. No in-memory map.
- zstd and uncompressed clusters. The last decompressed cluster is kept.
- One new dependency: the `zstd` crate.

### Mapping to the library

| Library | ZIM |
|---|---|
| Entry and article | HTML entry in the content namespace, keyed by its path |
| Alias | redirect entry (the indexer already turns redirects into aliases) |
| Work name, language, attribution, source | metadata entries; license when present |
| Categories | page keywords, as for HTML files today |
| Image | entry read on demand, same extension list as today |

- `entries()` returns articles **in cluster order**. Every indexing pass then reads
  clusters in sequence and decompresses each once per pass.
- `article_from_html` keeps only links that end in `.md` or `.html`. ZIM links often have
  no extension, so the ZIM source must keep every non-image internal link.

### Change detection

Folder and EPUB works hash all their bytes. A ZIM can be tens of gigabytes, so its source
hash is BLAKE3 of the header, the checksum stored at the end of the file, and the file
size. A changed source hash re-reads every entry. A file altered in place that keeps its
old checksum is not noticed. `docs/encyclopedia-library.md` section 6 must say this.

### Limits and errors

| Case | Result |
|---|---|
| Stored checksum is not at the end of the file (partial download) | refused |
| Offset, length, count or index outside the file | refused; never a panic |
| More than 2,000,000 entries | refused |
| Article or image over 32 MiB, or compression ratio over 200 | that entry skipped |
| Cluster over 64 MiB decompressed | its entries skipped |
| Redirect loop | entry skipped |
| Unsupported compression or layout | work refused, saying why |
| Any I/O error on the file | work unavailable, index kept |

The 16 GiB archive limit does not apply: nothing is extracted and nothing reads the whole
file.

### Surfaces

- `SourceFormat::Zim`, regenerated bindings, `Source::open` accepts `.zim`.
- "Add ZIM…" beside "Add EPUB…" in the library manager.
- The size estimate shown when adding must come from the article count, not the file
  size, which is compressed and includes images.

### Tests and docs

- Tests build small ZIM files in code (entries `Alpha`, `Beta`, a redirect, an image, a
  hostile script). No third-party file is committed.
- A writer and reader written together can share a mistake. Before the requirement is
  marked `verified`, open at least two real downloaded ZIMs and compare article counts and
  a sample of articles with `zimdump`. Record this in the spike note.
- New requirement `LIB-11`, "ZIM works are read in place", in the rulebook; raise the LIB
  number in `tools/req-ids.json`; update `docs/encyclopedia-library.md`, `docs/status.md`
  and the spike note.

## Left to the builder

Internal types, parser layout, test writer shape, and the exact estimate figure.
