// Extensions: listing, enabling, running and their patches.

import { invoke } from "@tauri-apps/api/core";
import { read, generation, localToday } from "../transport";
import type { ExtensionCommandRun, ExtensionImportNote, ExtensionInfo, ExtensionPatch, ExtensionPatchOutcome } from "../types";

export const extensionsApi = {
  extensionsList: () => read<ExtensionInfo[]>("extensions_list"),
  extensionSetEnabled: (id: string, enabled: boolean) =>
    invoke<void>("extension_set_enabled", { id, enabled, generation }),
  extensionRunCommand: (id: string, entrypoint: string, note: string | null) =>
    invoke<ExtensionCommandRun>("extension_run_command", { id, entrypoint, note, today: localToday(), generation }),
  extensionApplyPatches: (patches: ExtensionPatch[]) =>
    invoke<ExtensionPatchOutcome[]>("extension_apply_patches", { patches, generation }),
  extensionImportPlan: (id: string, entrypoint: string, file: string) =>
    invoke<ExtensionImportNote[]>("extension_import_plan", { id, entrypoint, file, today: localToday(), generation }),
  extensionImportApply: (notes: ExtensionImportNote[]) =>
    invoke<string[]>("extension_import_apply", { notes, generation }),
  extensionExport: (id: string, entrypoint: string, note: string, folder: string) =>
    invoke<string[]>("extension_export", { id, entrypoint, note, folder, today: localToday(), generation }),
};
