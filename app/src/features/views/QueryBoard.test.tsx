// @vitest-environment jsdom
import { createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, expect, it } from "vitest";
import type { QueryRow } from "../../host";
import type { CardMoves } from "./boardDrag";
import { BoardColumns, type BoardColumnData } from "./QueryBoard";

const row = (index: number): QueryRow => ({
  entity_id: `entry-${index}`, note: `entry-${index}.md`, modified: null, block_id: null, kind: null,
  properties: [], formulas: {},
});
const column = (count: number): BoardColumnData => ({
  value: "Alpha", label: "status: Alpha", count, rows: Array.from({ length: count }, (_, index) => row(index)),
});
const moves: CardMoves = {
  enabled: () => false, dragStart() {}, dragEnd() {}, dragOver() {}, drop() {}, keyDown: () => false,
} as unknown as CardMoves;

let root: HTMLDivElement;
let dispose: (() => void) | undefined;
const originalRect = HTMLElement.prototype.getBoundingClientRect;
const clientHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientHeight");

beforeEach(() => {
  HTMLElement.prototype.getBoundingClientRect = () => ({
    x: 0, y: 0, top: 0, left: 0, right: 320, bottom: 240, width: 320, height: 240, toJSON() {},
  }) as DOMRect;
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 240 });
  root = document.createElement("div");
  document.body.append(root);
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  root.remove();
  HTMLElement.prototype.getBoundingClientRect = originalRect;
  if (clientHeight) Object.defineProperty(HTMLElement.prototype, "clientHeight", clientHeight);
  else Reflect.deleteProperty(HTMLElement.prototype, "clientHeight");
});

it("draws the cards of a board in a note when a column fills again, and follows its scrolling", async () => {
  const [count, setCount] = createSignal(1);
  dispose = render(() => (
    <BoardColumns name="Board" columns={[column(count())]} fields={[]} partial={false} readOnly board="board" moves={moves} />
  ), root);
  const settle = () => new Promise((resolve) => setTimeout(resolve, 20));
  await settle();
  setCount(0);
  await settle();
  setCount(200);
  await settle();
  expect(root.querySelectorAll("[role='listitem']").length).toBeGreaterThan(0);

  const list = root.querySelector<HTMLElement>(".workspace-board-list")!;
  list.scrollTop = 12_000;
  list.dispatchEvent(new Event("scroll"));
  await settle();
  expect([...root.querySelectorAll("[role='listitem']")].map((card) => card.getAttribute("aria-posinset"))).toContain("110");
});
