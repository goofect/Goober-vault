// @vitest-environment jsdom
import { render } from "solid-js/web";
import { beforeEach, describe, expect, it, vi } from "vitest";

const host = vi.hoisted(() => ({
  blockIdentityRelink: vi.fn(),
  blockIdentityDismiss: vi.fn(),
  blockIdentityReviews: vi.fn(),
  blockMovesIncomplete: vi.fn(),
  blockMoveFinish: vi.fn(),
  blockMoveDismiss: vi.fn(),
  noteIdentityReviews: vi.fn(),
  noteIdentityRelink: vi.fn(),
  catalogSyncStatus: vi.fn(),
  catalogDevices: vi.fn(),
  catalogDeviceRetire: vi.fn(),
}));
const links = vi.hoisted(() => ({ list: vi.fn(), set: vi.fn() }));
vi.mock("../../host/api/identityLinks", () => ({ identityLinksApi: links }));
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

const buttons = (root: Element) => [...root.querySelectorAll<HTMLButtonElement>("button")];
const find = (root: HTMLElement, text: string) => buttons(root).find((b) => b.textContent?.includes(text));

beforeEach(() => {
  vi.clearAllMocks();
  host.blockMovesIncomplete.mockResolvedValue([]);
  links.list.mockResolvedValue([]);
  resetCatalog();
});

describe("CatalogStatus", () => {
  it("says nothing when the catalog has no incomplete moves", async () => {
    host.blockIdentityReviews.mockResolvedValue([]);
    host.noteIdentityReviews.mockResolvedValue([]);
    host.catalogSyncStatus.mockResolvedValue({ incomplete_devices: [], ambiguous_fingerprints: [] });
    host.catalogDevices.mockResolvedValue([]);
    host.blockMovesIncomplete.mockResolvedValue([]);
    await loadCatalog();

    const { root, dispose } = mount();
    expect(root.textContent).toBe("");
    expect(host.blockMovesIncomplete).toHaveBeenCalledOnce();
    dispose();
  });

  it("shows incomplete moves with focusable Finish and Dismiss actions that call the host", async () => {
    host.blockIdentityReviews.mockResolvedValue([]);
    host.noteIdentityReviews.mockResolvedValue([]);
    host.catalogSyncStatus.mockResolvedValue({ incomplete_devices: [], ambiguous_fingerprints: [] });
    host.catalogDevices.mockResolvedValue([]);
    host.blockMovesIncomplete
      .mockResolvedValueOnce([
        { move_id: "move:1", source: "Alpha.md", destination: "Bravo.md", anchor: "part-a", reason: "revision_changed", pending_notes: ["Entry.md"] },
        { move_id: "move:2", source: "Charlie.md", destination: "Delta.md", anchor: "part-b", reason: "revision_changed", pending_notes: [] },
      ])
      .mockResolvedValueOnce([
        { move_id: "move:1", source: "Alpha.md", destination: "Bravo.md", anchor: "part-a", reason: "revision_changed", pending_notes: ["Entry.md"] },
      ]);
    host.blockMoveFinish.mockResolvedValue({ kind: "changed", notes: [{ note: "Entry.md", hash: "current-hash" }] });
    host.blockMoveDismiss.mockResolvedValue(undefined);
    await loadCatalog();

    const { root, dispose } = mount();
    const moveItems = [...root.querySelectorAll('[role="listitem"]')];
    expect(moveItems).toHaveLength(2);
    const firstMove = moveItems.find((item) => item.textContent?.includes("Alpha.md"))!;
    const secondMove = moveItems.find((item) => item.textContent?.includes("Charlie.md"))!;
    const finish = buttons(firstMove).find((button) => button.textContent?.trim() === "Finish")!;
    expect(finish.tagName).toBe("BUTTON");
    expect(finish.tabIndex).toBe(0);
    finish.focus();
    expect(document.activeElement).toBe(finish);
    finish.click();
    await Promise.resolve();
    await Promise.resolve();
    expect(host.blockMoveFinish).toHaveBeenCalledWith("move:1", {});

    buttons(secondMove).find((button) => button.textContent?.trim() === "Dismiss")!.click();
    await Promise.resolve();
    await Promise.resolve();
    expect(host.blockMoveDismiss).toHaveBeenCalledWith("move:2");
    expect(catalog.incompleteMoves.map((move) => move.move_id)).toEqual(["move:1"]);
    dispose();
  });

  it("prevents Finish and Dismiss from racing on the same move", async () => {
    host.blockIdentityReviews.mockResolvedValue([]);
    host.noteIdentityReviews.mockResolvedValue([]);
    host.catalogSyncStatus.mockResolvedValue({ incomplete_devices: [], ambiguous_fingerprints: [] });
    host.catalogDevices.mockResolvedValue([]);
    host.blockMovesIncomplete.mockResolvedValue([
      { move_id: "move:1", source: "Alpha.md", destination: "Bravo.md", anchor: "part-a", reason: "revision_changed", pending_notes: [] },
    ]);
    let resolveFinish!: (value: { kind: "changed"; notes: [] }) => void;
    const pendingFinish = new Promise<{ kind: "changed"; notes: [] }>((resolve) => {
      resolveFinish = resolve;
    });
    host.blockMoveFinish.mockReturnValue(pendingFinish);
    await loadCatalog();

    const { root, dispose } = mount();
    const finish = find(root, "Finish")!;
    const dismiss = find(root, "Dismiss")!;
    finish.click();

    expect(host.blockMoveFinish).toHaveBeenCalledTimes(1);
    expect(finish.disabled).toBe(true);
    expect(dismiss.disabled).toBe(true);
    dismiss.click();
    expect(host.blockMoveDismiss).not.toHaveBeenCalled();

    resolveFinish({ kind: "changed", notes: [] });
    await pendingFinish;
    await Promise.resolve();
    await Promise.resolve();
    dispose();
  });

  it("requires confirmation of changed notes before finishing the move", async () => {
    host.blockIdentityReviews.mockResolvedValue([]);
    host.noteIdentityReviews.mockResolvedValue([]);
    host.catalogSyncStatus.mockResolvedValue({ incomplete_devices: [], ambiguous_fingerprints: [] });
    host.catalogDevices.mockResolvedValue([]);
    host.blockMovesIncomplete
      .mockResolvedValueOnce([
        { move_id: "move:1", source: "Alpha.md", destination: "Bravo.md", anchor: "part-a", reason: "revision_changed", pending_notes: ["Entry.md"] },
      ])
      .mockResolvedValueOnce([]);
    host.blockMoveFinish
      .mockResolvedValueOnce({ kind: "changed", notes: [{ note: "Entry-東京.md", hash: "current-hash-1" }] })
      .mockResolvedValueOnce({ kind: "changed", notes: [{ note: "Entry-東京.md", hash: "current-hash-2" }] })
      .mockResolvedValueOnce({ kind: "finished", report: {} });
    await loadCatalog();

    const { root, dispose } = mount();
    const finish = find(root, "Finish");
    expect(finish).toBeDefined();
    finish!.click();
    await Promise.resolve();
    await Promise.resolve();
    expect(root.textContent).toContain("Entry-東京.md changed since this move was planned.");
    const confirm = find(root, "Confirm changed notes and finish")!;
    await vi.waitFor(() => expect(confirm.disabled).toBe(false));
    confirm.click();
    await Promise.resolve();
    await Promise.resolve();
    expect(host.blockMoveFinish).toHaveBeenLastCalledWith("move:1", { "Entry-東京.md": "current-hash-1" });
    await vi.waitFor(() => expect(confirm.disabled).toBe(false));
    confirm.click();
    await Promise.resolve();
    await Promise.resolve();
    expect(host.blockMoveFinish).toHaveBeenLastCalledWith("move:1", { "Entry-東京.md": "current-hash-2" });
    await vi.waitFor(() => expect(catalog.incompleteMoves).toEqual([]));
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

  it("shows checkpoint rejections when sync has no incomplete devices or ambiguous fingerprints", () => {
    const diagnostics = [
      "Rejected checkpoint checkpoint-a from device-a: does not list retirement of device-b through sequence 2.",
      "Rejected checkpoint checkpoint-c from device-c: does not list retirement of device-d through sequence 4.",
    ];
    handleCatalogEvent({
      type: "catalog_sync_updated",
      state: { incomplete_devices: [], ambiguous_fingerprints: [], diagnostics },
    } as never);

    const { root, dispose } = mount();
    const list = root.querySelector('[role="list"][aria-label="Catalog sync diagnostics"]');
    expect(list?.parentElement?.querySelector("summary")?.textContent).toContain("2 catalog sync diagnostics");
    expect(list?.textContent).toContain(diagnostics[0]);
    expect(list?.textContent).toContain(diagnostics[1]);
    dispose();
  });

  it("offers each exact candidate and Not the same block, and never relinks by itself", async () => {
    handleCatalogEvent({
      type: "identity_review_updated",
      reviews: [{
        block_id: "x:1", from_path: "A.md", anchor: "move-me", fingerprint, probable_move: true,
        excerpt: null,
        candidates: [{ block_id: "b:1", path: "B.md", matched_by: "authored_anchor", line: 1, excerpt: "moved ^move-me" }],
      }],
    } as never);
    const { root, dispose } = mount();
    expect(root.textContent).toContain("1 block needs a look");
    expect(root.textContent).toContain("^move-me is gone from this note.");
    expect(host.blockIdentityRelink).not.toHaveBeenCalled();
    await vi.waitFor(() => expect(find(root, "Same block as in B.md")).toBeDefined());
    find(root, "Same block as in B.md")!.click();
    expect(host.blockIdentityRelink).toHaveBeenCalledWith("x:1", "b:1");
    find(root, "Not the same block")!.click();
    expect(host.blockIdentityDismiss).toHaveBeenCalledWith("x:1", ["b:1"]);
    dispose();
  });

  it("shows the old text and each candidate's line, and relinks only the one picked", async () => {
    handleCatalogEvent({
      type: "identity_review_updated",
      reviews: [{
        block_id: "x:2", from_path: "A.md", anchor: null, fingerprint, probable_move: false,
        excerpt: "buy milk today",
        candidates: [
          { block_id: "p:1", path: "A.md", matched_by: "similar_text", line: 5, excerpt: "buy oat milk" },
          { block_id: "p:2", path: "A.md", matched_by: "similar_text", line: 9, excerpt: "buy more milk" },
        ],
      }],
    } as never);
    const { root, dispose } = mount();
    await vi.waitFor(() => expect(root.textContent).toContain("It read: “buy milk today”"));
    expect(root.textContent).toContain("Line 5: “buy oat milk”");
    expect(root.textContent).toContain("Line 9: “buy more milk”");
    buttons(root).filter((button) => button.textContent?.includes("Same block as in A.md"))[1]!.click();
    expect(host.blockIdentityRelink).toHaveBeenCalledWith("x:2", "p:2");
    dispose();
  });

  it("lists joined block IDs, and undoes or remakes a join only when asked", async () => {
    const link = { ids: ["a", "b"], linked: true, path: "A.md", excerpt: "shared block" };
    links.list
      .mockResolvedValueOnce([link])
      .mockResolvedValueOnce([{ ...link, linked: false }])
      .mockResolvedValue([link]);
    links.set.mockResolvedValue(undefined);
    const { root, dispose } = mount();
    await vi.waitFor(() => expect(root.textContent).toContain("1 block had two IDs"));
    expect(root.textContent).toContain("A.md: “shared block”");
    expect(links.set).not.toHaveBeenCalled();

    find(root, "Undo join")!.click();
    expect(links.set).toHaveBeenLastCalledWith("a", "b", false);
    await vi.waitFor(() => expect(find(root, "Join again")).toBeDefined());

    find(root, "Join again")!.click();
    expect(links.set).toHaveBeenLastCalledWith("a", "b", true);
    await vi.waitFor(() => expect(find(root, "Undo join")).toBeDefined());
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
