// What the catalog tells the person: block identities the core could not carry across an
// outside edit (it asks, never guesses), catalog events that have not all arrived, and
// the devices that share the vault. State comes from typed events; actions go through
// the host.

import { batch } from "solid-js";
import { createStore, reconcile } from "solid-js/store";
import { errorText, host } from "../../host";
import type {
  CatalogDeviceState,
  CatalogSyncState,
  IdentityReview,
  NoteIdentityReview,
  TransferItem,
  VaultEvent,
} from "../../host";
import { setState as setApp } from "../../state/vault";

/** The outcome of an import, export or backup, kept so the person can read the report. */
export interface TransferResult {
  title: string;
  destination: string;
  copied: string[];
  skipped: TransferItem[];
  renamed: [string, string][];
  mismatched: string[];
}

interface CatalogUi {
  sync: CatalogSyncState;
  reviews: IdentityReview[];
  noteIdentityReviews: NoteIdentityReview[];
  devices: CatalogDeviceState[];
  transfer: TransferResult | null;
}

const idle = (): CatalogUi => ({
  sync: { incomplete_devices: [], ambiguous_fingerprints: [] },
  reviews: [],
  noteIdentityReviews: [],
  devices: [],
  transfer: null,
});

export const [catalog, setCatalog] = createStore<CatalogUi>(idle());

/** Typed events only: the core says what changed, the screen never asks it to compute. */
export function handleCatalogEvent(event: VaultEvent) {
  switch (event.type) {
    case "catalog_sync_updated":
      setCatalog("sync", reconcile(event.state));
      break;
    case "identity_review_updated":
      setCatalog("reviews", reconcile(event.reviews, { key: "block_id" }));
      break;
    case "index_updated":
      void loadNoteIdentityReviews();
      break;
  }
}

/** Before another folder opens: nothing about the old vault may stay on screen. */
export function resetCatalog() {
  setCatalog(reconcile(idle()));
}

const isVaultChanged = (e: unknown) => (e as { code?: unknown } | null)?.code === "vault_changed";

function fail(e: unknown) {
  if (!isVaultChanged(e)) setApp("error", errorText(e));
}

/** After a folder opens: what the core already knows about block and note identities. */
export async function loadCatalog() {
  try {
    const [reviews, noteReviews, sync, devices] = await Promise.all([
      host.blockIdentityReviews(),
      host.noteIdentityReviews(),
      host.catalogSyncStatus(),
      host.catalogDevices(),
    ]);
    batch(() => {
      setCatalog("reviews", reconcile(reviews, { key: "block_id" }));
      setCatalog("noteIdentityReviews", reconcile(noteReviews, { key: "from_path" }));
      setCatalog("sync", reconcile(sync));
      setCatalog("devices", reconcile(devices, { key: "device_id" }));
    });
  } catch (e) {
    fail(e);
  }
}

/** Recheck after the index changes, including an external rename while the vault is open. */
export async function loadNoteIdentityReviews() {
  try {
    setCatalog("noteIdentityReviews", reconcile(await host.noteIdentityReviews(), { key: "from_path" }));
  } catch (e) {
    fail(e);
  }
}

export async function loadDevices() {
  try {
    setCatalog("devices", reconcile(await host.catalogDevices(), { key: "device_id" }));
  } catch (e) {
    fail(e);
  }
}

/** The person says the orphaned block is this one. The core checks it is still true. */
export async function relink(review: IdentityReview, candidateId: string) {
  try {
    await host.blockIdentityRelink(review.block_id, candidateId);
    setApp("notice", "Kept the block's identity across the move.");
  } catch (e) {
    fail(e);
    await loadCatalog(); // the candidate may have changed; show what is true now
  }
}

/** The person confirms the sole exact path proposed by the core; a stale choice is reloaded. */
export async function relinkNoteIdentity(review: NoteIdentityReview, candidatePath: string) {
  try {
    await host.noteIdentityRelink(review.from_path, candidatePath);
    setApp("notice", `Relinked note identity from ${review.from_path} to ${candidatePath}.`);
    await loadNoteIdentityReviews();
  } catch (e) {
    fail(e);
    await loadNoteIdentityReviews();
  }
}

/** The person says it is not the same block: stop asking. */
export async function dismiss(review: IdentityReview) {
  try {
    await host.blockIdentityDismiss(review.block_id);
  } catch (e) {
    fail(e);
  }
}

/** Retiring is only offered after the person confirmed it in the panel. */
export async function retireDevice(deviceId: string) {
  try {
    setCatalog("devices", reconcile(await host.catalogDeviceRetire(deviceId, true), { key: "device_id" }));
  } catch (e) {
    fail(e);
  }
}

export function showTransfer(result: TransferResult | null) {
  setCatalog("transfer", result);
}
