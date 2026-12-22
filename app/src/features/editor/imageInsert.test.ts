// @vitest-environment jsdom
import { EditorState, type Extension } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { afterEach, describe, expect, it, vi } from "vitest";
import { guardFileDrops, imageInsert, type ImageInsertHooks, imagesToInsert, pastedImageName } from "./imageInsert";

Range.prototype.getClientRects ??= () => [] as unknown as DOMRectList;

const file = (name: string, type: string) => new File([new Uint8Array([1, 2, 3])], name, { type });

/** jsdom has no DataTransfer; these are the two fields the editor reads. */
const transfer = (files: File[], types: string[] = ["Files"]) => ({ files, types }) as unknown as DataTransfer;

const views: EditorView[] = [];
afterEach(() => {
  for (const view of views.splice(0)) view.destroy();
});

function viewOf(doc: string, hooks: ImageInsertHooks | undefined, extra: Extension[] = []) {
  const parent = document.createElement("div");
  document.body.append(parent);
  const view = new EditorView({
    parent,
    state: EditorState.create({ doc, extensions: [imageInsert(hooks, () => new Date(2026, 11, 21, 9, 30, 5)), ...extra] }),
  });
  views.push(view);
  return view;
}

function send(view: EditorView, type: "paste" | "drop", data: DataTransfer) {
  const event = new Event(type, { bubbles: true, cancelable: true });
  Object.defineProperty(event, type === "paste" ? "clipboardData" : "dataTransfer", { value: data });
  view.contentDOM.dispatchEvent(event);
  return event;
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 20));

describe("imagesToInsert", () => {
  it("takes PNG, JPEG, GIF and WebP files only", () => {
    const files = [
      file("a.png", "image/png"),
      file("b.jpg", "image/jpeg"),
      file("c.gif", "image/gif"),
      file("d.webp", "image/webp"),
      file("e.svg", "image/svg+xml"),
      file("f.pdf", "application/pdf"),
    ];
    expect(imagesToInsert(transfer(files), "drop").map((f) => f.name)).toEqual(["a.png", "b.jpg", "c.gif", "d.webp"]);
  });

  it("leaves a paste that also carries text to the text", () => {
    const data = transfer([file("a.png", "image/png")], ["text/plain", "Files"]);
    expect(imagesToInsert(data, "paste")).toEqual([]);
    expect(imagesToInsert(data, "drop")).toHaveLength(1);
  });
});

describe("pastedImageName", () => {
  it("names a pasted image by local time", () => {
    expect(pastedImageName("image/png", new Date(2026, 11, 21, 9, 30, 5))).toBe("Pasted image 20261221093005.png");
    expect(pastedImageName("image/jpeg", new Date(2026, 0, 2, 3, 4, 5))).toBe("Pasted image 20260102030405.jpg");
  });
});

describe("imageInsert", () => {
  it("saves a pasted image under its time name and links it at the cursor", async () => {
    const save = vi.fn(async (name: string) => `Group/${name}`);
    const view = viewOf("ab", { save, failed: vi.fn() });
    view.dispatch({ selection: { anchor: 1 } });
    const event = send(view, "paste", transfer([file("image.png", "image/png")]));
    expect(event.defaultPrevented).toBe(true);
    await settle();
    expect(save).toHaveBeenCalledWith("Pasted image 20261221093005.png", new Uint8Array([1, 2, 3]));
    expect(view.state.doc.toString()).toBe("a![[Pasted image 20261221093005.png]]b");
  });

  it("keeps a dropped file's name and uses the saved name in the link", async () => {
    const save = vi.fn(async () => "photo 2.png");
    const view = viewOf("ab", { save, failed: vi.fn() });
    vi.spyOn(view, "posAtCoords").mockReturnValue(2 as never);
    send(view, "drop", transfer([file("photo.png", "image/png")]));
    await settle();
    expect(save).toHaveBeenCalledWith("photo.png", expect.any(Uint8Array));
    expect(view.state.doc.toString()).toBe("ab![[photo 2.png]]");
  });

  it("follows edits made while the image is being saved", async () => {
    let finish!: (path: string) => void;
    const view = viewOf("ab", { save: () => new Promise((resolve) => (finish = resolve)), failed: vi.fn() });
    view.dispatch({ selection: { anchor: 2 } });
    send(view, "paste", transfer([file("image.png", "image/png")]));
    await settle();
    view.dispatch({ changes: { from: 0, insert: "new " } });
    finish("x.png");
    await settle();
    expect(view.state.doc.toString()).toBe("new ab![[x.png]]");
  });

  it("inserts nothing and reports a failed save", async () => {
    const failed = vi.fn();
    const view = viewOf("ab", {
      save: () => Promise.reject({ code: "attachment_too_large", message: "Too big." }),
      failed,
    });
    send(view, "paste", transfer([file("image.png", "image/png")]));
    await settle();
    expect(view.state.doc.toString()).toBe("ab");
    expect(failed).toHaveBeenCalledWith("Too big.");
  });

  it("says so, and inserts nothing, when the note was closed during the save", async () => {
    let finish!: (path: string) => void;
    const failed = vi.fn();
    const view = viewOf("ab", { save: () => new Promise((resolve) => (finish = resolve)), failed });
    send(view, "paste", transfer([file("image.png", "image/png")]));
    await settle();
    view.setState(EditorState.create({ doc: "other", extensions: [imageInsert(undefined)] }));
    finish("x.png");
    await settle();
    expect(view.state.doc.toString()).toBe("other");
    expect(failed).toHaveBeenCalledWith(expect.stringContaining("x.png"));
  });

  it("writes nothing in a read-only note, and never lets a file land as text", async () => {
    const save = vi.fn(async () => "x.png");
    const view = viewOf("ab", { save, failed: vi.fn() }, [EditorState.readOnly.of(true)]);
    const event = send(view, "drop", transfer([file("photo.png", "image/png")]));
    await settle();
    expect(event.defaultPrevented).toBe(true);
    expect(save).not.toHaveBeenCalled();
    expect(view.state.doc.toString()).toBe("ab");
  });

  it("refuses a dropped file that is not a supported image", async () => {
    const failed = vi.fn();
    const save = vi.fn(async () => "x");
    const view = viewOf("ab", { save, failed });
    const event = send(view, "drop", transfer([file("a.pdf", "application/pdf")]));
    await settle();
    expect(event.defaultPrevented).toBe(true);
    expect(save).not.toHaveBeenCalled();
    expect(failed).toHaveBeenCalledWith(expect.stringContaining("PNG"));
  });

  it("leaves a text paste to the editor", async () => {
    const save = vi.fn(async () => "x");
    const view = viewOf("ab", { save, failed: vi.fn() });
    const data = Object.assign(transfer([file("a.png", "image/png")], ["text/plain", "Files"]), {
      getData: (type: string) => (type === "text/plain" ? "words" : ""),
    });
    send(view, "paste", data);
    await settle();
    expect(save).not.toHaveBeenCalled();
    expect(view.state.doc.toString()).toBe("wordsab");
  });
});

describe("imageInsert in a read-only note", () => {
  it.each(["paste", "drop"] as const)("says why a %s image was not added", async (type) => {
    const save = vi.fn(async () => "x");
    const failed = vi.fn();
    const view = viewOf("ab", { save, failed }, [EditorState.readOnly.of(true)]);
    const event = send(view, type, transfer([file("a.png", "image/png")]));
    await settle();
    expect(event.defaultPrevented).toBe(true);
    expect(save).not.toHaveBeenCalled();
    expect(failed).toHaveBeenCalledWith("Read-only note: image not added.");
    expect(view.state.doc.toString()).toBe("ab");
  });
});

describe("guardFileDrops", () => {
  it("keeps a file dropped outside the editor from replacing the app", () => {
    const stop = guardFileDrops(window);
    const drag = (types: string[]) => {
      const event = new Event("dragover", { bubbles: true, cancelable: true });
      Object.defineProperty(event, "dataTransfer", { value: { types } });
      document.body.dispatchEvent(event);
      return event.defaultPrevented;
    };
    expect(drag(["Files"])).toBe(true);
    expect(drag(["text/plain"])).toBe(false);
    stop();
    expect(drag(["Files"])).toBe(false);
  });
});
