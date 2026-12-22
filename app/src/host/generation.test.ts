// @vitest-environment node
import { beforeEach, describe, expect, it, vi } from "vitest";

const calls: { command: string; args?: Record<string, unknown>; resolve: (v: unknown) => void }[] = [];
const sent: { command: string; args?: Record<string, unknown> }[] = [];
const channels: { onmessage: (m: unknown) => void }[] = [];

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (command: string, args?: Record<string, unknown>) => new Promise((resolve) => {
    const call = { command, args, resolve };
    calls.push(call);
    sent.push(call);
  }),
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
    sent.length = 0;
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

  it("sends the current vault generation with layout writes", async () => {
    const opening = host.vaultOpen("/one");
    await answer("vault_open", { info, vault_key: "vault-a", generation: 7 });
    await opening;

    const request = { id: "alpha", raw: { format: 1 }, expected_hash: "hash" };
    const saving = host.layoutSave(request);
    const result = { spec: {}, hash: "next", read_only: false, diagnostics: [], raw: request.raw };
    await answer("layout_save", result);
    await expect(saving).resolves.toEqual(result);
    expect(sent.find((call) => call.command === "layout_save")?.args).toEqual({ request, generation: 7 });
  });

  it("reads the keymap through the current vault generation", async () => {
    const opening = host.vaultOpen("/one");
    await answer("vault_open", { info, vault_key: "vault-a", generation: 9 });
    await opening;

    const reading = host.keymapRead();
    const result = { bindings: [], diagnostics: [] };
    await answer("keymap_read", result);
    await expect(reading).resolves.toEqual(result);
    expect(sent.find((call) => call.command === "keymap_read")?.args).toBeUndefined();
  });

  it("writes a definition with the generation the dialog opened in, not the current one", async () => {
    const opening = host.vaultOpen("/three");
    await answer("vault_open", { info, vault_key: "vault-c", generation: 10 });
    await opening;
    const openedIn = host.vaultGeneration();
    const reopening = host.vaultOpen("/four");
    await answer("vault_open", { info, vault_key: "vault-d", generation: 11 });
    await reopening;
    void host.typeDefine({ id: "item", matches: { kind: "folder", value: "Items" }, fields: [] }, openedIn);
    void host.relationDefine("linked", { inverse: null, symmetric: false, transitive: false, single: false }, null, openedIn);
    expect(sent.filter((c) => c.command === "type_define" || c.command === "relation_define").map((c) => c.args?.generation))
      .toEqual([10, 10]);
  });
});
