// The Host API client: the only module that talks to Tauri. Every screen goes through
// `host`, so the renderer behind it can be swapped without touching the screens.
//
// `host` is one object, assembled from one API per feature in `./api/` (matching the
// Rust command modules in `app/src-tauri/src/commands/`). Screens keep calling
// `host.<method>`; the split only decides which file a method lives in. Three exceptions:
// `./api/canvas`, `./api/identityLinks` and `./api/concepts` are not spread into `host`, so their calls stay
// out of the entry bundle; the lazily loaded screens import them directly.

import { shellApi } from "./api/shell";
import { vaultApi } from "./api/vault";
import { editorApi } from "./api/editor";
import { catalogApi } from "./api/catalog";
import { propertiesApi } from "./api/properties";
import { viewsApi } from "./api/views";
import { draftsApi } from "./api/drafts";
import { lookupApi } from "./api/lookup";
import { filesApi } from "./api/files";
import { blocksApi } from "./api/blocks";
import { schemasApi } from "./api/schemas";
import { extensionsApi } from "./api/extensions";
import { collabApi } from "./api/collab";
import { definitionsApi } from "./api/definitions";
import { overlayApi } from "./api/overlay";

import type { HostError, SavedViewSort } from "./types";

export type * from "./types";

export type ViewBlockTargetInput =
  | { kind: "live"; note_id: string; rev: number; block_ordinal: number };
export type ViewBlockRunInput = {
  path: string;
  target: ViewBlockTargetInput;
  sort: SavedViewSort[] | null;
  cursor: string | null;
  page_size: number;
};
export type ViewBlockSaveInput = {
  path: string;
  target: ViewBlockTargetInput;
  sort: SavedViewSort[] | null;
  name?: string;
};

export const host = {
  ...shellApi,
  ...vaultApi,
  ...editorApi,
  ...catalogApi,
  ...propertiesApi,
  ...viewsApi,
  ...draftsApi,
  ...lookupApi,
  ...filesApi,
  ...blocksApi,
  ...schemasApi,
  ...extensionsApi,
  ...collabApi,
  ...overlayApi,
  ...definitionsApi,
};

/** Words for any error the host returns, or anything else thrown. */
export function errorText(e: unknown): string {
  if (e && typeof e === "object" && "message" in e) return String((e as HostError).message);
  return String(e);
}
