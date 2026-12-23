// @vitest-environment jsdom
import { render } from "solid-js/web";
import { beforeEach, describe, expect, it, vi } from "vitest";

const host = vi.hoisted(() => ({ vaultSnapshot: vi.fn() }));
vi.mock("../../host", () => ({ host, errorText: (e: unknown) => String(e) }));

const info = { root: "/vaults/Alpha", name: "Alpha" };
const tree = (...paths: string[]) => ({
  info,
  diagnostics: [],
  entries: paths.map((path, id) => ({ id, path, name: path, parent: null, kind: "note" })),
});

/** A fresh module per test, so each starts with an empty history. */
async function load(...paths: string[]) {
  const vault = await import("../../state/vault");
  const history = await import("./noteHistory");
  const registry = await import("../editor/registry");
  host.vaultSnapshot.mockResolvedValue(tree(...paths));
  vault.setState({ info: info as never, vaultKey: "vault-a" });
  await vault.handleVaultEvent({ type: "diagnostics_changed" } as never);
  return { ...vault, ...history, registry };
}

beforeEach(() => {
  vi.resetModules();
});

describe("back and forward", () => {
  it("returns to the note before and goes forward again", async () => {
    const app = await load("Alpha.md", "Bravo.md", "Charlie.md");
    for (const path of ["Alpha.md", "Bravo.md", "Charlie.md"]) await app.openNote(path);
    app.goBack();
    expect(app.state.current).toBe("Bravo.md");
    app.goBack();
    expect(app.state.current).toBe("Alpha.md");
    expect(app.canGoBack()).toBe(false);
    app.goForward();
    expect(app.state.current).toBe("Bravo.md");
  });

  it("drops the way forward once another note is opened", async () => {
    const app = await load("Alpha.md", "Bravo.md", "Charlie.md");
    await app.openNote("Alpha.md");
    await app.openNote("Bravo.md");
    app.goBack();
    await app.openNote("Charlie.md");
    expect(app.canGoForward()).toBe(false);
    app.goBack();
    expect(app.state.current).toBe("Alpha.md");
  });

  it("passes over a note that is gone", async () => {
    const app = await load("Alpha.md", "Bravo.md", "Charlie.md");
    for (const path of ["Alpha.md", "Bravo.md", "Charlie.md"]) await app.openNote(path);
    host.vaultSnapshot.mockResolvedValue(tree("Alpha.md", "Charlie.md"));
    await app.handleVaultEvent({ type: "diagnostics_changed" } as never);
    app.goBack();
    expect(app.state.current).toBe("Alpha.md");
  });

  it("returns to the last note when the open one was closed", async () => {
    const app = await load("Alpha.md");
    await app.openNote("Alpha.md");
    app.setState("current", null);
    app.goBack();
    expect(app.state.current).toBe("Alpha.md");
  });

  it("follows a renamed note and a renamed folder", async () => {
    const app = await load("Group/Alpha.md", "Bravo.md", "Charlie.md");
    await app.openNote("Group/Alpha.md");
    await app.openNote("Bravo.md");
    await app.openNote("Charlie.md");
    host.vaultSnapshot.mockResolvedValue(tree("Other/Alpha.md", "Delta.md", "Charlie.md"));
    await app.handleVaultEvent({ type: "file_renamed", from: "Group", to: "Other", in_app: true } as never);
    await app.handleVaultEvent({ type: "file_renamed", from: "Bravo.md", to: "Delta.md", in_app: true } as never);
    await app.handleVaultEvent({ type: "diagnostics_changed" } as never);
    app.goBack();
    expect(app.state.current).toBe("Delta.md");
    app.goBack();
    expect(app.state.current).toBe("Other/Alpha.md");
  });

  it("starts empty in another folder", async () => {
    const app = await load("Alpha.md", "Bravo.md");
    await app.openNote("Alpha.md");
    await app.openNote("Bravo.md");
    app.setState({ current: null, vaultKey: "vault-b" });
    expect(app.canGoBack()).toBe(false);
  });

  it("goes back and forward with the mouse's side buttons", async () => {
    const app = await load("Alpha.md", "Bravo.md");
    const { installKeys } = await import("../../commands");
    const remove = installKeys();
    const press = (button: number) => {
      const events = ["mousedown", "mouseup"].map((type) => new MouseEvent(type, { button, cancelable: true }));
      events.forEach((event) => window.dispatchEvent(event));
      return events.every((event) => event.defaultPrevented);
    };
    await app.openNote("Alpha.md");
    await app.openNote("Bravo.md");
    expect(press(3)).toBe(true);
    expect(app.state.current).toBe("Alpha.md");
    expect(press(4)).toBe(true);
    expect(app.state.current).toBe("Bravo.md");
    expect(press(0)).toBe(false);
    remove();
  });

  it("has icon buttons that are off when there is nowhere to go", async () => {
    const app = await load("Alpha.md", "Bravo.md");
    const { NoteNav } = await import("./NoteNav");
    const root = document.body.appendChild(document.createElement("div"));
    const dispose = render(() => <NoteNav />, root);
    const button = (name: string) => root.querySelector<HTMLButtonElement>(`[aria-label="${name}"]`)!;
    await app.openNote("Alpha.md");
    expect(button("Go back").getAttribute("aria-disabled")).toBe("true");
    await app.openNote("Bravo.md");
    expect(button("Go back").getAttribute("aria-disabled")).toBeNull();
    button("Go back").click();
    expect(app.state.current).toBe("Alpha.md");
    expect(button("Go forward").getAttribute("aria-disabled")).toBeNull();
    dispose();
  });
});
