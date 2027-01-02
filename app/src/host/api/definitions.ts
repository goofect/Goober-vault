// Declarations written from the app. A write names the file revision the person read, so a
// change made meanwhile is refused and kept.

import { invoke } from "@tauri-apps/api/core";
import { generation, read } from "../transport";
import type {
  Coverage,
  MigrationReport,
  RelationDefinition,
  RelationDraft,
  RelationRename,
  RelationSchemas,
  SchemaFile,
  TypeDraft,
  TypeMatch,
} from "../types";

export const definitionsApi = {
  /** One relation's answers as the definition file has them now. */
  relationDefinition: (name: string) => read<RelationDefinition>("relation_definition", { name }),
  /** The open folder's generation. A dialog keeps the one it opened in and writes with it. */
  vaultGeneration: () => generation,
  /** Saves a relation's answers. `expectedHash` is the revision that was read, or null.
   *  Refused if another folder was opened since `openedIn`. */
  relationDefine: (name: string, draft: RelationDraft, expectedHash: string | null, openedIn: number) =>
    invoke<RelationDefinition>("relation_define", { name, draft, expectedHash, generation: openedIn }),
  /** What RDF export has no term for and leaves out. Reads only. */
  mappingCoverage: () => read<Coverage>("mapping_coverage"),
  /** Every relation the folder declares or writes, with its declaration as JSON text. */
  relationSchemas: () => read<RelationSchemas>("relation_schemas"),
  /** Replaces one relation's declaration with the JSON object in `entry`. */
  relationSchemaSave: (name: string, entry: string, expectedHash: string | null, openedIn: number) =>
    invoke<RelationSchemas>("relation_schema_save", { name, entry, expectedHash, generation: openedIn }),
  /** Removes one declaration and its mentions in other relations. Notes are not changed. */
  relationSchemaDelete: (name: string, expectedHash: string | null, openedIn: number) =>
    invoke<RelationSchemas>("relation_schema_delete", { name, expectedHash, generation: openedIn }),
  /** Every schema file of the folder, with its text. */
  schemaFiles: () => read<SchemaFile[]>("schema_files"),
  /** Writes one schema file. No hash means a new file, which never replaces one. */
  schemaFileSave: (file: string, text: string, expectedHash: string | null, openedIn: number) =>
    invoke<SchemaFile[]>("schema_file_save", { file, text, expectedHash, generation: openedIn }),
  /** Moves one schema file to the schemas folder's `.deleted`. Notes are not changed. */
  schemaFileDelete: (file: string, expectedHash: string, openedIn: number) =>
    invoke<SchemaFile[]>("schema_file_delete", { file, expectedHash, generation: openedIn }),
  /** What renaming a relation would change in notes and declarations. Writes nothing. */
  relationRenamePlan: (from: string, to: string, openedIn: number) =>
    invoke<RelationRename>("relation_rename_plan", { from, to, generation: openedIn }),
  /** Writes the previewed rename. Refused if a fresh preview would differ. */
  relationRename: (reviewed: RelationRename, openedIn: number) =>
    invoke<MigrationReport>("relation_rename", { reviewed, generation: openedIn }),
  /** Writes a new type file and returns its path. An existing type is never replaced.
   *  Refused if another folder was opened since `openedIn`. */
  /** How many notes each rule takes now, by the same matching as a saved type. */
  typeMatchCounts: (rules: TypeMatch[]) => read<number[]>("type_match_counts", { rules }),
  typeDefine: (draft: TypeDraft, openedIn: number) =>
    invoke<string>("type_define", { draft, generation: openedIn }),
};
