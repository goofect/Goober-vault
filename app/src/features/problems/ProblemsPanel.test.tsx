// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { IdentityReview, NoteIdentityReview, WorkspaceProblem } from "../../host";

const hostMock = vi.hoisted(() => ({
  workspaceProblems: vi.fn(),
  blockIdentityRelink: vi.fn(),
  blockIdentityDismiss: vi.fn(),
  noteIdentityReviews: vi.fn(),
  noteIdentityRelink: vi.fn(),
  noteIdentityDismiss: vi.fn(),
  workspaceConflicts: vi.fn(),
}));
const themeMock = vi.hoisted(() => ({ warnings: [] as Array<{ path: string; message: string }> }));

vi.mock("../../host", () => ({
  host: hostMock,
  errorText: (error: unknown) => String((error as { message?: unknown })?.message ?? error),
}));

const openNote = vi.hoisted(() => vi.fn());
vi.mock("../../state/vault", async (original) => ({ ...await original<object>(), openNote }));
vi.mock("../theme/apply", () => ({ currentThemeWarnings: () => themeMock.warnings }));
vi.mock("../editor/registry", () => ({ conflictedEditorSessions: () => [] }));

import { setState } from "../../state/vault";
import { notifyAppearanceChanged } from "../../state/appearance";
import { resetCatalog, setCatalog } from "../catalog/catalog";
import { ProblemsPanel } from "./ProblemsPanel";

function problem(index: number): WorkspaceProblem {
  return {
    path: `entries/entry-${index}.md`,
    code: "schema_value_invalid",
    message: `Entry ${index} has an invalid value.`,
    severity: index % 2 === 0 ? "warning" : "error",
    key: "field_status",
  };
}

let root: HTMLDivElement;
let dispose: (() => void) | undefined;
const originalRect = HTMLElement.prototype.getBoundingClientRect;
const offsetHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetHeight");
const clientHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientHeight");
const clientWidth = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientWidth");
const originalRowHeight = document.documentElement.style.getPropertyValue("--row-height");

beforeEach(() => {
  vi.clearAllMocks();
  hostMock.workspaceProblems.mockResolvedValue([]);
  hostMock.noteIdentityReviews.mockResolvedValue([]);
  hostMock.blockIdentityRelink.mockResolvedValue("block:1");
  hostMock.blockIdentityDismiss.mockResolvedValue(undefined);
  hostMock.noteIdentityRelink.mockResolvedValue("note:1");
  hostMock.noteIdentityDismiss.mockResolvedValue(undefined);
  hostMock.workspaceConflicts.mockResolvedValue([]);
  themeMock.warnings = [];
  resetCatalog();
  const rect = {
    x: 0, y: 0, top: 0, left: 0, right: 720, bottom: 240, width: 720, height: 240,
    toJSON() {},
  };
  HTMLElement.prototype.getBoundingClientRect = () => rect as DOMRect;
  Object.defineProperty(HTMLElement.prototype, "offsetHeight", {
    configurable: true,
    get() {
      if (!this.classList.contains("problems-panel-item")) return 0;
      if (this.textContent?.includes("説明🙂")) return 180;
      const rowHeight = Number.parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--row-height"));
      return (Number.isFinite(rowHeight) && rowHeight > 0 ? rowHeight : 28) * 3;
    },
  });
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 240 });
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 720 });
  setState({ vaultKey: "Alpha", indexVersion: 0, problemsVersion: 0, diagnostics: [] });
  root = document.createElement("div");
  document.body.append(root);
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  root.remove();
  HTMLElement.prototype.getBoundingClientRect = originalRect;
  if (offsetHeight) Object.defineProperty(HTMLElement.prototype, "offsetHeight", offsetHeight);
  else Reflect.deleteProperty(HTMLElement.prototype, "offsetHeight");
  if (clientHeight) Object.defineProperty(HTMLElement.prototype, "clientHeight", clientHeight);
  else Reflect.deleteProperty(HTMLElement.prototype, "clientHeight");
  if (clientWidth) Object.defineProperty(HTMLElement.prototype, "clientWidth", clientWidth);
  else Reflect.deleteProperty(HTMLElement.prototype, "clientWidth");
  if (originalRowHeight) document.documentElement.style.setProperty("--row-height", originalRowHeight);
  else document.documentElement.style.removeProperty("--row-height");
  vi.unstubAllGlobals();
  setState({ vaultKey: null, indexVersion: 0, problemsVersion: 0, diagnostics: [] });
});

describe("ProblemsPanel", () => {
  it("sizes virtual rows from the semantic row-height token", async () => {
    document.documentElement.style.setProperty("--row-height", "40px");
    hostMock.workspaceProblems.mockResolvedValueOnce(Array.from({ length: 1_000 }, (_, index) => problem(index)));
    dispose = render(() => <ProblemsPanel />, root);
    await new Promise((resolve) => setTimeout(resolve, 50));

    const canvas = root.querySelector<HTMLElement>(".problems-panel-canvas")!;
    expect(parseFloat(canvas.style.height)).toBe(120_000);
  });

  it("remeasures virtual rows after the semantic density token changes", async () => {
    document.documentElement.style.setProperty("--row-height", "40px");
    hostMock.workspaceProblems.mockResolvedValueOnce(Array.from({ length: 1_000 }, (_, index) => problem(index)));
    dispose = render(() => <ProblemsPanel />, root);
    await new Promise((resolve) => setTimeout(resolve, 50));
    document.documentElement.style.setProperty("--row-height", "32px");
    notifyAppearanceChanged();
    await new Promise((resolve) => setTimeout(resolve, 0));

    const canvas = root.querySelector<HTMLElement>(".problems-panel-canvas")!;
    expect(parseFloat(canvas.style.height)).toBe(96_000);
  });

  it("positions rows after the measured height of wrapped Unicode diagnostics", async () => {
    const longMessage = "説明🙂 ".repeat(160);
    hostMock.workspaceProblems.mockResolvedValueOnce([
      { ...problem(0), path: "entries/項目-🗒️.md", message: longMessage },
      ...Array.from({ length: 11 }, (_, index) => problem(index + 1)),
    ]);
    dispose = render(() => <ProblemsPanel />, root);
    await new Promise((resolve) => setTimeout(resolve, 50));

    const rows = [...root.querySelectorAll<HTMLElement>(".problems-panel-item")];
    const second = rows.find((row) => row.getAttribute("aria-posinset") === "2")!;
    expect(rows[0].textContent).toContain("項目-🗒️.md");
    expect(rows[0].textContent).toContain(longMessage);
    expect(second.style.transform).toBe("translateY(180px)");
  });

  it("keeps mounted row measurements after appearance changes without token changes", async () => {
    const longMessage = "説明🙂 ".repeat(160);
    hostMock.workspaceProblems.mockResolvedValueOnce([
      { ...problem(0), path: "entries/entry-long.md", message: longMessage },
      ...Array.from({ length: 11 }, (_, index) => problem(index + 1)),
    ]);
    dispose = render(() => <ProblemsPanel />, root);
    await hostMock.workspaceProblems.mock.results[0].value;
    await Promise.resolve();

    const second = root.querySelector<HTMLElement>("[aria-posinset='2']")!;
    expect(second.style.transform).toBe("translateY(180px)");
    notifyAppearanceChanged();

    expect(second.style.transform).toBe("translateY(180px)");
  });

  it("shows an empty state and hides the list for an empty result", async () => {
    hostMock.workspaceProblems.mockResolvedValueOnce([]);
    dispose = render(() => <ProblemsPanel />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(root.querySelector(".problems-panel-status")?.textContent).toBe("No problems found.");
    expect(root.querySelector<HTMLElement>(".problems-panel-scroll")?.hidden).toBe(true);
    expect(root.querySelectorAll("[role='listitem']")).toHaveLength(0);
  });

  it("lists and counts keymap problems, which the index does not report", async () => {
    hostMock.workspaceProblems.mockResolvedValueOnce([]);
    setState("keymapFile", { bindings: [], diagnostics: [{ path: ".notes-app/keymap.json", message: "Alpha is not a key." }] } as never);
    dispose = render(() => <ProblemsPanel />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(root.querySelector(".problems-panel-header span")?.textContent).toBe("1 diagnostic");
    expect(root.textContent).toContain("Alpha is not a key.");
    expect(root.textContent).not.toContain("No problems found.");
    setState("keymapFile", null);
  });

  it("keeps the DOM bounded and labels severity and row position for a large result", async () => {
    hostMock.workspaceProblems.mockResolvedValueOnce(Array.from({ length: 10_000 }, (_, index) => problem(index)));
    dispose = render(() => <ProblemsPanel />, root);
    await new Promise((resolve) => setTimeout(resolve, 50));

    const list = root.querySelector<HTMLElement>("[role='list']")!;
    const rows = root.querySelectorAll("[role='listitem']");
    expect(rows.length).toBeGreaterThan(8);
    expect(rows.length).toBeLessThan(100);
    expect(list.getAttribute("aria-label")).toBe("Active diagnostics");
    expect(list.tabIndex).toBe(0);
    expect(root.querySelector("[role='listitem']")?.getAttribute("aria-posinset")).toBe("1");
    expect(root.querySelector("[role='listitem']")?.getAttribute("aria-setsize")).toBe("10000");
    expect(root.querySelector("[role='listitem']")?.getAttribute("aria-label")).toContain("warning");
    expect([...root.querySelectorAll(".problems-panel-severity")].map((label) => label.textContent?.trim()))
      .toContain("warning");
    expect([...root.querySelectorAll(".problems-panel-severity")].map((label) => label.textContent?.trim()))
      .toContain("error");
    expect(root.querySelector(".problems-panel-header")?.textContent).toContain("10,000 diagnostics");
  });

  it("reloads when the indexed workspace changes", async () => {
    hostMock.workspaceProblems
      .mockResolvedValueOnce([])
      .mockResolvedValueOnce([problem(1)]);
    dispose = render(() => <ProblemsPanel />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));
    setState("problemsVersion", 1);
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(hostMock.workspaceProblems).toHaveBeenCalledTimes(2);
    expect(root.textContent).toContain("entries/entry-1.md");
  });

  it("announces loading only until the first reply, not on each update", async () => {
    hostMock.workspaceProblems.mockRejectedValueOnce({ message: "The index is busy." });
    dispose = render(() => <ProblemsPanel />, root);
    const status = () => root.querySelector(".problems-panel > .problems-panel-status");
    expect(status()!.textContent).toBe("Loading problems…");
    await new Promise((resolve) => setTimeout(resolve, 0));
    const failure = root.querySelector(".problems-panel-error");
    expect(failure!.textContent).toContain("The index is busy.");

    // A retry that is still on its way keeps the failure on screen, and says nothing new.
    hostMock.workspaceProblems.mockReturnValueOnce(new Promise(() => {}));
    setState("problemsVersion", 1);
    expect(status()).toBeNull();
    expect(root.querySelector(".problems-panel-error")).toBe(failure);

    setState("problemsVersion", 2);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(root.querySelector(".problems-panel-error")).toBeNull();
    const none = status();
    expect(none!.textContent).toBe("No problems found.");
    setState("problemsVersion", 3);
    expect(status()).toBe(none);
  });

  it("keeps the newest result when workspace problem requests race", async () => {
    const resolve: Array<(problems: WorkspaceProblem[]) => void> = [];
    hostMock.workspaceProblems.mockImplementation(() => new Promise((done) => resolve.push(done)));
    dispose = render(() => <ProblemsPanel />, root);
    await new Promise((done) => setTimeout(done, 0));
    setState("problemsVersion", 1);
    await new Promise((done) => setTimeout(done, 0));

    expect(resolve).toHaveLength(2);
    resolve[1]([problem(2)]);
    await new Promise((done) => setTimeout(done, 0));
    resolve[0]([problem(1)]);
    await new Promise((done) => setTimeout(done, 0));

    expect(root.textContent).toContain("entries/entry-2.md");
    expect(root.textContent).not.toContain("entries/entry-1.md");
  });

  it("opens a row's note, and offers nothing for a path that is not a note", async () => {
    hostMock.workspaceProblems.mockResolvedValue([
      problem(0),
      { ...problem(1), path: ".notes-app/types/item.json" },
      { ...problem(2), path: "" },
    ]);
    dispose = render(() => <ProblemsPanel />, root);
    await new Promise((resolve) => setTimeout(resolve, 50));
    const rows = [...root.querySelectorAll<HTMLElement>(".problems-panel-item")];

    rows[0].querySelector<HTMLButtonElement>("button")!.click();
    rows[0].querySelector("p")!.click();
    expect(openNote.mock.calls).toEqual([["entries/entry-0.md"], ["entries/entry-0.md"]]);
    for (const row of rows.slice(1)) {
      expect(row.querySelector("button")).toBeNull();
      row.click();
    }
    expect(openNote).toHaveBeenCalledTimes(2);
  });

  it("reports an endpoint failure in the panel", async () => {
    hostMock.workspaceProblems.mockRejectedValueOnce(new Error("index unavailable"));
    dispose = render(() => <ProblemsPanel />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(root.querySelector("[role='alert']")?.textContent).toContain("index unavailable");
  });

  it("shows block and note review rows with explicit Confirm and Dismiss actions", async () => {
    const fingerprint = { path: "Alpha.md", heading_path: [], kind: "paragraph", content_hash: "hash", occurrence_rank: 0 };
    const blockReview: IdentityReview = {
      block_id: "block:1",
      from_path: "Alpha.md",
      anchor: "part-a",
      fingerprint,
      excerpt: "old words",
      candidates: [{ block_id: "block:2", path: "Bravo.md", matched_by: "authored_anchor", line: 3, excerpt: "new words" }],
      probable_move: true,
    };
    const noteReview: NoteIdentityReview = {
      note_id: "note:1",
      from_path: "Alpha.md",
      candidate_paths: ["Charlie.md"],
    };
    hostMock.noteIdentityReviews.mockResolvedValue([noteReview]);
    setCatalog("reviews", [blockReview]);
    setCatalog("noteIdentityReviews", [noteReview]);
    dispose = render(() => <ProblemsPanel />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const list = root.querySelector<HTMLElement>("[aria-label='Identity reviews'][role='list']")!;
    expect(list.querySelectorAll("[role='listitem']")).toHaveLength(2);
    expect(list.textContent).toContain("^part-a");
    expect(list.textContent).toContain("Charlie.md");
    await vi.waitFor(() => expect(list.textContent).toContain("It read: “old words”"));
    expect(list.textContent).toContain("Line 3: “new words”");

    const buttons = [...list.querySelectorAll<HTMLButtonElement>("button")];
    const confirmBlock = buttons.find((button) => button.textContent?.includes("Confirm same block"))!;
    const dismissBlock = buttons.find((button) => button.textContent === "Dismiss block review")!;
    const confirmNote = buttons.find((button) => button.textContent?.includes("Confirm relink"))!;
    const dismissNote = buttons.find((button) => button.textContent === "Dismiss note review")!;
    for (const button of [confirmBlock, dismissBlock, confirmNote, dismissNote]) {
      expect(button.tabIndex).toBe(0);
    }
    confirmBlock.click();
    await new Promise((resolve) => setTimeout(resolve, 0));
    dismissBlock.click();
    await new Promise((resolve) => setTimeout(resolve, 0));
    confirmNote.click();
    await new Promise((resolve) => setTimeout(resolve, 0));
    dismissNote.click();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(hostMock.blockIdentityRelink).toHaveBeenCalledWith("block:1", "block:2");
    expect(hostMock.blockIdentityDismiss).toHaveBeenCalledWith("block:1", ["block:2"]);
    expect(hostMock.noteIdentityRelink).toHaveBeenCalledWith("Alpha.md", "Charlie.md");
    expect(hostMock.noteIdentityDismiss).toHaveBeenCalledWith("note:1", ["Charlie.md"]);
  });

  it("keeps Dismiss available when a review has no unique confirmation candidate", async () => {
    const fingerprint = { path: "Alpha.md", heading_path: [], kind: "paragraph", content_hash: "hash", occurrence_rank: 0 };
    setCatalog("reviews", [{
      block_id: "block:1",
      from_path: "Alpha.md",
      anchor: null,
      fingerprint,
      excerpt: null,
      candidates: [],
      probable_move: false,
    }]);
    setCatalog("noteIdentityReviews", [{
      note_id: "note:1",
      from_path: "Entry.md",
      candidate_paths: [
        "Group/Archive/Entry from the first planning session.md",
        "Group/Archive/Entry from the second planning session.md",
      ],
    }]);
    dispose = render(() => <ProblemsPanel />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const rows = [...root.querySelectorAll<HTMLElement>("[aria-label='Identity reviews'][role='list'] [role='listitem']")];
    expect(rows).toHaveLength(2);
    const blockConfirm = [...rows[0].querySelectorAll<HTMLButtonElement>("button")]
      .find((button) => button.textContent === "Confirm")!;
    const noteConfirm = [...rows[1].querySelectorAll<HTMLButtonElement>("button")]
      .find((button) => button.textContent === "Confirm relink")!;
    expect(blockConfirm.disabled).toBe(true);
    expect(noteConfirm.disabled).toBe(true);
    expect(rows[0].textContent).toContain("Dismiss block review");
    expect(rows[1].textContent).toContain("Dismiss note review");
  });

  it("serializes Confirm and Dismiss while an identity review action is pending", async () => {
    const fingerprint = { path: "Alpha.md", heading_path: [], kind: "paragraph", content_hash: "hash", occurrence_rank: 0 };
    setCatalog("reviews", [{
      block_id: "block:1",
      from_path: "Alpha.md",
      anchor: "part-a",
      fingerprint,
      excerpt: "old words",
      candidates: [{ block_id: "block:2", path: "Bravo.md", matched_by: "authored_anchor", line: 3, excerpt: "new words" }],
      probable_move: true,
    }]);
    let finishRelink!: (blockId: string) => void;
    hostMock.blockIdentityRelink.mockReturnValueOnce(new Promise<string>((resolve) => {
      finishRelink = resolve;
    }));
    dispose = render(() => <ProblemsPanel />, root);
    await new Promise((resolve) => setTimeout(resolve, 0));

    const confirm = [...root.querySelectorAll<HTMLButtonElement>("button")]
      .find((button) => button.textContent?.includes("Confirm same block"))!;
    const dismiss = [...root.querySelectorAll<HTMLButtonElement>("button")]
      .find((button) => button.textContent === "Dismiss block review")!;
    confirm.click();
    expect(hostMock.blockIdentityRelink).toHaveBeenCalledTimes(1);
    expect(dismiss.disabled).toBe(true);
    dismiss.click();
    expect(hostMock.blockIdentityDismiss).not.toHaveBeenCalled();

    finishRelink("block:1");
    await new Promise((resolve) => setTimeout(resolve, 0));
  });

  const settle = () => new Promise((resolve) => setTimeout(resolve, 50));
  const shownText = () => {
    const copy = root.cloneNode(true) as HTMLElement;
    copy.querySelectorAll("[hidden]").forEach((element) => element.remove());
    return copy.textContent ?? "";
  };
  const choose = (label: string) => [...root.querySelectorAll<HTMLButtonElement>(".problems-panel-filters button")]
    .find((button) => button.textContent === label)!.click();

  function seedEveryList() {
    hostMock.workspaceConflicts.mockResolvedValue([
      { kind: "sync_copy", copy: "entries/copy.md", original: "entries/entry.md", provider: "sync" },
    ]);
    themeMock.warnings = [{ path: ".notes-app/themes/alpha.json", message: "Contrast is low." }];
    setCatalog("noteIdentityReviews", [{ from_path: "entries/moved.md", candidate_paths: ["entries/new.md"] } as never]);
  }

  it("shows every list under All and only its own under each filter", async () => {
    hostMock.workspaceProblems.mockResolvedValue([problem(1)]);
    seedEveryList();
    dispose = render(() => <ProblemsPanel />, root);
    await settle();
    const marks = {
      problem: "Entry 1 has an invalid value.",
      conflict: "Sync copy · entries/copy.md",
      review: "entries/moved.md",
      theme: "Contrast is low.",
    };
    for (const mark of Object.values(marks)) expect(shownText()).toContain(mark);

    for (const [label, own] of [["Conflicts", "conflict"], ["Reviews", "review"], ["Theme", "theme"]] as const) {
      choose(label);
      for (const [name, mark] of Object.entries(marks)) {
        if (name === own) expect(shownText()).toContain(mark);
        else expect(shownText()).not.toContain(mark);
      }
    }
  });

  it("keeps the other lists when one request fails", async () => {
    seedEveryList();
    hostMock.workspaceProblems.mockRejectedValue(new Error("problems unavailable"));
    dispose = render(() => <ProblemsPanel />, root);
    await settle();

    expect(shownText()).toContain("problems unavailable");
    expect(shownText()).toContain("Sync copy · entries/copy.md");
    expect(shownText()).toContain("Contrast is low.");
  });
  it("shrinks a scrolled list again and again, and each row still opens the note it shows", async () => {
    let left = Array.from({ length: 100 }, (_, index) => problem(index));
    hostMock.workspaceProblems.mockResolvedValueOnce(left);
    dispose = render(() => <ProblemsPanel />, root);
    await new Promise((resolve) => setTimeout(resolve, 50));
    const scroller = root.querySelector<HTMLElement>(".problems-panel-scroll")!;
    Object.defineProperty(scroller, "scrollTop", { configurable: true, writable: true, value: 0 });
    // Down, back and down again: rows come and go, as they do under a real wheel.
    for (const top of [2000, 4000, 8160, 3000, 0, 5000, 8160]) {
      scroller.scrollTop = top;
      scroller.dispatchEvent(new Event("scroll"));
      await new Promise((resolve) => setTimeout(resolve, 0));
    }

    let version = 0;
    for (const gone of [90, 95, 85, 97]) {
      left = left.filter((entry) => entry.path !== `entries/entry-${gone}.md`);
      hostMock.workspaceProblems.mockResolvedValueOnce(left);
      setState("problemsVersion", ++version);
      await new Promise((resolve) => setTimeout(resolve, 10));
      const shown = [...root.querySelectorAll<HTMLElement>(".problems-panel-item")];
      const paths = shown.map((element) => element.querySelector("strong")!.textContent!);
      expect(paths).not.toContain(`entries/entry-${gone}.md`);
      expect(paths).toContain("entries/entry-99.md");
      for (const [index, element] of shown.entries()) {
        element.click();
        expect(openNote).toHaveBeenLastCalledWith(paths[index]);
      }
    }
  });

});
