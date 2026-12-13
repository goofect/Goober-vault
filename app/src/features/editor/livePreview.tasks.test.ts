// @vitest-environment jsdom
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { afterEach, describe, expect, it } from "vitest";
import type { TaskStatusDefinition } from "../../host/types";
import { noteEditorExtensions } from "./extensions";

let view: EditorView | undefined;
afterEach(() => {
  view?.destroy();
  document.body.replaceChildren();
});

function open(doc: string, statuses?: TaskStatusDefinition[]) {
  view = new EditorView({
    parent: document.body,
    state: EditorState.create({
      doc,
      extensions: noteEditorExtensions({
        onEdit: () => {},
        undo: () => false,
        redo: () => false,
        onSave: () => {},
        onBlur: () => {},
        onFollowLink: () => {},
        taskStatuses: () => statuses,
      }),
    }),
  });
  const boxes = () => [...document.querySelectorAll<HTMLInputElement>(".cm-lp-task")];
  return { view, boxes };
}

const status = (character: string, counts: TaskStatusDefinition["counts"]): TaskStatusDefinition =>
  ({ character, label: `${counts} ${character}`, counts });

describe("task checkboxes", () => {
  it("draws any status character, and without a map completes with x", () => {
    const { view, boxes } = open("- [/] item\n- [X] done\n- [🙂] face\n");
    expect(boxes().map((box) => box.checked)).toEqual([false, true, false]);
    boxes()[2]!.click();
    boxes()[1]!.click();
    expect(view.state.doc.toString()).toBe("- [/] item\n- [ ] done\n- [x] face\n");
  });

  it("follows the declared map and the core's toggle rule", () => {
    const { view, boxes } = open("- [x] old\n- [v] done\n- [-] dropped\n", [status("-", "excluded"), status("v", "complete")]);
    expect(boxes().map((box) => [box.checked, box.title])).toEqual([[false, "Status x"], [true, "complete v"], [false, "excluded -"]]);
    boxes()[0]!.click();
    boxes()[1]!.click();
    boxes()[2]!.click();
    expect(view.state.doc.toString()).toBe("- [v] old\n- [ ] done\n- [v] dropped\n");
  });

  it("leaves a task alone when no complete status is declared", () => {
    const { view, boxes } = open("- [ ] item\n", [status("/", "open")]);
    boxes()[0]!.click();
    expect(view.state.doc.toString()).toBe("- [ ] item\n");
  });
});
