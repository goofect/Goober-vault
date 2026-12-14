// @vitest-environment jsdom
import { EditorSelection, EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { afterEach, describe, expect, it, vi } from "vitest";
import { noteEditorExtensions, type EditorHooks } from "./extensions";

const hooks: EditorHooks = {
  onEdit: () => {},
  undo: () => false,
  redo: () => false,
  onSave: () => {},
  onBlur: () => {},
  onFollowLink: () => {},
};

let view: EditorView | undefined;

afterEach(() => {
  view?.destroy();
  view = undefined;
  document.body.replaceChildren();
});

function mountEditor(doc: string, selection = EditorSelection.cursor(0)): EditorView {
  const parent = document.createElement("div");
  document.body.append(parent);
  view = new EditorView({
    parent,
    state: EditorState.create({ doc, selection, extensions: noteEditorExtensions(hooks) }),
  });
  return view;
}

function dragEvent(target: HTMLElement, dataTransfer: {
  effectAllowed: string;
  setData: ReturnType<typeof vi.fn>;
  setDragImage: ReturnType<typeof vi.fn>;
}): Event {
  const event = new Event("dragstart", { bubbles: true, cancelable: true });
  Object.defineProperty(event, "dataTransfer", { value: dataTransfer });
  target.dispatchEvent(event);
  return event;
}

describe("block drag ghost", () => {
  it("shows the selected text as an inert drag image and cleans it up after dragging", () => {
    const editor = mountEditor("Alpha block", EditorSelection.range(0, 11));
    const setDragImage = vi.fn();
    const setData = vi.fn();
    const transfer = { effectAllowed: "none", setData, setDragImage };
    const event = dragEvent(editor.contentDOM, transfer);

    expect(event.defaultPrevented).toBe(false);
    expect(transfer.effectAllowed).toBe("copyMove");
    expect(setData).toHaveBeenCalledWith("Text", "Alpha block");
    expect(setDragImage).toHaveBeenCalledOnce();
    const [ghost, x, y] = setDragImage.mock.calls[0]!;
    expect(ghost).toBeInstanceOf(HTMLElement);
    expect(ghost.className).toBe("editor-block-drag-ghost");
    expect(ghost.textContent).toBe("Alpha block");
    expect(ghost.getAttribute("aria-hidden")).toBe("true");
    expect([x, y]).toEqual([8, 8]);
    expect(ghost.isConnected).toBe(true);

    editor.contentDOM.dispatchEvent(new Event("dragend", { bubbles: true }));
    expect(ghost.isConnected).toBe(false);
  });

  it("leaves the browser drag image alone when there is no selected text", () => {
    const editor = mountEditor("Alpha block");
    const setDragImage = vi.fn();

    dragEvent(editor.contentDOM, { effectAllowed: "none", setData: vi.fn(), setDragImage });

    expect(setDragImage).not.toHaveBeenCalled();
    expect(document.querySelector(".editor-block-drag-ghost")).toBeNull();
  });

  it("keeps the native drag when the browser rejects the custom image", () => {
    const editor = mountEditor("Alpha block", EditorSelection.range(0, 11));
    const setDragImage = vi.fn(() => { throw new Error("unsupported drag image"); });
    const event = dragEvent(editor.contentDOM, { effectAllowed: "none", setData: vi.fn(), setDragImage });

    expect(event.defaultPrevented).toBe(false);
    expect(document.querySelector(".editor-block-drag-ghost")).toBeNull();
  });

  it("bounds the one-line preview and keeps Unicode code points intact", () => {
    const selected = `${"a".repeat(119)}🙂z`;
    const editor = mountEditor(selected, EditorSelection.range(0, selected.length));
    const setDragImage = vi.fn();

    dragEvent(editor.contentDOM, { effectAllowed: "none", setData: vi.fn(), setDragImage });

    const [ghost] = setDragImage.mock.calls[0]!;
    expect(ghost.textContent).toBe(`${"a".repeat(119)}🙂…`);
  });
});
