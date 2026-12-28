// The Encyclopedia Library (W8). Kept out of `host` so these calls load with the library
// drawer instead of the entry bundle; only `features/library/` imports them.

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  ArticlePreview,
  ArticleView,
  LibraryEvent,
  Mark,
  ReferenceSuggestRequest,
  SearchRequest,
  SearchResult,
  SourceEstimate,
  Suggestions,
  WorkInfo,
} from "../types";

export const LIBRARY_EVENT = "library://event";

export const libraryApi = {
  /** Every work, with whether the open vault uses it. */
  libraryList: () => invoke<WorkInfo[]>("library_list"),
  /** What adding a folder or EPUB would take, before anything is indexed. */
  libraryInspect: (path: string) => invoke<SourceEstimate>("library_inspect", { path }),
  libraryConvertPdf: (path: string) => invoke<string>("library_convert_pdf", { path }),
  /** Adds a source and queues it for indexing; `light` skips body text. */
  libraryAddWork: (path: string, light: boolean) => invoke<WorkInfo>("library_add_work", { path, light }),
  /** Uses or stops using a work in the open vault. */
  librarySetEnabled: (workId: string, enabled: boolean) => invoke<void>("library_set_enabled", { workId, enabled }),
  librarySetPriority: (workId: string, priority: number) => invoke<void>("library_set_priority", { workId, priority }),
  librarySetLight: (workId: string, light: boolean) => invoke<void>("library_set_light", { workId, light }),
  /** Bytes the indexes may use; null removes the limit. */
  librarySetDiskBudget: (bytes: number | null) => invoke<void>("library_set_disk_budget", { bytes }),
  libraryPause: (workId: string) => invoke<void>("library_pause", { workId }),
  /** Resumes indexing, which also checks the source for changes. */
  libraryResume: (workId: string) => invoke<void>("library_resume", { workId }),
  /** Removes the work's index; the source files are never touched. */
  libraryRemoveWork: (workId: string) => invoke<void>("library_remove_work", { workId }),
  librarySearch: (request: SearchRequest) => invoke<SearchResult>("library_search", { request }),
  /** Reference suggestions for a note; `revision` comes back so stale answers can be dropped. */
  librarySuggest: (request: ReferenceSuggestRequest) => invoke<Suggestions>("library_suggest", { request }),
  /** Pins or dismisses an article for one note; null clears the mark. */
  libraryMark: (path: string, workId: string, articleId: string, mark: Mark | null) =>
    invoke<void>("library_mark", { path, workId, articleId, mark }),
  libraryArticle: (workId: string, articleId: string) => invoke<ArticleView>("library_article", { workId, articleId }),
  /** A short preview of a `ref:` link, or null when it names nothing. */
  libraryPreview: (href: string) => invoke<ArticlePreview | null>("library_preview", { href }),
  /** A Markdown link that cites the article. */
  libraryCitation: (workId: string, articleId: string) => invoke<string>("library_citation", { workId, articleId }),
  /** The article's lead as a block quote with its citation and license. */
  libraryExcerpt: (workId: string, articleId: string) => invoke<string>("library_excerpt", { workId, articleId }),
  /** Indexing progress and status changes. */
  onLibraryEvent: (handler: (event: LibraryEvent) => void): Promise<UnlistenFn> =>
    listen<LibraryEvent>(LIBRARY_EVENT, (event) => handler(event.payload)),
};
