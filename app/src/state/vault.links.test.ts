// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from "vitest";

const host = vi.hoisted(() => ({
  vaultOpen: vi.fn(),
  vaultSnapshot: vi.fn(),
  linkResolve: vi.fn(),
}));
vi.mock("../host", () => ({ host, errorText: (error: unknown) => String(error) }));
vi.mock("./lifecycle", () => ({
  vaultLifecycle: () => ({ beforeSwitch: async () => {}, opened: async () => {} }),
}));

const info = {
  root: "/vault/Alpha",
  name: "Alpha",
  folder_count: 0,
  note_count: 2,
  attachment_count: 0,
  note_bytes: 0,
  diagnostic_count: 0,
  scan_ms: 0,
};

async function loadOpenVault() {
  const vault = await import("./vault");
  await vault.openFolder("/vault/Alpha");
  return vault;
}

beforeEach(() => {
  vi.resetModules();
  vi.clearAllMocks();
  localStorage.clear();
  host.vaultOpen.mockResolvedValue({ info, vaultKey: "vault-a", readOnly: false });
  host.vaultSnapshot.mockResolvedValue({
    generation: 1,
    info,
    entries: [
      { id: 0, path: "item.md", name: "item.md", depth: 0, kind: "note", parent: null },
      { id: 1, path: "entry.md", name: "entry.md", depth: 0, kind: "note", parent: null },
    ],
    diagnostics: [],
  });
});

describe("link navigation", () => {
  it("opens the resolved note at the resolved line", async () => {
    host.linkResolve.mockResolvedValue({ path: "entry.md", line: 12, fragment_missing: false });
    const { followLink, state } = await loadOpenVault();

    await followLink("entry#section");

    expect(host.linkResolve).toHaveBeenCalledWith("entry#section");
    expect(state.current).toBe("entry.md");
    expect(state.cursor).toBe("entry.md");
    expect(state.scrollToLine).toBe(12);
    expect(state.notice).toBeNull();
  });

  it("opens a resolved note and reports a missing heading without losing the target", async () => {
    host.linkResolve.mockResolvedValue({ path: "entry.md", line: null, fragment_missing: true });
    const { followLink, state } = await loadOpenVault();

    await followLink("entry#missing");

    expect(state.current).toBe("entry.md");
    expect(state.notice).toContain("heading or block was not found");
  });

  it("hands an unresolved link to its constructor flow when one is supplied", async () => {
    host.linkResolve.mockResolvedValue(null);
    const onMissing = vi.fn();
    const { followLink, setState, state } = await loadOpenVault();
    setState({ notice: null });

    await followLink("entry", onMissing);

    expect(onMissing).toHaveBeenCalledOnce();
    expect(state.notice).toBeNull();
  });

  it("offers no creation for a ./ or ../ link, whose note may well exist", async () => {
    host.linkResolve.mockResolvedValue(null);
    const onMissing = vi.fn();
    const { followLink, state } = await loadOpenVault();

    for (const target of ["./entry.md", "../group/entry.md#part", "group/../entry"]) {
      await followLink(target, onMissing);
      expect(state.notice).toContain("don’t open yet");
      expect(state.notice).toContain(target);
    }
    expect(onMissing).not.toHaveBeenCalled();

    // A dot inside a name is not a relative step.
    await followLink("group./entry...", onMissing);
    expect(onMissing).toHaveBeenCalledOnce();
  });

  it("does not send an external URL to vault link resolution", async () => {
    const { followLink, state } = await loadOpenVault();

    await followLink("https://example.invalid/item");

    expect(host.linkResolve).not.toHaveBeenCalled();
    expect(state.current).toBeNull();
    expect(state.notice).toContain("Links outside the folder");
  });
});
