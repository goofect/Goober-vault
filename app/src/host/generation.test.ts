// @vitest-environment node
import { beforeEach, describe, expect, it, vi } from "vitest";

const calls: { command: string; resolve: (v: unknown) => void }[] = [];
const channels: { onmessage: (m: unknown) => void }[] = [];

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (command: string) => new Promise((resolve) => calls.push({ command, resolve })),
  Channel: class {
    onmessage: (m: unknown) => void = () => {};
    constructor() {
      channels.push(this);
    }
  },
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ open: async () => null }));

const { host } = await import("./index");

async function answer(command: string, value: unknown) {
  await vi.waitFor(() => expect(calls.some((c) => c.command === command)).toBe(true));
  const i = calls.findIndex((c) => c.command === command);
  calls.splice(i, 1)[0].resolve(value);
}

const info = { root: "/v" };

describe("vault generations", () => {
  beforeEach(() => {
    calls.length = 0;
  });

  it("drops events from a vault that is no longer open, and refuses its late answers", async () => {
    const seen: unknown[] = [];
    const subscribed = host.subscribe((e) => seen.push(e));
    await answer("vault_subscribe", undefined);
    await subscribed;
    const deliver = (generation: number, event: unknown) => channels.at(-1)!.onmessage({ generation, event });

    const opening = host.vaultOpen("/one");
    await answer("vault_open", { info, vault_key: "vault-a", generation: 1 });
    await opening;

    deliver(1, "one");
    const search = host.search("x");
    const reopening = host.vaultOpen("/two");
    await answer("vault_open", { info, vault_key: "vault-b", generation: 2 });
    await reopening;
    await answer("search", []);
    await expect(search).rejects.toMatchObject({ code: "vault_changed" });
    deliver(1, "late from one");
    deliver(2, "two");
    deliver(3, "three, opened elsewhere first");
    deliver(2, "late from two");

    const fresh = host.search("y");
    await answer("search", [{ path: "a.md" }]);
    await expect(fresh).resolves.toEqual([{ path: "a.md" }]);
    expect(seen).toEqual(["one", "two", "three, opened elsewhere first"]);
  });
});
