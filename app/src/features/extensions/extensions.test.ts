import { beforeEach, describe, expect, it, vi } from "vitest";

const hostMock = vi.hoisted(() => ({
  extensionsList: vi.fn(),
  extensionSetEnabled: vi.fn(),
  extensionRunCommand: vi.fn(),
  extensionApplyPatches: vi.fn(),
  askYesNo: vi.fn(),
}));
vi.mock("../../host", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../host")>()),
  host: hostMock,
}));

import type { ExtensionInfo } from "../../host";
import { state } from "../../state/vault";
import { extensionCommands, refreshExtensions } from "./registry";
import { runEntrypoint, setExtensionEnabled } from "./run";

const extension: ExtensionInfo = {
  id: "alpha",
  name: "Alpha",
  version: "1",
  enabled: true,
  capabilities: ["register_command", "propose_patches"],
  entrypoints: [
    { name: "run", kind: "command", title: "Run", category: "Items", when: null, accepts: [] },
    { name: "edit", kind: "command", title: "Edit", category: null, when: "editor", accepts: [] },
  ],
};
const context = () => ({ dirty: false, clean: true });
const ids = () => extensionCommands(context, () => null).map((command) => command.id);
const patch = {
  note_id: "item-id",
  path: "Item.md",
  expected_rev: "rev",
  ops: [{ kind: "property.value", key: "status", value: "done" }],
};

beforeEach(() => vi.resetAllMocks());

describe("extension commands", () => {
  it("offers entrypoints only for an enabled extension, filtered by when", async () => {
    hostMock.extensionsList.mockResolvedValue([{ ...extension, enabled: false }]);
    await refreshExtensions();
    expect(ids()).toEqual(["extension.enable.alpha"]);

    hostMock.extensionsList.mockResolvedValue([extension]);
    await refreshExtensions();
    expect(ids()).toEqual(["extension.disable.alpha", "ext.alpha.run"]);
  });

  it("enables only after the person agrees to what it may do", async () => {
    hostMock.askYesNo.mockResolvedValue(false);
    await setExtensionEnabled(extension, true);
    expect(hostMock.askYesNo.mock.calls[0][0]).toContain("propose changes to notes");
    expect(hostMock.extensionSetEnabled).not.toHaveBeenCalled();
  });

  it("puts the proposed changes before a long message from the extension", async () => {
    hostMock.extensionRunCommand.mockResolvedValue({ message: "x".repeat(5000), patches: [patch] });
    hostMock.askYesNo.mockResolvedValue(false);
    await runEntrypoint(extension, extension.entrypoints[0], null);
    const shown = hostMock.askYesNo.mock.calls[0][0] as string;
    expect(shown.indexOf("Item.md")).toBeLessThan(shown.indexOf("xxx"));
    expect(shown.length).toBeLessThan(1000);
  });

  it("lists proposed changes and writes only what is confirmed", async () => {
    hostMock.extensionRunCommand.mockResolvedValue({ message: null, patches: [patch] });
    hostMock.askYesNo.mockResolvedValue(false);
    await runEntrypoint(extension, extension.entrypoints[0], null);
    expect(hostMock.askYesNo.mock.calls[0][0]).toContain('Item.md: set status to "done"');
    expect(hostMock.extensionApplyPatches).not.toHaveBeenCalled();

    hostMock.askYesNo.mockResolvedValue(true);
    hostMock.extensionApplyPatches.mockResolvedValue([{ path: "Item.md", saved: false, message: "Stale." }]);
    await runEntrypoint(extension, extension.entrypoints[0], null);
    expect(hostMock.extensionApplyPatches).toHaveBeenCalledWith([patch]);
    expect(state.error).toContain("Item.md: Stale.");
  });
});
