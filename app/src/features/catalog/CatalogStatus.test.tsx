// @vitest-environment jsdom
import { render } from "solid-js/web";
import { beforeEach, describe, expect, it, vi } from "vitest";

const host = vi.hoisted(() => ({
  blockIdentityRelink: vi.fn(),
  blockIdentityDismiss: vi.fn(),
  blockIdentityReviews: vi.fn(),
  noteIdentityReviews: vi.fn(),
  noteIdentityRelink: vi.fn(),
  catalogSyncStatus: vi.fn(),
  catalogDevices: vi.fn(),
  catalogDeviceRetire: vi.fn(),
}));
vi.mock("../../host", () => ({ host, errorText: String }));
vi.mock("../../state/vault", () => ({ setState: vi.fn(), state: {}, openFolder: vi.fn() }));

import { CatalogStatus } from "./CatalogStatus";
import { catalog, handleCatalogEvent, loadCatalog, resetCatalog, setCatalog } from "./catalog";

const fingerprint = { path: "A.md", heading_path: [], kind: "paragraph", content_hash: "h", occurrence_rank: 0 };

function mount() {
  const root = document.createElement("div");
  document.body.append(root);
  const dispose = render(() => <CatalogStatus />, root);
  return { root, dispose: () => { dispose(); root.remove(); } };
}

const buttons = (root: HTMLElement) => [...root.querySelectorAll("button")];
const find = (root: HTMLElement, text: string) => buttons(root).find((b) => b.textContent?.includes(text));

beforeEach(() => {
  vi.clearAllMocks();
  resetCatalog();
});

describe("CatalogStatus", () => {
  it("says nothing when there is nothing to say", () => {
    const { root, dispose } = mount();
    expect(root.textContent).toBe("");
    dispose();
  });

  it("shows pending note identity reviews and relinks only after explicit confirmation", async () => {
    host.blockIdentityReviews.mockResolvedValue([]);
    host.noteIdentityReviews.mockResolvedValue([
      { note_id: "note:1", from_path: "Alpha.md", candidate_paths: ["Bravo.md"] },
      { note_id: "note:2", from_path: "Entry.md", candidate_paths: ["Group.md", "Topic.md"] },
    ]);
    host.catalogSyncStatus.mockResolvedValue({ incomplete_devices: [], ambiguous_fingerprints: [] });
    host.catalogDevices.mockResolvedValue([]);
    await loadCatalog();

    const { root, dispose } = mount();
    expect(root.querySelector('[role="list"][aria-label="Note identity reviews"]')).not.toBeNull();
    expect(root.querySelectorAll('[role="listitem"]')).toHaveLength(2);
    expect(root.textContent).toContain("Needs review");
    expect(root.textContent).toContain("Alpha.md");
    expect(root.textContent).toContain("Bravo.md");
    expect(root.textContent).toContain("Entry.md");
    expect(root.textContent).toContain("Group.md");
    expect(root.textContent).toContain("Topic.md");
    expect(find(root, "Relink from Entry.md")).toBeUndefined();
    expect(host.noteIdentityRelink).not.toHaveBeenCalled();

    find(root, "Relink from Alpha.md to Bravo.md")!.click();
    expect(host.noteIdentityRelink).toHaveBeenCalledWith("Alpha.md", "Bravo.md");
    dispose();
  });

  it("names a sync gap and competing identities without alarming wording", () => {
    handleCatalogEvent({ type: "catalog_sync_updated", state: { incomplete_devices: ["d"], ambiguous_fingerprints: ["a", "b"] } } as never);
    const { root, dispose } = mount();
    expect(root.textContent).toContain("Sync incomplete");
    expect(root.textContent).toContain("2 blocks have two identities");
    dispose();
  });

  it("offers each exact candidate and Not the same block, and never relinks by itself", () => {
    handleCatalogEvent({
      type: "identity_review_updated",
      reviews: [{
        block_id: "x:1", from_path: "A.md", anchor: "move-me", fingerprint, probable_move: true,
        candidates: [{ block_id: "b:1", path: "B.md", matched_by: "authored_anchor" }],
      }],
    } as never);
    const { root, dispose } = mount();
    expect(root.textContent).toContain("1 block needs a look");
    expect(root.textContent).toContain("^move-me is gone from this note.");
    expect(host.blockIdentityRelink).not.toHaveBeenCalled();
    find(root, "Same block as in B.md")!.click();
    expect(host.blockIdentityRelink).toHaveBeenCalledWith("x:1", "b:1");
    find(root, "Not the same block")!.click();
    expect(host.blockIdentityDismiss).toHaveBeenCalledWith("x:1");
    dispose();
  });

  it("retires a device only after a second, explicit click", () => {
    setCatalog("devices", [
      { device_id: "aaaaaaaa-1", retired: false, is_local: true, last_sequence: 4, acknowledged_checkpoints: [] },
      { device_id: "bbbbbbbb-2", retired: false, is_local: false, last_sequence: 2, acknowledged_checkpoints: [] },
    ]);
    host.catalogDeviceRetire.mockResolvedValue(catalog.devices.map((d) => ({ ...d })));
    const { root, dispose } = mount();
    expect(find(root, "Retire this device")).toBeDefined();
    expect(buttons(root).filter((b) => b.textContent?.includes("Retire this device"))).toHaveLength(1); // not offered for this device
    find(root, "Retire this device")!.click();
    expect(host.catalogDeviceRetire).not.toHaveBeenCalled();
    find(root, "Retire it")!.click();
    expect(host.catalogDeviceRetire).toHaveBeenCalledWith("bbbbbbbb-2", true);
    dispose();
  });
});
