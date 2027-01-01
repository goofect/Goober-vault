// The inspector, app values and property patches.

import { invoke } from "@tauri-apps/api/core";
import { read, localToday } from "../transport";
import type { AppPropertyRestore, AppPropertyState, AppPropertyWrite, PropertyInspector, PropertyKey, PropertyMoveOutcome, PropertyMoveRequest, PropertyPatch, PropertyTarget, Revision, SaveOutcome, SourceEdit } from "../types";

export const propertiesApi = {
  propertyInspector: (path: string, line?: number, target?: PropertyTarget) =>
    read<PropertyInspector>("property_inspector", { path, line: line ?? null, target: target ?? null, today: localToday() }),
  appProperty: (entity: string, key: string) => read<AppPropertyState>("property_app", { entity, key }),
  setAppProperty: (entity: string, key: string, value: unknown, expectedHeads: string[]) =>
    invoke<AppPropertyState>("property_app_set", { entity, key, value, expectedHeads }),
  setAppProperties: (entity: string, writes: AppPropertyWrite[]) =>
    invoke<AppPropertyState[]>("property_app_set_batch", { entity, writes }),
  /** Undo or redo of app-only values on an open note (D98): head-checked as one batch. */
  restoreAppProperties: (entity: string, restores: AppPropertyRestore[]) =>
    invoke<AppPropertyState[]>("property_app_restore", { entity, restores }),
  resolveAppProperty: (entity: string, key: string, present: boolean, value: unknown, competingHeads: string[]) =>
    invoke<AppPropertyState>("property_app_resolve", { entity, key, present, value, competingHeads }),
  /** Prepares a Markdown property change against an open session's current document. A
   *  null result means the disk no longer has the inspector's base revision. */
  propertyPatchPreview: (path: string, base: Revision, source: string, target: PropertyTarget, key: string, patch: PropertyPatch) =>
    invoke<SourceEdit[] | null>("property_patch_preview", { path, base, source, target, key, patch }),
  propertyPromote: (path: string, base: Revision, target: PropertyTarget, key: string, expectedHeads: string[]) =>
    invoke<SaveOutcome>("property_promote", { path, base, target, key, expectedHeads }),
  propertyDemote: (path: string, base: Revision, target: PropertyTarget, key: string, expectedHeads: string[]) =>
    invoke<SaveOutcome>("property_demote", { path, base, target, key, expectedHeads }),
  propertyMove: (request: PropertyMoveRequest) =>
    invoke<PropertyMoveOutcome>("property_move", { request }),
  /** Notes whose front matter has `key` (equal to, or for a list containing, `value`). */
  propertyNotes: (key: string, value?: string) => read<string[]>("property_notes", { key, value: value ?? null }),
  propertyKeys: () => read<PropertyKey[]>("property_keys"),
};
