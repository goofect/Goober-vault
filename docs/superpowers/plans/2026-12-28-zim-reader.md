# ZIM Reader Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A user can add a `.zim` file as a reference work, search it, read it and cite it.

**Architecture:** `source/zim_file.rs` parses the container with bounded positioned reads. `source/zim.rs` implements the existing `Source` trait on top of it. The indexer is unchanged.

**Tech Stack:** Rust (`notes-library`, `notes-core`), `zstd` 0.14 (BSD-3-Clause), SolidJS.

**Spec:** `docs/superpowers/specs/2026-12-28-zim-reader-design.md`

## Global Constraints

- No GPL dependency. `node tools/check-licences.mjs` must print `licences ok`.
- One new dependency: `zstd = { version = "0.14", default-features = false }`. No memory map.
- Source files are only read. All content is untrusted: no panic, no unbounded allocation from a number in the file.
- Limits: 2,000,000 articles and redirects; article or image 32 MiB (`MAX_ENTRY_BYTES`); compression ratio 200 (`check_ratio`); cluster 64 MiB decompressed; redirect chain 50.
- zstd and uncompressed clusters only. Format 6.1 or later only.
- Any I/O error or evicted file is `Error::WorkUnavailable`. A bad offset or field is `Error::Malformed`.
- Neutral names in fixtures (`Alpha`, `Delta`). No third-party ZIM is committed.
- Write `LIB-11` without the requirement prefix until Task 4 adds it to the rulebook (the spec check fails otherwise).
- Commits: one line, no body or trailers, `git -c user.name=goofect -c user.email=335154754+goofect@users.noreply.github.com commit`. Never add `.claude/` or `.vscode/`. No push.

## ZIM layout (little-endian)

Taken from the `zim` 0.5.0 crate source (MIT/Apache).

| Part | Layout |
|---|---|
| Header, 80 bytes | magic `u32`=72173914 @0, major `u16` @4 (6), minor `u16` @6 (≥1), uuid 16 @8, entryCount `u32` @24, clusterCount `u32` @28, pathPtrPos `u64` @32, titlePtrPos `u64` @40 (ignored), clusterPtrPos `u64` @48, mimeListPos `u64` @56 (must be 80), mainPage `u32` @64, layoutPage `u32` @68, checksumPos `u64` @72 (must be file length − 16) |
| MIME list @80 | NUL-terminated strings, ends with an empty string; read at most 64 KiB |
| Path pointer list | entryCount × `u64` dirent offsets, sorted by (namespace byte, path bytes) |
| Cluster pointer list | clusterCount × `u64` cluster offsets |
| Dirent | mime `u16`, paramLen `u8`, namespace `u8`, revision `u32`; then content: cluster `u32`, blob `u32`; redirect (mime `0xffff`): target index `u32`; `0xfffe`/`0xfffd`: nothing. Then path NUL, title NUL (empty title means path). At most 64 KiB |
| Cluster | 1 info byte: low 4 bits 0 or 1 = none, 5 = zstd, anything else unsupported; bit `0x10` = 8-byte offsets. Then (after decompression) blobCount+1 offsets relative to the first offset, then the blobs. First offset ÷ offset size = number of offsets |
| Namespaces | `C` content, `M` metadata (`Title`, `Language`, `Creator`, `License`, `Source`) |

## Review Focus

1. ZIM file deleted, truncated or unplugged after it was added: the work is unavailable and its index stays. Test in Task 2.
2. Any corrupt byte in the file: an error, never a panic or hang. Test in Task 1.
3. A newer ZIM saved over the old path: entries are re-indexed and removed articles disappear. Test in Task 2.
4. Links to titles with a colon or percent-encoding (`./Alpha:_Beta`, `./Caf%C3%A9`): they resolve. Test in Task 2.
5. A redirect to an image or a missing entry: not listed, not counted as skipped. Test in Task 2.

---

### Task 1: Container reader

**Files:**
- Create: `crates/library/src/source/zim_file.rs`, `crates/library/tests/support/zim.rs`
- Modify: `crates/library/src/source.rs` (`mod zim_file;`), `crates/library/Cargo.toml`, `crates/core/src/vault.rs`, `crates/core/src/lib.rs`
- Test: unit tests in `zim_file.rs`

**Interfaces:**
- Produces, in `notes_core`: `pub fn content_evicted(metadata: &std::fs::Metadata) -> bool` (wraps `content_availability`).
- Produces, test writer (6.1, sorted dirents, pointer lists, 16-byte stand-in checksum = start of the BLAKE3 of the preceding bytes, so a content change changes it):

```rust
pub struct ZimWriter { pub minor: u16, /* .. */ }
impl ZimWriter {
    pub fn new() -> Self;                                  // version 6.1
    pub fn html(self, path: &str, title: &str, cluster: u32, body: &str) -> Self;   // namespace C, text/html
    pub fn file(self, namespace: u8, path: &str, mime: &str, cluster: u32, bytes: &[u8]) -> Self;
    pub fn redirect(self, path: &str, title: &str, target: &str) -> Self;           // both in C
    pub fn compressed(self, cluster: u32) -> Self;         // zstd; others are stored
    pub fn build(&self) -> Vec<u8>;
}
```

- Produces, reader (all `pub(super)`):

```rust
struct Dirent { namespace: u8, path: String, title: String, target: Target }  // lossy UTF-8
enum Target { Content { mime: u16, cluster: u32, blob: u32 }, Redirect(u32), Other }
impl ZimFile {
    fn open(path: &Path) -> Result<Self>;                  // header and MIME list only
    fn entry_count(&self) -> u32;
    fn mime(&self, id: u16) -> Option<&str>;
    fn dirent(&mut self, index: u32) -> Result<Dirent>;
    fn find(&mut self, namespace: u8, path: &str) -> Result<Option<Dirent>>;        // binary search
    fn resolve(&mut self, entry: Dirent) -> Result<Dirent>;                         // follows redirects
    fn blob(&mut self, cluster: u32, blob: u32) -> Result<Vec<u8>>;
    fn identity(&mut self) -> Result<String>;  // BLAKE3(header ‖ stored checksum ‖ file length)
}
```

- [ ] **Step 1: Branch and dependency**

Run: `git fetch origin && git switch -c claude/zim-reader origin/main`
Add `zstd` to `crates/library/Cargo.toml` with a comment naming licence and why. Run `node tools/check-licences.mjs`. Expected: `licences ok`.

- [ ] **Step 2: Write the writer and the failing tests**

In `zim_file.rs`: `#[cfg(test)] #[path = "../../tests/support/zim.rs"] mod writer;`. A helper writes `build()` to a temp file. Fixture: `Alpha` in compressed cluster 1, `Delta` in stored cluster 0, redirect `Delta_prime` → `Delta`.

| Test | Asserts |
|---|---|
| `reads_entries_from_stored_and_compressed_clusters` | `find(b'C',"Alpha")` and `"Delta"` blobs equal the bodies; `find(b'C',"Beta")` is `None`; `resolve` of `Delta_prime` has path `Delta` |
| `a_partial_download_is_refused` | last byte removed → `open` is `Malformed` |
| `old_layouts_and_xz_are_refused_by_name` | `minor = 0` → `UnsupportedSource` mentioning `6.1`; info byte of a cluster set to 4 → `UnsupportedSource` mentioning `xz` |
| `corrupt_bytes_are_errors_never_panics` | for every byte index, set `0xFF`, then open, read every dirent and every content blob, ignoring errors; the test finishes |
| `oversized_content_is_refused` | 33 MiB stored blob → `LimitExceeded`; 65 MiB compressed cluster of zeros → `LimitExceeded` |
| `a_redirect_loop_is_refused` | `A`→`B`→`A`: `resolve` is `Malformed` |
| `identity_changes_with_the_content` | two bodies of equal length give different `identity()` |

- [ ] **Step 3: Run to see them fail**

Run: `cargo test -p notes-library zim_file`
Expected: compile error, `ZimFile` not found.

- [ ] **Step 4: Implement `ZimFile` and `content_evicted`**

- Check `content_evicted` before opening; evicted is `WorkUnavailable`.
- One helper `read_at(pos, len)`: checked `pos + len <= file length` else `Malformed`; `seek` + `read_exact`, any I/O error `WorkUnavailable`.
- Dirent: read 512 bytes, grow to 64 KiB only if a NUL is missing.
- Keep one cluster: `last: Option<(u32, Option<Vec<u8>>)>` (`None` = it failed, do not retry).
- zstd: `zstd::stream::read::Decoder` with `.single_frame()`, read through `read_limited(_, 64 MiB, ..)`. Compressed size for `check_ratio` = next cluster pointer (or checksumPos) − start − 1.
- Stored clusters: read only the two offsets and the one blob.

- [ ] **Step 5: Run to see them pass**

Run: `cargo test -p notes-library zim_file`
Expected: 7 passed.

- [ ] **Step 6: Commit** `Read ZIM containers within the library's limits`

---

### Task 2: ZIM works in the library

**Files:**
- Create: `crates/library/src/source/zim.rs`
- Modify: `source.rs` (`SourceFormat::Zim` = `"zim"` in `as_str` and `parse`; `open`; `article_from_html`), `source/folder.rs`, `source/epub.rs`, `lib.rs` (`inspect`), `app/src/host/bindings/` (generated)
- Test: unit tests in `zim.rs`, `crates/library/tests/library.rs`

**Interfaces:**
- Consumes: `ZimFile`, `Dirent`, `Target`, `ZimWriter` from Task 1.
- Produces: `ZimSource::open(path: &Path) -> Result<Self>`; `article_from_html(html, article_id, dir, id_root, fallback_title, keep_link: fn(&str) -> bool)`. Folder and EPUB pass `paths::is_article_path`; ZIM passes `|p| paths::image_type(p).is_none()`.

Behavior:
- `entries(hash)`: namespace `C` only. HTML (`text/html` or `application/xhtml+xml`, parameters ignored) sorted by (cluster, blob), then redirects whose immediate target is HTML or a redirect. Skip paths that `paths::normalize` rejects or that hold `U+FFFD`. `key` = path, `hash` = `identity()` or empty, `size` = 0. Over `MAX_ENTRIES` → `LimitExceeded` (keep the loop in `entries_up_to(limit, hash)` so a test can use 1).
- `article_id` = `paths::article_id("", &normalized_path)`; `dir` = `paths::parent(path)`; `id_root` = `""`; fallback title = dirent title.
- A redirect's `ImportedArticle` has only `article_id`, `title`, `redirect_to`; it reads no cluster.
- HTML bytes are decoded lossily. `license` comes from the page, as for folders.
- `meta`: name = `M/Title` or file stem; `attribution` = `Creator`; `license` = `License`; `language` = `Language`; `source_url` = `Source` if `http(s)://`.
- `read_asset(path)`: entry in `C`, redirects followed.
- `source_hash` = `identity()`.
- `inspect`: for `Zim`, `source_bytes` = file length and `estimated_index_bytes` = entries × 8 KiB.
- `open`'s last message becomes `add a folder of Markdown or HTML files, an EPUB file or a ZIM file`.

- [ ] **Step 1: Write the failing tests**

In `zim.rs`:

| Test | Asserts |
|---|---|
| `links_keep_extensionless_colon_and_encoded_paths` | body links `./Delta`, `./Alpha:_Beta`, `./Caf%C3%A9`, `./_assets_/pic.png` → `outgoing_links` is exactly `Article("Delta")`, `Article("Alpha:_Beta")`, `Article("Café")` |
| `entries_follow_cluster_order_and_skip_dead_redirects` | `Zulu` in cluster 0 and `Alpha` in cluster 1 list as `Zulu`, `Alpha`, then redirects; redirects to the image and to nothing are absent |
| `too_many_entries_are_refused` | `entries_up_to(1, false)` on two articles → `LimitExceeded` |
| `invalid_utf8_html_is_still_read` | body bytes with `0xFF` → `read_article` is `Ok` |

In `tests/library.rs` (writer via `#[path = "support/zim.rs"]`), a `zim_work(root)` fixture: `M` `Title`=`Reference Three`, `Creator`=`Owner`, `License`=`CC BY 4.0`; `Alpha` (links `./Delta`, `<img src="./_assets_/pic.png">`, `<script>alert(1)</script>`), `Delta`, redirect `Delta_prime` titled `Delta prime`, image `_assets_/pic.png`.

| Test | Asserts |
|---|---|
| `a_zim_work_is_read_in_place` | status `Ready`, format `SourceFormat::Zim`, name, license, attribution, `article_count` 2, `skipped_entries` 0; `search("delta prime")` → `Delta`; `article(id,"Alpha").html` has `href="ref:reference-three/Delta"` and the `library-asset://` URL, no `script`; `asset(id,"_assets_/pic.png")` returns the bytes; `tree_hashes` unchanged |
| `a_replaced_zim_is_indexed_again` | rewrite without `Delta`, `resume`, `wait_idle` → `article_count` 1, search `Delta` finds no `Delta` article |
| `a_missing_zim_is_unavailable_and_keeps_its_index` | delete the file: `article` error code `work_unavailable`; `search("alpha")` still hits |

In `unsupported_sources_say_what_is_supported`, `archive.zim` now expects `malformed_source`.

- [ ] **Step 2: Run to see them fail**

Run: `cargo test -p notes-library`
Expected: compile errors for `ZimSource` and `SourceFormat::Zim`.

- [ ] **Step 3: Implement**

- [ ] **Step 4: Regenerate bindings and run**

Run: `cargo run -p notes-app --example export_host_bindings && cargo test -p notes-library && cargo clippy --all-targets -- -D warnings`
Expected: all pass; `SourceFormat.ts` is `"folder" | "epub" | "zim"`.

- [ ] **Step 5: Commit** `Add ZIM files to the library`

---

### Task 3: "Add ZIM…" button

**Files:**
- Modify: `app/src/features/library/LibraryManager.tsx`
- Test: `app/src/features/library/library.test.tsx`

- [ ] **Step 1: Failing test** `adds a ZIM file through the file dialog`: click the button `Add ZIM…`; `pickFile` was called with `"Add a ZIM file", ["zim"]`.
- [ ] **Step 2:** Run `cd app && npx vitest run src/features/library` — Expected: FAIL, button not found.
- [ ] **Step 3:** Extend `pick` to `"folder" | "epub" | "zim"`; add the button after `Add EPUB…`.
- [ ] **Step 4:** Same command — Expected: PASS.
- [ ] **Step 5: Commit** `Add a ZIM button to the library manager`

---

### Task 4: Requirement, docs and checks

**Files:** `docs/implementation-roadmap.md`, `tools/req-ids.json`, `docs/status.md`, `docs/encyclopedia-library.md`, `docs/spikes/w8-zim-readers.md`, the design doc (status line).

- [ ] **Step 1:** After `REQ-LIB-10` in the rulebook add `LIB-11 (with the usual prefix), titled "ZIM works are read in place"`. Text: "The library MUST read a ZIM file without extracting or changing it, within its limits, and MUST refuse what it does not support with the reason." Done when: `a_zim_work_is_read_in_place`, `corrupt_bytes_are_errors_never_panics` and `a_missing_zim_is_unavailable_and_keeps_its_index` pass, and two downloaded ZIM files match `zimdump` in article count and a sample of articles. Approval: approved. Set `"LIB": 11` in `tools/req-ids.json`.
- [ ] **Step 2:** `status.md`: `| LIB-11 (with prefix) | built | <the three tests>; the real-file comparison has not run |`.
- [ ] **Step 3:** `encyclopedia-library.md`: section 6, ZIM change detection uses header, stored checksum and size, and misses an in-place edit that keeps the checksum; section 16, replace the ZIM bullet with what is built and not built (design "Not in this version"). Spike note: status is "accepted and built", own reader.
- [ ] **Step 4:** Run `node tools/work.mjs check --changed origin/main`. Expected: exit 0.
- [ ] **Step 5: Commit** `Document the ZIM reader`
- [ ] **Step 6: Real files.** Needs two downloaded ZIMs and `zimdump`. Downloading is the user's call: ask. Until done the requirement stays `built`.
