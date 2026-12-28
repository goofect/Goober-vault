// @vitest-environment jsdom
import { render } from "solid-js/web";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { QueryRow, SavedViewSpec } from "../../host";

const hostMock = vi.hoisted(() => ({ noteRead: vi.fn(), savedViewWriteBack: vi.fn() }));
const sessionMock = vi.hoisted(() => vi.fn());
vi.mock("../../host", () => ({
  host: hostMock,
  errorText: (error: unknown) => String((error as { message?: unknown })?.message ?? error),
}));
vi.mock("../editor/registry", () => ({ editorSessionFor: sessionMock }));
vi.mock("../../state/vault", () => ({ state: { vaultKey: "vault" } }));

import { movableField, writeCardMove } from "./boardDrag";
import { QueryBoard } from "./QueryBoard";

const row = (note: string): QueryRow => ({
  entity_id: note, note, modified: null, block_id: null, kind: null, properties: [], formulas: {},
});
const view = { name: "Board", fields: [{ file: "name" as const }], group_by: "status", column_field: null };
const groups = [
  { value: "open", entity_ids: ["Alpha.md"] },
  { value: "done", entity_ids: ["Beta.md"] },
  { value: null, entity_ids: ["Gamma.md"] },
];
const rows = [row("Alpha.md"), row("Beta.md"), row("Gamma.md")];

let root: HTMLDivElement;
let dispose: (() => void) | undefined;
const originalRect = HTMLElement.prototype.getBoundingClientRect;
const clientHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientHeight");

beforeEach(() => {
  const rect = { x: 0, y: 0, top: 0, left: 0, right: 720, bottom: 240, width: 720, height: 240, toJSON() {} };
  HTMLElement.prototype.getBoundingClientRect = () => rect as DOMRect;
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 240 });
  document.documentElement.style.setProperty("--row-height", "28px");
  hostMock.noteRead.mockReset().mockResolvedValue({ revision: { hash: "one" } });
  hostMock.savedViewWriteBack.mockReset().mockResolvedValue({ outcome: "saved", revision: { hash: "two" } });
  sessionMock.mockReset();
});

afterEach(() => {
  dispose?.();
  root?.remove();
  HTMLElement.prototype.getBoundingClientRect = originalRect;
  if (clientHeight) Object.defineProperty(HTMLElement.prototype, "clientHeight", clientHeight);
  else delete (HTMLElement.prototype as { clientHeight?: number }).clientHeight;
});

async function mount(onMove?: (row: QueryRow, value: unknown) => void) {
  root = document.createElement("div");
  document.body.append(root);
  dispose = render(() => (
    <QueryBoard view={view} groups={groups} rows={rows} partial={false} boardKey="test" onMove={onMove} />
  ), root);
  await new Promise((resolve) => setTimeout(resolve, 0));
}
const card = (name: string) => [...root.querySelectorAll<HTMLElement>(".workspace-board-card")]
  .find((entry) => entry.title === name)!;
const column = (label: string) => [...root.querySelectorAll<HTMLElement>(".workspace-board-column")]
  .find((entry) => entry.querySelector(".workspace-board-group-label")!.textContent === label)!;
function drag(type: string, target: HTMLElement, data = new Map<string, string>()) {
  const event = new Event(type, { bubbles: true, cancelable: true });
  Object.defineProperty(event, "dataTransfer", {
    value: { setData: (key: string, value: string) => data.set(key, value), get types() { return [...data.keys()]; } },
  });
  target.dispatchEvent(event);
  return event;
}

describe("moving a board card", () => {
  it("moves a card dragged onto another column, and only there", async () => {
    const move = vi.fn();
    await mount(move);
    expect(card("Alpha.md").getAttribute("draggable")).toBe("true");

    drag("dragstart", card("Alpha.md"));
    // Its own column and the column without a value take nothing.
    expect(drag("dragover", column("status: open")).defaultPrevented).toBe(false);
    expect(drag("dragover", column("status: No value")).defaultPrevented).toBe(false);
    expect(drag("dragover", column("status: done")).defaultPrevented).toBe(true);
    drag("drop", column("status: done"));
    expect(move).toHaveBeenCalledOnce();
    expect(move).toHaveBeenCalledWith(rows[0], "done");

    // A drop with no card in hand does nothing.
    drag("drop", column("status: done"));
    expect(move).toHaveBeenCalledOnce();
  });

  it("moves the focused card with Alt and an arrow key, skipping the column without a value", async () => {
    const move = vi.fn();
    await mount(move);
    const press = (label: string, key: string) => column(label).querySelector<HTMLElement>("[role='listbox']")!
      .dispatchEvent(new KeyboardEvent("keydown", { key, altKey: true, bubbles: true, cancelable: true }));

    press("status: open", "ArrowRight");
    expect(move).toHaveBeenLastCalledWith(rows[0], "done");
    press("status: done", "ArrowRight");
    expect(move).toHaveBeenCalledOnce();
    press("status: No value", "ArrowLeft");
    expect(move).toHaveBeenLastCalledWith(rows[2], "done");
  });

  it("offers no moving when the board cannot write", async () => {
    await mount();
    expect(card("Alpha.md").getAttribute("draggable")).not.toBe("true");
    drag("dragstart", card("Alpha.md"));
    expect(drag("dragover", column("status: done")).defaultPrevented).toBe(false);
  });

  it("is offered only when the view's drop sets the field it groups by", () => {
    const spec = (over: Partial<SavedViewSpec>) => ({ group_by: "status", column_field: null, on_drop: { set: "status" }, ...over }) as SavedViewSpec;
    expect(movableField(spec({}))).toBe("status");
    expect(movableField(spec({ group_by: null, column_field: "status" }))).toBe("status");
    expect(movableField(spec({ on_drop: null }))).toBeNull();
    expect(movableField(spec({ column_field: "owner", on_drop: { set: "owner" } }))).toBeNull();
  });

  it("writes the column's value at the revision it read", async () => {
    await expect(writeCardMove("v", rows[0], "done")).resolves.toBe("Moved Alpha to done.");
    expect(hostMock.savedViewWriteBack).toHaveBeenCalledWith({
      action: "drop", view_id: "v", note_path: "Alpha.md", base: { hash: "one" }, target: { scope: "file" }, value: "done",
    });

    await writeCardMove("v", { ...rows[0], block_id: "block-1" }, "done");
    expect(hostMock.savedViewWriteBack).toHaveBeenLastCalledWith(expect.objectContaining({ target: { scope: "block", block_id: "block-1" } }));
  });

  it("says why a card was not moved", async () => {
    hostMock.savedViewWriteBack.mockResolvedValueOnce({ outcome: "conflict", disk: null, reason: null });
    await expect(writeCardMove("v", rows[0], "done")).resolves.toBe("Alpha was not moved because the note changed. Try again.");

    hostMock.savedViewWriteBack.mockRejectedValueOnce(new Error("no access"));
    await expect(writeCardMove("v", rows[0], "done")).resolves.toBe("Alpha could not be moved: no access");

    hostMock.savedViewWriteBack.mockClear();
    sessionMock.mockReturnValue({ status: () => ({ kind: "dirty" }) });
    await expect(writeCardMove("v", rows[0], "done")).resolves.toBe("Save Alpha.md first before moving its card.");
    expect(hostMock.savedViewWriteBack).not.toHaveBeenCalled();
  });
});

it("shrinks a scrolled column again and again without breaking", async () => {
  let left = Array.from({ length: 100 }, (_, index) => row(`entry-${index}.md`));
  const [rows, setRows] = createSignal(left);
  const grouped = () => [{ value: "open", entity_ids: rows().map((entry) => entry.entity_id) }];
  root = document.createElement("div");
  document.body.append(root);
  dispose = render(() => <QueryBoard view={view} groups={grouped()} rows={rows()} partial={false} />, root);
  await new Promise((resolve) => setTimeout(resolve, 50));
  const list = root.querySelector<HTMLElement>(".workspace-board-list")!;
  Object.defineProperty(list, "scrollTop", { configurable: true, writable: true, value: 0 });
  for (const top of [2800, 5600, 11200, 3600, 0, 5600, 11200]) {
    list.scrollTop = top;
    list.dispatchEvent(new Event("scroll"));
    await new Promise((resolve) => setTimeout(resolve, 0));
  }

  for (const gone of [90, 95, 85, 97]) {
    left = left.filter((entry) => entry.entity_id !== `entry-${gone}.md`);
    setRows(left);
    await new Promise((resolve) => setTimeout(resolve, 0));
    const titles = [...root.querySelectorAll(".workspace-board-card")].map((element) => element.getAttribute("title"));
    expect(titles).not.toContain(`entry-${gone}.md`);
    expect(titles).toContain("entry-99.md");
  }
});

it("keeps each column's scroll position when the columns change places", async () => {
  const [order, setOrder] = createSignal(groups.slice(0, 2));
  root = document.createElement("div");
  document.body.append(root);
  dispose = render(() => <QueryBoard view={view} groups={order()} rows={rows} partial={false} />, root);
  await new Promise((resolve) => setTimeout(resolve, 0));
  const lists = [...root.querySelectorAll<HTMLElement>(".workspace-board-list")];
  for (const list of lists) Object.defineProperty(list, "scrollTop", { configurable: true, writable: true, value: 300 });
  // A browser scrolls an element that it moves back to its start; jsdom has no scrolling.
  const columns = root.querySelector<HTMLElement>(".workspace-board-columns")!;
  const insert = columns.insertBefore.bind(columns);
  columns.insertBefore = <T extends Node>(node: T, before: Node | null): T => {
    (node as unknown as Element).querySelector(".workspace-board-list")!.scrollTop = 0;
    return insert(node, before) as T;
  };

  setOrder([groups[1], groups[0]]);
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect([...root.querySelectorAll(".workspace-board-list")]).toEqual([lists[1], lists[0]]);
  expect(lists.map((list) => list.scrollTop)).toEqual([300, 300]);
});

it("keeps a column in its place once its last card has left, so the card can go back", async () => {
  const [shown, setShown] = createSignal(groups);
  const move = vi.fn();
  root = document.createElement("div");
  document.body.append(root);
  dispose = render(() => <QueryBoard view={view} groups={shown()} rows={rows} partial={false} boardKey="kept" onMove={move} />, root);
  await new Promise((resolve) => setTimeout(resolve, 0));

  setShown([{ value: "done", entity_ids: ["Alpha.md", "Beta.md"] }, groups[2]]);
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect([...root.querySelectorAll(".workspace-board-group-label")].map((label) => label.textContent))
    .toEqual(["status: open", "status: done", "status: No value"]);
  expect(column("status: open").textContent).toContain("No entries.");
  column("status: done").querySelector<HTMLElement>("[role='listbox']")!
    .dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowLeft", altKey: true, bubbles: true, cancelable: true }));
  expect(move).toHaveBeenCalledWith(rows[1], "open");
});

it.each([
  ["grouping field", { group_by: "stage" }],
  ["drop field", { on_drop: { set: "stage" } }],
  ["view", { id: "other" }],
])("drops the columns it kept empty when the %s changes", async (_, change) => {
  const [shown, setShown] = createSignal({ view: { ...view, id: "board" }, groups });
  root = document.createElement("div");
  document.body.append(root);
  dispose = render(() => <QueryBoard view={shown().view} groups={shown().groups} rows={rows} partial={false} />, root);
  await new Promise((resolve) => setTimeout(resolve, 0));

  setShown({ view: { ...view, id: "board", ...change }, groups: [groups[1]] });
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(root.querySelectorAll(".workspace-board-column")).toHaveLength(1);
});
