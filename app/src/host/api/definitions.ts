// Declarations written from the app. A write names the file revision the person read, so a
// change made meanwhile is refused and kept.

import { invoke } from "@tauri-apps/api/core";
import { generation, read } from "../transport";
import type { RelationDefinition, RelationDraft, TypeDraft } from "../types";

export const definitionsApi = {
  /** One relation's answers as the definition file has them now. */
  relationDefinition: (name: string) => read<RelationDefinition>("relation_definition", { name }),
  /** Saves a relation's answers. `expectedHash` is the revision that was read, or null. */
  relationDefine: (name: string, draft: RelationDraft, expectedHash: string | null) =>
    invoke<RelationDefinition>("relation_define", { name, draft, expectedHash, generation }),
  /** Writes a new type file and returns its path. An existing type is never replaced. */
  typeDefine: (draft: TypeDraft) => invoke<string>("type_define", { draft, generation }),
};
