// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const host = vi.hoisted(() => ({
  vaultOpen: vi.fn(),
  vaultSnapshot: vi.fn(),
  layoutsList: vi.fn(),
  keymapRead: vi.fn(),
  themeActive: vi.fn(),
  freeFormCssLoad: vi.fn(),
  pickFolder: vi.fn(),
  createFolder: vi.fn(),
  indexLocationSet: vi.fn(),
  askCopyOrMove: vi.fn(),
  askYesNo: vi.fn(),
  vaultIdentityRecreate: vi.fn(),
}));
vi.mock("../host", () => ({ host, errorText: (e: unknown) => String((e as Error)?.message ?? e) }));
vi.mock("./lifecycle", () => ({
  vaultLifecycle: () => ({ beforeSwitch: async () => {}, opened: async () => {} }),
}));

const info = {
  root: "/vaults/Alpha",
  name: "Alpha",
  folder_count: 0,
  note_count: 0,
  attachment_count: 0,
  note_bytes: 0,
  diagnostic_count: 0,
  scan_ms: 0,
};
const opened = { info, vaultKey: "vault-a", readOnly: false };
const failure = (code: string, message: string) => ({ code, message });
const needsFolder = () => failure("index_location_needed", "The folder cannot be used.");

/** A fresh module per test: the once-per-session picker flag starts unset. */
async function load() {
  return import("./vault");
}

beforeEach(() => {
  vi.resetModules();
  vi.clearAllMocks();
  host.vaultSnapshot.mockResolvedValue({ info, entries: [], diagnostics: [] });
  host.layoutsList.mockResolvedValue({ layouts: [], diagnostics: [] });
  host.keymapRead.mockResolvedValue({ bindings: [], diagnostics: [] });
});

afterEach(() => {
  document.documentElement.removeAttribute("data-active-theme");
  document.getElementById("active-theme-tokens")?.remove();
});

describe("opening a vault", () => {
  it("closes the definition dialogs, which belong to the folder they were opened in", async () => {
    const { openFolder } = await load();
    const dialogs = await import("../features/definitions/dialogState");
    host.vaultOpen.mockResolvedValue(opened);
    dialogs.openDefineType("Items/Alpha.md");
    dialogs.openDefineRelation("linked");
    await openFolder("/vaults/Bravo");
    expect(dialogs.defineTypeRequest()).toBeNull();
    expect(dialogs.defineRelationRequest()).toBeNull();
  });

  it("opens the folder it creates, and says why when it cannot", async () => {
    const { createAndOpenFolder, state } = await load();
    host.vaultOpen.mockResolvedValue(opened);
    host.createFolder.mockResolvedValueOnce("/vaults/Alpha").mockRejectedValueOnce(new Error("Alpha was not created"));
    await createAndOpenFolder();
    expect(host.vaultOpen).toHaveBeenCalledWith("/vaults/Alpha", { duplicate: undefined });
    await createAndOpenFolder();
    expect(state.error).toBe("Alpha was not created");
  });

  it("offers a local folder when the default cannot be used, remembers it, and retries", async () => {
    const { openFolder, state } = await load();
    host.vaultOpen.mockRejectedValueOnce(needsFolder()).mockResolvedValueOnce(opened);
    host.pickFolder.mockResolvedValue("/local/data");
    await openFolder("/vaults/Alpha");
    expect(host.indexLocationSet).toHaveBeenCalledWith("/local/data", "/vaults/Alpha");
    expect(host.vaultOpen).toHaveBeenLastCalledWith("/vaults/Alpha", { duplicate: undefined });
    expect(state.readOnly).toBe(false);
    expect(state.error).toBeNull();
  });

  it("opens read-only when the person declines, and does not ask again this session", async () => {
    const { openFolder, state } = await load();
    host.vaultOpen
      .mockRejectedValueOnce(needsFolder())
      .mockResolvedValueOnce({ ...opened, readOnly: true })
      .mockRejectedValueOnce(needsFolder())
      .mockResolvedValueOnce({ ...opened, readOnly: true });
    host.pickFolder.mockResolvedValue(null);
    await openFolder("/vaults/Alpha");
    expect(host.vaultOpen).toHaveBeenLastCalledWith("/vaults/Alpha", { readOnly: true });
    expect(state.readOnly).toBe(true);
    expect(host.indexLocationSet).not.toHaveBeenCalled();

    await openFolder("/vaults/Alpha");
    expect(host.pickFolder).toHaveBeenCalledTimes(1);
    expect(host.vaultOpen).toHaveBeenLastCalledWith("/vaults/Alpha", { readOnly: true });
  });

  it("opens read-only with a notice when the chosen folder cannot be used either", async () => {
    const { openFolder, state } = await load();
    host.vaultOpen.mockRejectedValueOnce(needsFolder()).mockResolvedValueOnce({ ...opened, readOnly: true });
    host.pickFolder.mockResolvedValue("/vaults/Alpha/inside");
    host.indexLocationSet.mockRejectedValueOnce(failure("index_location_needed", "Inside the vault."));
    await openFolder("/vaults/Alpha");
    expect(host.vaultOpen).toHaveBeenLastCalledWith("/vaults/Alpha", { readOnly: true });
    expect(state.readOnly).toBe(true);
    expect(state.error).toBeNull();
  });

  it("asks copy or move for a second folder with a known vault ID and passes the answer", async () => {
    const { openFolder } = await load();
    host.vaultOpen
      .mockRejectedValueOnce(failure("duplicate_vault_id", "Same vault identity as /vaults/Alpha."))
      .mockResolvedValueOnce(opened);
    host.askCopyOrMove.mockResolvedValue("copy");
    await openFolder("/vaults/Alpha copy");
    expect(host.vaultOpen).toHaveBeenLastCalledWith("/vaults/Alpha copy", { duplicate: "copy" });
  });

  it("leaves the folder closed when the copy-or-move question is cancelled", async () => {
    const { openFolder, state } = await load();
    host.vaultOpen.mockRejectedValueOnce(failure("duplicate_vault_id", "Same vault identity."));
    host.askCopyOrMove.mockResolvedValue(null);
    await openFolder("/vaults/Alpha copy");
    expect(host.vaultOpen).toHaveBeenCalledTimes(1);
    expect(host.vaultSnapshot).not.toHaveBeenCalled();
    expect(state.notice).toBe("The folder was not opened.");
  });
});

describe("layout registry refresh", () => {
  it("loads layouts when opening and refreshes them after an external edit event", async () => {
    const first = { layouts: [], diagnostics: [{ path: "Alpha.json", code: "first", message: "first" }] };
    const second = { layouts: [], diagnostics: [{ path: "Bravo.json", code: "second", message: "second" }] };
    host.vaultOpen.mockResolvedValue(opened);
    host.layoutsList.mockResolvedValueOnce(first).mockResolvedValueOnce(second);
    const { handleVaultEvent, openFolder, state } = await load();

    await openFolder("/vaults/Alpha");
    expect(state.layoutRegistry).toEqual(first);

    const problemsVersion = state.problemsVersion;
    await handleVaultEvent({ type: "layouts_changed" });
    expect(host.layoutsList).toHaveBeenCalledTimes(2);
    expect(state.layoutRegistry).toEqual(second);
    expect(state.problemsVersion).toBeGreaterThan(problemsVersion);
  });

  it("opens in the layout the folder names, and leaves a later choice alone", async () => {
    const named = { spec: { id: "alpha" } };
    host.vaultOpen.mockResolvedValue(opened);
    host.layoutsList.mockResolvedValue({ default: "alpha", layouts: [named], diagnostics: [] });
    const { handleVaultEvent, openFolder, setState, state } = await load();

    await openFolder("/vaults/Alpha");
    expect(state.activeLayoutId).toBe("alpha");

    setState("activeLayoutId", null);
    await handleVaultEvent({ type: "layouts_changed" });
    expect(state.activeLayoutId).toBeNull();
  });

  it("keeps the newest result when same-vault layout refreshes finish out of order", async () => {
    const initial = { layouts: [], diagnostics: [{ path: "Alpha.json", code: "initial", message: "initial" }] };
    const stale = { layouts: [], diagnostics: [{ path: "Alpha.json", code: "stale", message: "stale" }] };
    const latest = { layouts: [], diagnostics: [{ path: "Alpha.json", code: "latest", message: "latest" }] };
    let resolveStale!: (value: typeof stale) => void;
    const delayed = new Promise<typeof stale>((resolve) => { resolveStale = resolve; });
    host.vaultOpen.mockResolvedValue(opened);
    host.layoutsList.mockResolvedValueOnce(initial).mockReturnValueOnce(delayed).mockResolvedValueOnce(latest);
    const { handleVaultEvent, openFolder, state } = await load();

    await openFolder("/vaults/Alpha");
    const staleRefresh = handleVaultEvent({ type: "layouts_changed" });
    await handleVaultEvent({ type: "layouts_changed" });
    expect(state.layoutRegistry).toEqual(latest);

    resolveStale(stale);
    await staleRefresh;
    expect(state.layoutRegistry).toEqual(latest);
  });

  it("retains the last registry when a refresh cannot read the layout declarations", async () => {
    const loaded = { layouts: [], diagnostics: [{ path: "Alpha.json", code: "loaded", message: "loaded" }] };
    host.vaultOpen.mockResolvedValue(opened);
    host.layoutsList.mockResolvedValueOnce(loaded).mockRejectedValueOnce(new Error("layout files are temporarily unavailable"));
    const { handleVaultEvent, openFolder, state } = await load();

    await openFolder("/vaults/Alpha");
    await handleVaultEvent({ type: "layouts_changed" });

    expect(state.layoutRegistry).toEqual(loaded);
    expect(state.error).toBe("layout files are temporarily unavailable");
  });

  it("ignores a delayed layout read from a vault that is no longer open", async () => {
    const first = { layouts: [], diagnostics: [{ path: "Alpha.json", code: "first", message: "first" }] };
    const second = { layouts: [], diagnostics: [{ path: "Bravo.json", code: "second", message: "second" }] };
    const bravo = { ...opened, info: { ...info, root: "/vaults/Bravo", name: "Bravo" }, vaultKey: "vault-b" };
    let resolveStale!: (value: typeof first) => void;
    const stale = new Promise<typeof first>((resolve) => { resolveStale = resolve; });
    host.vaultOpen.mockResolvedValueOnce(opened).mockResolvedValueOnce(bravo);
    host.layoutsList.mockResolvedValueOnce(first).mockReturnValueOnce(stale).mockResolvedValueOnce(second);
    const { handleVaultEvent, openFolder, state } = await load();

    await openFolder("/vaults/Alpha");
    const staleRefresh = handleVaultEvent({ type: "layouts_changed" });
    await openFolder("/vaults/Bravo");
    expect(state.layoutRegistry).toEqual(second);

    resolveStale({ layouts: [], diagnostics: [{ path: "old.json", code: "old", message: "old" }] });
    await staleRefresh;
    expect(state.vaultKey).toBe("vault-b");
    expect(state.layoutRegistry).toEqual(second);
  });
});

describe("keymap refresh", () => {
  it("loads keybindings on open and refreshes after an external keymap edit", async () => {
    const first = { bindings: [{ chord: "mod+p", command: "command-a", when: null }], diagnostics: [] };
    const second = { bindings: [{ chord: "mod+p", command: "command-b", when: null }], diagnostics: [] };
    host.vaultOpen.mockResolvedValue(opened);
    host.keymapRead.mockResolvedValueOnce(first).mockResolvedValueOnce(second);
    const { handleVaultEvent, openFolder, state } = await load();

    await openFolder("/vaults/Alpha");
    expect(state.keymapFile).toEqual(first);

    await handleVaultEvent({ type: "keymap_changed" });
    expect(host.keymapRead).toHaveBeenCalledTimes(2);
    expect(state.keymapFile).toEqual(second);
  });

  it("keeps declared focus expressions without adding diagnostics", async () => {
    const file = {
      bindings: [{ chord: "mod+p", command: "command-a", when: "panel == 'item'" }],
      diagnostics: [],
    };
    host.vaultOpen.mockResolvedValue(opened);
    host.keymapRead.mockResolvedValueOnce(file);
    const { openFolder, state } = await load();

    await openFolder("/vaults/Alpha");

    expect(state.keymapFile?.bindings[0].when).toBe("panel == 'item'");
    expect(state.keymapFile?.diagnostics).toEqual([]);
  });

  it("ignores a delayed keymap read from a vault that is no longer open", async () => {
    const first = { bindings: [{ chord: "mod+p", command: "command-a", when: null }], diagnostics: [] };
    const second = { bindings: [{ chord: "mod+p", command: "command-b", when: null }], diagnostics: [] };
    const bravo = { ...opened, info: { ...info, root: "/vaults/Bravo", name: "Bravo" }, vaultKey: "vault-b" };
    let resolveStale!: (value: typeof first) => void;
    const stale = new Promise<typeof first>((resolve) => { resolveStale = resolve; });
    host.vaultOpen.mockResolvedValueOnce(opened).mockResolvedValueOnce(bravo);
    host.keymapRead.mockResolvedValueOnce(first).mockReturnValueOnce(stale).mockResolvedValueOnce(second);
    const { handleVaultEvent, openFolder, state } = await load();

    await openFolder("/vaults/Alpha");
    const staleRefresh = handleVaultEvent({ type: "keymap_changed" });
    await openFolder("/vaults/Bravo");
    expect(state.keymapFile).toEqual(second);

    resolveStale(first);
    await staleRefresh;
    expect(state.vaultKey).toBe("vault-b");
    expect(state.keymapFile).toEqual(second);
  });
});

describe("theme refresh", () => {
  it("reloads and applies the active theme after an external theme edit event", async () => {
    host.vaultOpen.mockResolvedValue(opened);
    host.themeActive.mockResolvedValue({
      theme_id: "paper",
      css_variables: { "--accent": "#123456" },
      diagnostics: [],
    });
    const { handleVaultEvent, openFolder } = await load();

    await openFolder("/vaults/Alpha");
    host.freeFormCssLoad.mockResolvedValue({ enabled: false, safe_start: false, css: "", hash: "", keep_previous: false });
    await handleVaultEvent({ type: "themes_changed" });
    // The vault's own stylesheet is in the same folder.
    expect(host.freeFormCssLoad).toHaveBeenCalledOnce();

    expect(host.themeActive).toHaveBeenCalledTimes(1);
    expect(document.documentElement.getAttribute("data-active-theme")).toBe("paper");
    const style = document.getElementById("active-theme-tokens") as HTMLStyleElement;
    const layer = style.sheet!.cssRules[0] as CSSGroupingRule;
    const rule = layer.cssRules[0] as CSSStyleRule;
    expect(rule.style.getPropertyValue("--accent")).toBe("#123456");
  });
});

describe("workspace problems refresh", () => {
  it("marks diagnostics stale when schema status changes", async () => {
    const { handleVaultEvent, state } = await load();
    await handleVaultEvent({ type: "schema_status_updated", statuses: [] });
    expect(state.problemsVersion).toBe(1);
  });
});

describe("note identity path changes", () => {
  it("publishes a new identity resolution version on rename", async () => {
    const { handleVaultEvent, state } = await load();

    await handleVaultEvent({ type: "file_renamed", from: "entry.md", to: "group/entry.md", in_app: true });

    expect(state.noteIdentityVersion).toBe(1);
    expect(state.filePathVersion["entry.md"]).toBe(1);
    expect(state.filePathVersion["group/entry.md"]).toBe(1);
    await new Promise((resolve) => setTimeout(resolve, 40));
  });

  it("publishes file revisions only for the changed path", async () => {
    const { handleVaultEvent, state } = await load();

    await handleVaultEvent({
      type: "file_changed",
      path: "entry.md",
      revision: { size: 0, mtime_ms: null, hash: "0".repeat(64) },
    });

    expect(state.filePathVersion).toEqual({ "entry.md": 1 });
  });
});

describe("vault identity recovery", () => {
  it("asks first, backs up the unusable identity, and reopens the vault", async () => {
    const { backupAndRecreateVaultIdentity, setState, state } = await load();
    setState({
      info,
      readOnly: true,
      diagnostics: [{
        path: ".notes-app/vault.json",
        kind: "invalid_vault_identity",
        message: "vault.json cannot be read",
      }],
    });
    host.askYesNo.mockResolvedValue(true);
    host.vaultIdentityRecreate.mockResolvedValue(".notes-app/vault.json.invalid.fixture.bak");
    host.vaultOpen.mockResolvedValue(opened);

    await backupAndRecreateVaultIdentity();

    expect(host.askYesNo).toHaveBeenCalledWith(
      expect.stringContaining("will not reattach"),
      "Back up and recreate vault identity",
    );
    expect(host.vaultIdentityRecreate).toHaveBeenCalledOnce();
    expect(host.vaultOpen).toHaveBeenCalledWith(info.root, { duplicate: undefined });
    expect(state.readOnly).toBe(false);
    expect(state.notice).toContain("vault.json.invalid.fixture.bak");
  });

  it("does nothing when the person cancels identity recovery", async () => {
    const { backupAndRecreateVaultIdentity, setState } = await load();
    setState({
      info,
      readOnly: true,
      diagnostics: [{ path: ".notes-app/vault.json", kind: "invalid_vault_identity", message: "bad" }],
    });
    host.askYesNo.mockResolvedValue(false);

    await backupAndRecreateVaultIdentity();

    expect(host.vaultIdentityRecreate).not.toHaveBeenCalled();
    expect(host.vaultOpen).not.toHaveBeenCalled();
  });
});
