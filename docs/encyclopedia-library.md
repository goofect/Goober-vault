# Encyclopedia Library

This is the topic spec for the `LIB` rules of [the rulebook](implementation-roadmap.md#lib-encyclopedia-library).

Status: binding companion spec for workstream `W8`. The roadmap names it (D157). If it disagrees with the roadmap, the roadmap wins and this file is what gets reported as wrong.

Feature spec, draft 2. Draft 1 was written by the project owner; draft 2 adds the answers recorded in section 15 and the build notes in section 16. Choices made while drafting are tagged **(E#)** and collected in section 13. E1 to E10 are accepted (D157).

**Changes from draft 1**, so the spec agrees with the roadmap:

* The citation example uses neutral names (`AGENTS.md`, "Examples and fixtures").
* The reader pane "works with splits and docks". Draft 1 said "workspace modes", and the app has no modes (D8).
* The context for suggestions leaves out the `type` property. Code may name only the interop keys `tags` and `aliases` (invariant 10, D25). See section 16.

## 1. What it is, in plain language

You add encyclopedias (and similar reference works) to a **library**. The app reads them and builds a search index on your computer. When you are looking at a concept in your notes, a **Reference panel** shows the articles from your encyclopedias that best match it. You can open an article beside your note, hover a link to preview it, or insert a citation into the note.

Everything works offline. The encyclopedias are never modified, and nothing leaves your computer.

## 2. Goals and non-goals

**Goals**

- Add many encyclopedias in a few common formats and search all of them at once.
- Suggest relevant articles for the note, heading, or selection you are working in.
- Read articles inside the app and cite them from notes.
- Stay fast while indexing very large works, and never block typing.

**Non-goals (for now)**

- Web search, or fetching or downloading encyclopedias for you.
- Editing, annotating inside, or republishing the source works.
- Any hosted service. Matching is local by default.
- Importing PDFs directly (see section 5: a PDF is converted to a ZIM file first).

## 3. Principles

These follow the roadmap's invariants.

1. **Sources are read-only external content.** The app never changes an encyclopedia file.
2. **The library lives outside the vault**, in per-user app data, so gigabytes of reference material are not synced or stored in your notes (E1).
3. **Indexes are derived and rebuildable.** Deleting an index loses nothing; re-indexing restores it. Indexes are never written into the vault.
4. **Notes stay portable.** The only thing written to a note is what you explicitly ask for, as plain Markdown that still reads sensibly in any other editor (E3).
5. **Rust owns search, ranking, and parsing.** The renderer sends typed requests, never SQL.
6. **Local first.** Optional semantic matching, if enabled, runs on the device (E5).
7. **Untrusted content.** Reference works are treated as untrusted input throughout (section 10).

## 4. User experience

**Library manager**

- Add a work from a file or folder. Each work shows its name, format, article count, size, license and attribution info (when the source declares it), and indexing status.
- Enable or disable a work per vault. Remove a work to delete its index; the source file is never touched.
- Set a per-work priority so one encyclopedia can rank above another.
- Set a disk budget. Before indexing a very large work, the app shows the estimated index size and offers a lighter mode (titles, aliases, and lead paragraphs only).

**Reference panel (side panel)**

- Shows ranked articles for the current context: article title, which work it comes from, a short snippet, and chips explaining why it matched (title match, alias match, keyword match, linked from a top result).
- Actions per result: **Open beside**, **Insert citation**, **Insert excerpt**, **Pin**, **Dismiss**.
- Context defaults to the current heading and updates when the cursor has been idle for a moment. A toggle switches between "follow cursor", "whole note", and "selection only", and another turns suggestions off.
- Results from several works on the same topic group under one entry, with a per-work variant list.

**Reader pane**

- Article view with back and forward, in-article links that resolve inside the library, and images from the archive. Styled with the app's theme tokens, so it follows the pane's theme.
- Opens as a normal pane, so it works with splits and docks.

**Elsewhere**

- Hover preview of the lead paragraph on any reference link.
- Command palette: **Search encyclopedias…**, with filters for work and category.
- A "Related reference" section on a note is computed on demand; it is not stored in the note.

## 5. Sources and import

Each format has an importer that produces normalized article records:

```text
Article {
  work_id, article_id, title, aliases[], redirects[],
  lead,                // first paragraph, plain text
  body_text,           // plain text for search
  body_html,           // sanitized, for the reader
  categories[], outgoing_links[],
  source_ref,          // where to find it again in the source file
  license?, source_url?
}
```

| Phase | Formats | Notes |
|---|---|---|
| A | Folders of Markdown or HTML files; EPUB | Simplest; proves the whole pipeline |
| B | ZIM archives (the openZIM format used by Kiwix) | Large encyclopedias are commonly distributed this way; read in place, not extracted |
| C | Wikipedia XML dumps; dictionary-style formats | Bigger parsing effort |
| Converted | PDF | Not read directly: its text and figures are converted to a ZIM file, one article per page. No OCR |

A spike evaluates the available Rust ZIM readers and the libzim bindings before committing to one.

## 6. Indexing

**Storage**

- A small registry database (`library.sqlite`) lists works and their status.
- Each work gets its own index database in `library/<work-id>/index.sqlite`, so removing a work deletes one folder and a huge index never bloats the main one.
- Sources stay where they are by default (read lazily). Small works can optionally be copied into the library folder.

**Per-work index (sketch)**

```text
articles(id, title, norm_title, lead, categories_json, source_ref, license)
aliases(article_id, alias, norm_alias)         -- includes redirects
article_links(src_id, dst_id)                  -- link graph
article_fts  FTS5(title, aliases, lead, body)  -- BM25 ranking, snippet() for result text
index_meta(source_hash, index_version, passes_done)
```

**Passes (so search works early)**

1. Titles, aliases, redirects: title search works as soon as this finishes.
2. Lead paragraphs.
3. Full text.
4. Link graph and categories.

**Behavior**

- Runs on a background worker with a single writer per work. It is pausable, resumable after a crash or quit, and reports progress through typed events.
- Detects source changes by BLAKE3 hash and re-indexes only what changed. A bumped `index_version` triggers a rebuild. A ZIM file is not hashed whole: its hash covers the header, the checksum stored at its end and its size, so every entry is read again when it changes, and an edit in place that keeps the old checksum is not noticed.
- Normalization for matching: Unicode NFC, case folding, and diacritic folding. Originals are kept for display.
- A work can be searched while its later passes are still running.

## 7. Finding relevant articles

**1. Build the context** from what you are looking at: note title and `aliases`, tags, the current heading path, the selected text or current block, and the titles of notes it links to (one hop). The amount of text is capped.

**2. Generate candidates**

- Exact and normalized title or alias matches (strongest signal).
- BM25 full-text matches on key terms extracted from the context.
- Link-graph neighbors of the strongest candidates.
- Optional: vector similarity (see the semantic layer at the end of this section).

**3. Score** with a transparent weighted sum: title-match tier, normalized BM25, graph proximity, your pins and dismissals, and per-work priority. The "why matched" chips show the largest contributors. Weights live in config and can be tuned.

**4. Group and trim.** Group articles on the same topic across works; return the top N (default 8) with snippets.

**5. Stay current.** Each request carries a context revision. The UI discards results for outdated contexts, and the computation never runs on the UI thread, so typing is never blocked.

**Optional semantic layer (opt-in, local only).** Embed article leads with a local model and fuse vector and BM25 rankings. It is off by default because it adds indexing time and disk use. The setup screen states both before you enable it.

## 8. Integration with the vault

- **Citations are explicit and portable.** *Insert citation* writes a standard Markdown link with a visible label, for example `[Alpha, Reference One](ref:reference-one/alpha)`. In another editor it still reads as a labeled link. In the app it resolves to the article (E3).
- **Excerpts** insert as a block quote with an attribution line and the work's license note, only on explicit request and never in bulk (E9).
- **Pins and dismissals** are app-only data in the catalog by default, so notes are not cluttered (E4). A pin can be promoted to a citation explicitly.
- **Resolution.** `ref:` links resolve by work and article ID, falling back to title. The scheme may be in any case, and a `%` that starts no escape stays as written, both when a link is followed and when the index lists the notes that cite a work. If the work is removed or unavailable, the link shows as unresolved. The note is never modified.
- **Indexing citations.** Reference links are indexed in a separate `reference_links` table, so they do not change `backlink_count` or `in_degree_distinct` (E10). The reader lists the notes citing the open article's work, with the line of each citation. This allows queries like "notes that cite this work" and a possible `citation_count` formula.
- **Other tools.** Obsidian export keeps citations as ordinary links; `.notes-app/` data is omitted as usual.

## 9. Architecture and interfaces

- **Core crate `library`:** importers, per-work index writers, the query and ranking engine, and article retrieval.
- **Typed commands and events:** `library_add_work`, `library_list`, `library_set_enabled`, `library_remove_work`, `library_search`, `library_suggest`, `library_article`, and progress events (`LibraryEvent`). The renderer never sends SQL.
- **Reader:** article HTML is sanitized in the core and displayed in a sandboxed view (no scripts, strict CSP, no remote loads). Archive images are served through a library-scoped custom protocol.
- **Plugins (W4):** a default-deny `library.read` capability (search and article read only).
- **CLI (W5):** `notes ref add`, `notes ref works`, `notes ref search <terms>` and `notes ref suggest <note>`.
- **Panel and popovers:** built on the W1 slot, popover, and virtualized-list infrastructure. Result lists use bounded DOM rows.
- **Performance:** no numeric targets until representative hardware and a benchmark fixture exist, as in the roadmap. The requirement for now is behavioral: suggestions never block typing, and search works during indexing.

## 10. Security and licensing

- **Hostile input.** Archives and HTML are untrusted. Limits on decompression size and ratio, path-traversal checks inside archives, and sanitization that strips scripts, event handlers, and remote resources. Parsing runs with resource limits.
- **No network access** from the library at all.
- **Licenses vary:** some works are public domain, some require attribution or share-alike, some are proprietary. You are responsible for adding only works you have the right to use. The app shows each work's declared license, includes attribution when inserting excerpts, and never redistributes content.

## 11. Staging and roadmap fit

Workstream **W8** in the roadmap. Dependencies: Stage 2 (properties, aliases), Stage 3 (typed APIs and live-query pattern), W1 (panels, popovers, virtualized lists), W2a (tokens for the reader). Stage 4 is not required: suggestions read the open note's text from its live document when available and from the saved file otherwise.

| Stage | Scope | Exit criteria |
|---|---|---|
| L0 spike | Pick importers; index one representative encyclopedia; hand-label about 20 concept notes with their ideal articles; measure ranking quality (precision at 5) and index size and time | A written recommendation for formats, storage, and ranking weights |
| L1 | Library manager, folder and EPUB import, title and alias search, reader pane, palette search | Add a work, search it while it indexes, open and read an article |
| L2 | Context suggestions panel, citations, excerpts, hover previews, pins and dismissals | Suggestions follow context, never block typing, and discard stale results; citations round-trip |
| L3 | ZIM import, link-graph ranking, categories filter, multi-work grouping and priorities | Several large works searchable together |
| L4 | Optional local semantic search, plugin capability, CLI | Hybrid ranking beats BM25 alone on the L0 labeled set |

## 12. Test plan

- **Ingestion fidelity:** article counts match the source; titles normalize correctly; redirects become aliases; Unicode titles with accents and non-Latin scripts match as expected.
- **Hostile archives:** decompression bombs, path traversal, scripts and remote references in HTML, and malformed entries are all rejected or neutralized without crashing.
- **Indexing:** kill the process mid-index and verify it resumes; verify search works between passes; verify change detection and `index_version` rebuilds; verify disk-budget warnings and the lighter mode.
- **Ranking:** fixture notes with labeled relevant articles; a regression threshold set after the L0 baseline; checks that dismissals and pins change ranking as intended, and that grouping across works is correct.
- **Responsiveness:** stale-context results are discarded; suggestions never block the editor; result lists keep a bounded DOM.
- **Citations:** inserted links read as plain labeled links in another editor; they resolve in the app; they show unresolved when the work is removed, with the note untouched.
- **Removal and safety:** removing a work deletes its index and leaves the source and notes untouched; the library never writes into the vault.
- **Reader:** sanitized output contains no scripts or remote loads; theme tokens apply; keyboard navigation and accessibility work.
- **Gates:** generated bindings are current; Rust formatting, lints, and tests pass; frontend typecheck and tests pass.

## 13. Decisions (accepted, D157)

- **E1** The library lives in per-user app data, not in the vault, and can be shared across vaults with a per-vault enable.
- **E2** Source works are never modified.
- **E3** Citations are standard Markdown links with a `ref:` scheme and a readable label.
- **E4** Pins and dismissals are app-only by default.
- **E5** Semantic matching is opt-in, local, and off by default.
- **E6** Formats are phased; a PDF is added by converting it to a ZIM file, not read directly.
- **E7** The reader shows sanitized static content in a sandbox; no scripts.
- **E8** Suggestions default to the side panel, following the current heading, with an idle delay.
- **E9** Excerpts require an explicit action and carry attribution.
- **E10** Reference links are not counted in `backlink_count` or `in_degree_distinct`.

## 14. Open questions

- Which encyclopedias and formats do you have? This decides what Phase A must support first.
- Roughly how large is the collection, and how much disk are you willing to spend on indexes?
- Should the library be global across vaults, or separate per vault?
- Do you want semantic ("meaning-based") matching early, or is keyword and title matching enough to start?
- Are any of the works restricted by license in a way that limits excerpting?

## 15. Working answers (defaults until the owner answers)

These are defaults chosen so building could start. Each is a guess and can change without rework beyond what is named.

| Question | Working answer |
|---|---|
| Formats first | Phase A: folders of Markdown or HTML files, and EPUB. ZIM came after its reader spike. |
| Size and disk | No disk budget by default. A work whose estimated index exceeds the budget, once one is set, gets the warning and the lighter mode. |
| Global or per vault | Global, in per-user app data, with a per-vault enable (E1). |
| Semantic matching | Keyword and title matching first. The semantic layer stays off and unbuilt until L4. |
| License limits | Nothing is blocked by license. Every excerpt carries the work's declared license and attribution (E9). |

## 16. Build notes

Where the build fills a gap the sections above leave open. Each is reported, not decided; the owner confirms or changes it.

* **Crate.** The core crate is `crates/library` (package `notes-library`). It depends on `notes-core` for the Markdown parser, the HTML sanitizer, the SQLite version rule (D45), and the storage folder check (D50). It has no Tauri dependency and no network access.
* **IDs.** A work ID is a slug of the work's name, unique in the registry (`reference-one`, then `reference-one-2`). An article ID is the article's path inside the work without its extension (`topics/alpha`). Both are stable across re-indexing, so citations keep resolving. In a link, characters outside `A-Z a-z 0-9 - _ . / ~` are percent-encoded.
* **Redirects.** In a folder of HTML, a page whose only content is a `<meta http-equiv="refresh">` to another page becomes an alias of that page. Markdown files declare aliases with the `aliases` front matter key, which is one of the interop keys. It and `tags` are read as the vault index reads them: `aliases: Entry, First` is one alias, and `tags: item topic` is two tags.
* **Context.** `type` is left out of the context (invariant 10). Tags, aliases, the note title, the heading path, the selection or current block, and the names the note links to (`Caf%C3%A9.md` is `Café`, as in the index) are in it, capped at 4,000 characters.
* **Pins and dismissals (E4).** Stored per vault and note in the device-local library database for now, not in the vault catalog, because a new catalog event kind changes the synced catalog format. Moving them into the catalog is an open question for the owner.
* **Reference links (E10).** A `ref:` link is an external link to the vault index, so it never reaches `backlink_count` or `in_degree_distinct`. The notes that cite a work are listed from the separate `reference_links` table.
* **ZIM.** Built with the library's own reader: format 6.1 and later, zstd and uncompressed clusters, up to 2,000,000 articles and redirects, so the full English Wikipedia is refused. Images are shown when their path has an image extension. An article's ID is its full path, extension included, and its title is the file's own. Not built: xz and older layouts, and the file's own search index.
* **PDF conversion.** "Convert PDF…" writes `name.zim` beside the PDF: the text of each page as an article and a contents page. Each figure on a page (a drawing, chart or photograph) is drawn as a PNG, stored in the ZIM file under `img/` and shown where it stands in the page; the text drawn inside it, which the picture already shows, becomes its alternative text instead of a line in the article. Superscripts and subscripts are kept, and a fraction drawn with a bar reads as `numerator/denominator`. Tall brackets drawn in pieces, as the Elsevier math fonts draw them, read as ordinary brackets around one line; around several, as in a matrix or a set of cases, each row keeps its own line with its columns spaced. Nothing is said about what the rows mean, and brackets around rows already laid out read as single brackets. A table with lines ruled above and below it becomes an HTML table. One with a `Table 1` caption above it may hold long cells, and one that fills a sideways page may run on to the next without a last line. A table without ruled lines, or with one column, stays lines of text. A box or table ruled like a fraction can be read as one. Text turned sideways is read apart from the upright text, whichever there is more of first, and a slanted label along its own line. The single letter in the margin that marks a chapter's place in the alphabet is left out. Ligatures are spelled out. A typesetter's margin stamp is left out, and a word broken at the end of a line is joined when the book also writes it whole, or, where the file lost the hyphen, when the whole word is far commoner than one of its pieces. A space the typesetter marks as an unused hyphenation point is dropped. Wide letter spacing that is pulled back inside words reads as the space between them. Up to two lines set apart at the top or bottom of a page, such as a running head, are read first or last. Fonts that label their glyphs wrongly are read by what they draw: the Elsevier math, Greek, script and Cyrillic fonts, MathematicalPi, mislabelled Symbol fonts and TrueType copies of the TeX fonts. A font's declared encoding wins over the one inside its font file. A font nobody has a table for can still read wrongly. Figures are found by drawing each page with hayro, a renderer in Rust (MIT or Apache-2.0; the converter holds a second copy of the file while it runs). Shapes within 14 points of each other, and parts of one figure within 40, make a figure when they hold a picture of at least 1,600 square points, at least six curves or slanted lines over 40 by 30 points, at least two over 60 by 40, or bars: four or more boxes that stand on one line, or start from one, in three different lengths. Boxes of one size are the cells of a table, not bars. A page may be turned. A page that would take more than 150 million pixels at two pixels to the point is drawn smaller, and a picture over 32 MiB is left out, with its text kept as a line of text. Pictures are PNG at two pixels to the point and are not reduced further, so a book of photographs makes a ZIM file larger than the PDF (a 49 MB PDF gave 93 MB); the largest book tried, 380 MB, took 105 seconds and 4.6 GB of memory. Lines and boxes alone (a chart of straight horizontal and vertical lines, a diagram of boxes of one size) make a figure only when a line beginning `Fig.` or `Figure` stands within 40 points above or below them, since such drawings are as often a table. Limits: 1 GiB and 50,000 pages. The PDF is untrusted; a deliberately malformed one can still crash the app, because the parser can recurse without end.
* **Semantic layer.** Not built (E5, L4).
* **Also not built.** The `library.read` plugin capability (section 9), a "Related reference" section on a note (section 4; suggestions are in the Reference panel), the hover preview of a reference link (section 4; the core can already answer it), and copying a small work into the library folder (section 6). The reader is a tab of the library's drawer beside the workspace, not yet a pane that splits and docks.
