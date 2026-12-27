// @vitest-environment jsdom
import { render } from "solid-js/web";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { hostMock, editorMock } = vi.hoisted(() => ({
  hostMock: { propertyKeys: vi.fn(), relationSchemas: vi.fn() },
  editorMock: { currentNoteEditor: vi.fn(), insertIntoEditor: vi.fn() },
}));
vi.mock("../../host", () => ({ host: hostMock }));
vi.mock("../library/editorBridge", () => editorMock);

import { flush, restoreDialog, stubDialog } from "../definitions/testDialog";
import { InsertViewDialog } from "./InsertViewDialog";
import { viewBlockText } from "./viewBlockText";

let root: HTMLDivElement;
let dispose: (() => void) | undefined;
let view: EditorView;

beforeEach(() => {
  stubDialog();
  hostMock.propertyKeys.mockReset().mockResolvedValue([{ key: "status", notes: 2 }]);
  hostMock.relationSchemas.mockReset().mockResolvedValue({ relations: [{ name: "part_of" }] });
  editorMock.insertIntoEditor.mockReset();
  view = new EditorView({ state: EditorState.create({ doc: "" }), parent: document.body });
  editorMock.currentNoteEditor.mockReset().mockReturnValue({ view });
  root = document.createElement("div");
  document.body.append(root);
  dispose = render(() => <InsertViewDialog />, root);
});
afterEach(() => {
  dispose?.();
  view.destroy();
  document.body.replaceChildren();
  restoreDialog();
});

const field = <T extends HTMLElement>(label: string) => root.querySelector<T>(`[aria-label="${label}"]`)!;
const choose = (kind: string) => {
  const select = field<HTMLSelectElement>("Kind");
  select.value = kind;
  select.dispatchEvent(new Event("change", { bubbles: true }));
};
const type = (label: string, value: string) => {
  const input = field<HTMLInputElement>(label);
  input.value = value;
  input.dispatchEvent(new InputEvent("input", { bubbles: true }));
};
const insert = () => root.querySelector<HTMLButtonElement>('button[type="submit"]')!.click();
const inserted = () => editorMock.insertIntoEditor.mock.calls[0]?.[1] as string | undefined;

describe("insert a view", () => {
  it("writes a table block with the chosen properties", async () => {
    await flush();
    type("Name (optional)", "Open items");
    type("Only notes in folder (optional)", "Group/");
    root.querySelector<HTMLInputElement>('input[type="checkbox"]')!.click();
    insert();
    expect(inserted()).toBe(
      '```view\n{"kind":"table","name":"Open items","source":{"folder":"Group"},"fields":[{"file":"name"},"status"]}\n```',
    );
  });

  it("asks for a board's column property before writing anything", async () => {
    await flush();
    choose("board");
    insert();
    expect(inserted()).toBeUndefined();
    expect(root.querySelector('[role="alert"]')?.textContent).toContain("columns");
    type("Property for the columns", "status");
    insert();
    expect(inserted()).toBe('```view\n{"kind":"board","source":"notes","column_field":"status"}\n```');
  });

  it("names the relation a tree or graph follows", () => {
    const answers = { name: "", folder: "", fields: [], column: "", relation: "part_of" };
    expect(viewBlockText({ ...answers, kind: "tree" })).toContain('"tree":{"predicate":"part_of"}');
    expect(viewBlockText({ ...answers, kind: "graph" })).toContain('"edge_predicates":["part_of"]');
  });
});
