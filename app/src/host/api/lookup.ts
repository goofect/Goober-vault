// Search, links, tags, anchors, blocks and HTML sanitizing.

import { invoke } from "@tauri-apps/api/core";
import { read } from "../transport";
import type { Backlink, CitingNote, Hit, LinkSuggestion, LinkTarget, NoteAnchors, OutgoingLink, NoteBlocks, TagCount } from "../types";

export const lookupApi = {
  search: (query: string, limit = 200) => read<Hit[]>("search", { query, limit }),
  linkResolve: (target: string) => read<LinkTarget | null>("link_resolve", { target }),
  linkBacklinks: (path: string) => read<Backlink[]>("link_backlinks", { path }),
  /** The notes that cite a library work. */
  linkCitingNotes: (workId: string) => read<CitingNote[]>("link_citing_notes", { workId }),
  linkOutgoing: (path: string) => read<OutgoingLink[]>("link_outgoing", { path }),
  /** Notes to offer while typing `[[query`, by name or alias. */
  linkSuggest: (query: string, limit = 50) => read<LinkSuggestion[]>("link_suggest", { query, limit }),
  linkSuggestForNote: (currentNote: string, field: string, query: string, limit = 50) =>
    read<LinkSuggestion[]>("link_suggest_for_note", { currentNote, field, query, limit }),
  linkSuggestForProperty: (currentNote: string, field: string, query: string, limit = 50) =>
    read<LinkSuggestion[]>("link_suggest_for_property", { currentNote, field, query, limit }),
  /** Headings and block IDs of one note, for `[[Note#` and `[[Note#^`. */
  noteAnchors: (path: string) => read<NoteAnchors>("note_anchors", { path }),
  noteBlocks: (path: string) => read<NoteBlocks>("note_blocks", { path }),
  /** Note HTML made safe for `innerHTML` by the Rust sanitiser; keeps styling. One answer per fragment. */
  htmlSanitize: (fragments: string[]) => invoke<string[]>("html_sanitize", { fragments }),
  /** Indexed tags and their note counts. */
  tagList: () => read<TagCount[]>("tag_list"),
  /** Notes with the tag or a tag nested under it. */
  tagNotes: (tag: string) => read<string[]>("tag_notes", { tag }),
};
