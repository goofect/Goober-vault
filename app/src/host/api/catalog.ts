// Block and note identity reviews and catalog devices.

import { invoke } from "@tauri-apps/api/core";
import { read } from "../transport";
import type { CatalogDeviceState, CatalogSyncState, IdentityReview } from "../types";

export const catalogApi = {
  noteIdentityDismiss: (noteId: string, candidatePaths: string[]) =>
    invoke<void>("note_identity_dismiss", { noteId, candidatePaths }),
  blockIdentityReviews: () => read<IdentityReview[]>("block_identity_reviews"),
  blockIdentityRelink: (blockId: string, candidateId: string) =>
    invoke<string>("block_identity_relink", { blockId, candidateId }),
  blockIdentityDismiss: (blockId: string, candidateIds: string[]) =>
    invoke<void>("block_identity_dismiss_review", { blockId, candidateIds }),
  catalogSyncStatus: () => read<CatalogSyncState>("catalog_sync_status"),
  catalogDevices: () => read<CatalogDeviceState[]>("catalog_devices"),
  catalogDeviceRetire: (deviceId: string, confirmed: boolean) =>
    invoke<CatalogDeviceState[]>("catalog_device_retire", { deviceId, confirmed }),
};
