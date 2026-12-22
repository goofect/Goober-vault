// @vitest-environment node
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { IdentityReview, VaultEvent } from "../../host";

const host = vi.hoisted(() => ({
  blockIdentityReviews: vi.fn(),
  noteIdentityReviews: vi.fn(),
  noteIdentityRelink: vi.fn(),
  catalogSyncStatus: vi.fn(),
  catalogDevices: vi.fn(),
  blockMovesIncomplete: vi.fn(),
  blockMoveFinish: vi.fn(),
  blockMoveDismiss: vi.fn(),
  blockIdentityRelink: vi.fn(),
  blockIdentityDismiss: vi.fn(),
  catalogDeviceRetire: vi.fn(),
  noteIdentityDismiss: vi.fn(),
  pickFolder: vi.fn(),
  vaultImport: vi.fn(),
  vaultExportObsidian: vi.fn(),
  vaultBackupWorkspace: vi.fn(),
  vaultRestoreDrafts: vi.fn(),
  askYesNo: vi.fn(),
}));
vi.mock("../../host", () => ({ host, errorText: (e: unknown) => String((e as Error)?.message ?? e) }));
const vault = vi.hoisted(() => ({ openFolder: vi.fn(), info: { root: "/vault" } as object | null }));
vi.mock("../../state/vault", async () => {
  const { createStore } = await import("solid-js/store");
  const [state, setState] = createStore({ error: null as string | null, notice: null as string | null, info: vault.info });
  return { state, setState, openFolder: vault.openFolder };
});

import { state } from "../../state/vault";
import { catalog, dismiss, dismissNoteIdentity, handleCatalogEvent, loadCatalog, relink, resetCatalog, retireDevice } from "./catalog";
import { backupWorkspace, exportObsidian, importVault, restoreDrafts } from "./transfer";

const fingerprint = { path: "A.md", heading_path: [], kind: "paragraph", content_hash: "h", occurrence_rank: 0 };
const review = (id: string): IdentityReview => ({
  block_id: id,
  from_path: "A.md",
  anchor: "move-me",
  fingerprint,
  candidates: [{ block_id: "b:1", path: "B.md", matched_by: "authored_anchor", line: 1, excerpt: "moved" }],
  excerpt: null,
  probable_move: true,
});
const device = (id: string, over = {}) => ({ device_id: id, retired: false, is_local: false, last_sequence: 3, acknowledged_checkpoints: [], ...over });

beforeEach(() => {
  vi.clearAllMocks();
  host.noteIdentityReviews.mockResolvedValue([]);
  host.noteIdentityRelink.mockResolvedValue("note:1");
  host.blockMovesIncomplete.mockResolvedValue([]);
  resetCatalog();
});

describe("catalog events", () => {
  it("keeps what the core reports about gaps and blocks that need a look", () => {
    handleCatalogEvent({ type: "catalog_sync_updated", state: { incomplete_devices: ["d1"], ambiguous_fingerprints: [] } } as VaultEvent);
    handleCatalogEvent({ type: "identity_review_updated", reviews: [review("x:1")] } as VaultEvent);
    expect(catalog.sync.incomplete_devices).toEqual(["d1"]);
    expect(catalog.reviews.map((r) => r.block_id)).toEqual(["x:1"]);
    handleCatalogEvent({ type: "identity_review_updated", reviews: [] } as VaultEvent);
    expect(catalog.reviews).toEqual([]);
  });

  it("reads what the core already knew when the folder opened, and forgets it on the next switch", async () => {
    host.blockIdentityReviews.mockResolvedValue([review("x:1")]);
    host.catalogSyncStatus.mockResolvedValue({ incomplete_devices: [], ambiguous_fingerprints: ["f"] });
    host.catalogDevices.mockResolvedValue([device("d1", { is_local: true }), device("d2")]);
    host.blockMovesIncomplete.mockResolvedValue([
      { move_id: "move:1", source: "Alpha.md", destination: "Bravo.md", anchor: "part-a", reason: "revision_changed", pending_notes: ["Entry.md"] },
    ]);
    await loadCatalog();
    expect(catalog.reviews).toHaveLength(1);
    expect(catalog.sync.ambiguous_fingerprints).toEqual(["f"]);
    expect(catalog.devices.map((d) => d.device_id)).toEqual(["d1", "d2"]);
    expect(catalog.incompleteMoves.map((move) => move.move_id)).toEqual(["move:1"]);
    resetCatalog();
    expect(catalog.reviews).toEqual([]);
    expect(catalog.incompleteMoves).toEqual([]);
    expect(catalog.devices).toEqual([]);
  });

  it("refreshes note identity reviews after the index reports an external change", async () => {
    host.blockIdentityReviews.mockResolvedValue([]);
    host.catalogSyncStatus.mockResolvedValue({ incomplete_devices: [], ambiguous_fingerprints: [] });
    host.catalogDevices.mockResolvedValue([]);
    host.noteIdentityReviews
      .mockResolvedValueOnce([])
      .mockResolvedValueOnce([{ note_id: "note:1", from_path: "Alpha.md", candidate_paths: ["Bravo.md"] }]);
    await loadCatalog();

    handleCatalogEvent({ type: "index_updated", added: 0, changed: 1, removed: 0, renamed: 1, full: false, ms: 1 });
    expect(host.noteIdentityReviews).toHaveBeenCalledTimes(2);
    await Promise.resolve();
    expect(catalog.noteIdentityReviews.map((review) => review.from_path)).toEqual(["Alpha.md"]);
  });

  it("does not show an error for a read that another folder made obsolete", async () => {
    host.blockIdentityReviews.mockRejectedValue({ code: "vault_changed", message: "Another folder was opened meanwhile." });
    host.catalogSyncStatus.mockResolvedValue({ incomplete_devices: [], ambiguous_fingerprints: [] });
    host.catalogDevices.mockResolvedValue([]);
    await loadCatalog();
    expect(state.error).toBeNull();
  });
});

describe("catalog actions", () => {
  it("relinks only the candidate the person picked, and reports a refusal instead of guessing", async () => {
    host.blockIdentityRelink.mockResolvedValue("x:1");
    await relink(review("x:1"), "b:1");
    expect(host.blockIdentityRelink).toHaveBeenCalledWith("x:1", "b:1");

    host.blockIdentityRelink.mockRejectedValue({ code: "catalog", message: "the selected block changed; refresh identity review" });
    host.blockIdentityReviews.mockResolvedValue([]);
    host.catalogSyncStatus.mockResolvedValue({ incomplete_devices: [], ambiguous_fingerprints: [] });
    host.catalogDevices.mockResolvedValue([]);
    await relink(review("x:1"), "b:1");
    expect(state.error).toContain("selected block changed");
    expect(host.blockIdentityReviews).toHaveBeenCalled(); // and the list is read again
  });

  it("dismisses a review and retires a device only through the host", async () => {
    host.blockIdentityDismiss.mockResolvedValue(undefined);
    await dismiss(review("x:1"));
    expect(host.blockIdentityDismiss).toHaveBeenCalledWith("x:1", ["b:1"]);
    host.noteIdentityDismiss.mockResolvedValue(undefined);
    const noteReview = { note_id: "note:1", from_path: "Alpha.md", candidate_paths: ["Bravo.md"] };
    host.noteIdentityReviews.mockResolvedValue([]);
    await dismissNoteIdentity(noteReview);
    expect(host.noteIdentityDismiss).toHaveBeenCalledWith("note:1", ["Bravo.md"]);
    host.catalogDeviceRetire.mockResolvedValue([device("d1", { is_local: true }), device("d2", { retired: true })]);
    await retireDevice("d2");
    expect(host.catalogDeviceRetire).toHaveBeenCalledWith("d2", true);
    expect(catalog.devices.find((d) => d.device_id === "d2")?.retired).toBe(true);
  });
});

describe("transfer", () => {
  it("imports into the chosen folder, shows the report, then opens the new vault", async () => {
    host.pickFolder.mockResolvedValueOnce("/old").mockResolvedValueOnce("/new");
    host.vaultImport.mockResolvedValue({ copied: ["a.md"], skipped: [{ path: "link", reason: "symbolic links are not followed" }], renamed: [["a.md", "a (imported 2).md"]], mismatched: [] });
    await importVault();
    expect(host.vaultImport).toHaveBeenCalledWith("/old", "/new");
    expect(catalog.transfer?.skipped).toHaveLength(1);
    expect(state.notice).toBe("Import finished: 1 copied, 1 renamed, 1 skipped.");
    expect(vault.openFolder).toHaveBeenCalledWith("/new");
  });

  it("does not open an import that failed verification, and says so", async () => {
    host.pickFolder.mockResolvedValueOnce("/old").mockResolvedValueOnce("/new");
    host.vaultImport.mockResolvedValue({ copied: [], skipped: [], renamed: [], mismatched: ["bad.md"] });
    await importVault();
    expect(vault.openFolder).not.toHaveBeenCalled();
    expect(state.error).toContain("did not match their source");
  });

  it("does nothing when the person cancels a folder picker", async () => {
    host.pickFolder.mockResolvedValue(null);
    await importVault();
    await exportObsidian();
    await backupWorkspace();
    expect(host.vaultImport).not.toHaveBeenCalled();
    expect(host.vaultExportObsidian).not.toHaveBeenCalled();
    expect(host.vaultBackupWorkspace).not.toHaveBeenCalled();
  });

  it("backs up into a new folder inside the chosen one and lists the manifest files", async () => {
    host.pickFolder.mockResolvedValue("/backups/");
    host.vaultBackupWorkspace.mockResolvedValue({ files: [{ path: ".notes-app/schemas/a.json", size: 2, blake3: "x" }], manifest_blake3: "m" });
    await backupWorkspace();
    const [destination, options] = host.vaultBackupWorkspace.mock.calls[0];
    expect(destination).toMatch(/^\/backups\/Workspace backup \d{4}-\d{2}-\d{2}-\d{2}-\d{2}-\d{2}$/);
    expect(options).toEqual({
      data_model: true,
      catalog: true,
      themes_and_rules: true,
      views: true,
      layouts_and_keymap: true,
      migrations_and_contexts: true,
      yrs_logs: true,
      drafts: false,
    });
    expect(catalog.transfer?.copied).toEqual([".notes-app/schemas/a.json"]);
  });

  it("includes unsaved drafts only when asked", async () => {
    host.pickFolder.mockResolvedValue("/backups");
    host.vaultBackupWorkspace.mockResolvedValue({ files: [], manifest_blake3: "m" });
    await backupWorkspace(true);
    expect(host.vaultBackupWorkspace.mock.calls[0][1].drafts).toBe(true);
  });

  it("restores drafts only after the person says yes", async () => {
    host.pickFolder.mockResolvedValue("/backups/one");
    host.vaultRestoreDrafts.mockResolvedValueOnce({ status: "confirmation_required", drafts: 2 });
    host.askYesNo.mockResolvedValueOnce(false);
    await restoreDrafts();
    expect(host.vaultRestoreDrafts).toHaveBeenCalledTimes(1);
    expect(host.vaultRestoreDrafts).toHaveBeenCalledWith("/backups/one", false);

    host.vaultRestoreDrafts
      .mockResolvedValueOnce({ status: "confirmation_required", drafts: 2 })
      .mockResolvedValueOnce({ status: "restored", restored: ["Alpha.md"], kept: ["entry.md"] });
    host.askYesNo.mockResolvedValueOnce(true);
    await restoreDrafts();
    expect(host.vaultRestoreDrafts).toHaveBeenLastCalledWith("/backups/one", true);
    expect(state.notice).toBe("Restored 1 unsaved drafts, 1 kept as they were.");
  });

  it("shows a host failure as an error and keeps no report", async () => {
    host.pickFolder.mockResolvedValue("/inside");
    host.vaultExportObsidian.mockRejectedValue({ message: "the destination cannot be inside the source vault" });
    await exportObsidian();
    expect(state.error).toContain("cannot be inside");
  });
});
