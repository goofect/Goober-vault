import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { LiveParse, SourceEdit } from "../../host/types";
import { LiveSync, type LiveBackend } from "./liveSync";

const edit = (from: number, insert: string): SourceEdit[] => [{ from, to: from, insert }];
const parse = (revision: number): LiveParse => ({ revision, blocks: [], pages: [], view_blocks: [] });

function backend() {
  const calls: { kind: string; revision: number; batches?: SourceEdit[][]; source?: string }[] = [];
  let release: (() => void) | null = null;
  let hold = false;
  const fake: LiveBackend & { calls: typeof calls; hold(v: boolean): void; release(): void; fail: boolean } = {
    calls,
    fail: false,
    hold: (v) => void (hold = v),
    release: () => release?.(),
    async open(_key, _path, revision, source) {
      calls.push({ kind: "open", revision, source });
      return parse(revision);
    },
    async edit(_key, revision, batches) {
      calls.push({ kind: "edit", revision, batches });
      if (hold) await new Promise<void>((resolve) => (release = resolve));
      if (fake.fail) throw { code: "live", message: "no live document" };
      return parse(revision);
    },
    close: async () => {},
  };
  return fake;
}

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

describe("LiveSync", () => {
  it("coalesces edits for ~150 ms of idle and keeps the answer for the current revision", async () => {
    const host = backend();
    const live = new LiveSync("k", "Alpha.md", host);
    await live.reset();
    expect(live.parse()?.revision).toBe(1);
    live.push(edit(0, "a"));
    live.push(edit(1, "b"));
    expect(live.parse()).toBeNull();
    await vi.advanceTimersByTimeAsync(149);
    expect(host.calls.filter((c) => c.kind === "edit")).toHaveLength(0);
    await vi.advanceTimersByTimeAsync(1);
    const sent = host.calls.filter((c) => c.kind === "edit");
    expect(sent).toEqual([{ kind: "edit", revision: 3, batches: [edit(0, "a"), edit(1, "b")] }]);
    expect(live.parse()?.revision).toBe(3);
  });

  it("keeps the full source of a 10,000-word note while debouncing edits", async () => {
    const source = Array.from({ length: 10_000 }, (_, n) => `item${n}`).join(" ");
    const host = backend();
    const live = new LiveSync("k", "Large.md", host);
    await live.reset(source);
    expect(host.calls[0]).toEqual({ kind: "open", revision: 1, source });

    live.push(edit(0, "wide "));
    live.push(edit(source.length + 5, " tail"));
    await vi.advanceTimersByTimeAsync(150);

    expect(host.calls.filter((call) => call.kind === "edit")).toEqual([{
      kind: "edit",
      revision: 3,
      batches: [edit(0, "wide "), edit(source.length + 5, " tail")],
    }]);
    expect(live.parse()?.revision).toBe(3);
  });

  it("drops an answer that arrives after newer edits, and sends those next", async () => {
    const host = backend();
    const live = new LiveSync("k", "Alpha.md", host);
    await live.reset();
    host.hold(true);
    live.push(edit(0, "a"));
    await vi.advanceTimersByTimeAsync(150);
    live.push(edit(1, "b"));
    host.hold(false);
    host.release();
    await vi.advanceTimersByTimeAsync(0);
    // Revision 2's answer is stale: the editor is at 3.
    expect(live.parse()).toBeNull();
    await vi.advanceTimersByTimeAsync(150);
    expect(host.calls.filter((c) => c.kind === "edit").map((c) => c.revision)).toEqual([2, 3]);
    expect(live.parse()?.revision).toBe(3);
  });

  it("asks for a restart after a failed feed instead of sending more edits", async () => {
    const host = backend();
    const live = new LiveSync("k", "Alpha.md", host);
    await live.reset();
    host.fail = true;
    live.push(edit(0, "a"));
    await vi.advanceTimersByTimeAsync(150);
    expect(live.needsReset).toBe(true);
    host.fail = false;
    await live.reset("Alpha text");
    expect(live.needsReset).toBe(false);
    expect(host.calls.at(-1)).toEqual({ kind: "open", revision: 3, source: "Alpha text" });
    expect(live.parse()?.revision).toBe(3);
  });
});
