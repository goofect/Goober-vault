// Mirrors the Rust types that cross the Host API (serde, snake_case). Keep in step with
// crates/core and app/src-tauri/src/lib.rs.

export type EntryKind = "folder" | "note" | "attachment";

export interface TreeEntry {
  id: number;
  path: string;
  name: string;
  depth: number;
  kind: EntryKind;
  parent: number | null;
}

export interface VaultInfo {
  root: string;
  name: string;
  folder_count: number;
  note_count: number;
  attachment_count: number;
  note_bytes: number;
  diagnostic_count: number;
  scan_ms: number;
}

export interface Revision {
  size: number;
  mtime_ms: number | null;
  hash: string;
}

export interface Rendered {
  path: string;
  html: string;
  bytes: number;
  render_ms: number;
  revision: Revision;
  lossy: boolean;
}

/** Source loaded on demand. Lossy text must be treated as read-only. */
export interface NoteSource {
  path: string;
  text: string;
  revision: Revision;
  lossy: boolean;
}

export type SaveOutcome =
  | { outcome: "saved"; revision: Revision }
  | { outcome: "conflict"; disk: Revision };

export type NoteState =
  | { state: "unchanged" }
  | { state: "changed"; disk: Revision }
  | { state: "missing" };

export type DiagnosticKind =
  | "unreadable_folder"
  | "unreadable_file"
  | "name_not_utf8"
  | "not_utf8"
  | "symlink"
  | "special_file"
  | "invalid_frontmatter"
  | "duplicate_block_id";

export interface Diagnostic {
  path: string;
  kind: DiagnosticKind;
  message: string;
}

export type HitKind = "name" | "text";

export interface Hit {
  path: string;
  kind: HitKind;
  line: number | null;
  snippet: string;
}

export interface Metrics {
  startup_ms: number | null;
  core_rss_bytes: number;
}

export interface HostError {
  code: string;
  message: string;
}

export interface LinkTarget {
  path: string;
  line: number | null;
  fragment_missing: boolean;
}

export type VaultEvent =
  | { type: "opened"; info: VaultInfo; index_rebuilt: string | null }
  | { type: "file_created"; path: string }
  | { type: "file_changed"; path: string; revision: Revision }
  | { type: "file_removed"; path: string }
  | { type: "file_renamed"; from: string; to: string }
  | { type: "note_saved"; path: string; revision: Revision }
  | { type: "index_updated"; added: number; changed: number; removed: number; renamed: number; full: boolean; ms: number }
  | { type: "diagnostics_changed"; count: number }
  | { type: "index_failed"; message: string };
