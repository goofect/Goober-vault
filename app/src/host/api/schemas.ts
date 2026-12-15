// Schema status, adoption and constructors.

import { invoke } from "@tauri-apps/api/core";
import { read } from "../transport";
import type { ConstructorSelection, SchemaOutcome, SchemaStatus } from "../types";

export const schemasApi = {
  schemaStatus: () => read<SchemaStatus[]>("schema_status"),
  constructorSelection: (schemaHints: string[]) => read<ConstructorSelection>(
    "constructor_selection",
    { schemaHints },
  ),
  constructorSchemaHints: (sourcePath: string, editorPosition: number) => read<string[]>(
    "constructor_schema_hints",
    { sourcePath, editorPosition },
  ),
  constructorCreate: (schemaId: string, title: string) => invoke<string>(
    "constructor_create",
    { schemaId, title },
  ),
  schemaAdoptActive: (
    schemaId: string,
    expectedActiveHash: string | null,
    expectedWorkingHash: string | null,
  ) => invoke<SchemaOutcome>("schema_adopt_active", {
    schemaId,
    expectedActiveHash,
    expectedWorkingHash,
  }),
  schemaKeepWorking: (
    schemaId: string,
    expectedWorkingHash: string | null,
    competingHeads: string[],
  ) => invoke<SchemaOutcome>("schema_keep_working", {
    schemaId,
    expectedWorkingHash,
    competingHeads,
  }),
};
