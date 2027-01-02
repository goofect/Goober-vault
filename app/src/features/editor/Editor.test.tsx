// @vitest-environment jsdom
import { EditorView } from "@codemirror/view";
import { createSignal, Show } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { SourceEdit } from "../../host/types";
import { commands } from "../../commands";
import { state } from "../../state/vault";
import { blockDecorations } from "./blocks";
import { livePreviewPlugin } from "./livePreview";

const host = vi.hoisted(() => ({
  liveOpen: vi.fn(async (_k: string, _p: string, revision: number, source = "") => ({
    revision,
    blocks: [],
    pages: [], view_blocks: [...source.matchAll(/^(?: {0,3})(?:`{3,}|~{3,})[^\S\r\n]*view(?:\s|$)/gm)].map((match) => match.index!),
  })),
  liveEdit: vi.fn(async (_k: string, revision: number) => ({ revision, blocks: [], pages: [], view_blocks: [] as number[] })),
  liveClose: vi.fn(async () => {}),
  noteIdentityId: vi.fn(async () => null),
  noteSchemaIds: vi.fn(async () => [] as string[]),
  propertyInspector: vi.fn(async () => ({ task_statuses: [{ character: "v", label: "Verified", counts: "complete" }] })),
}));
vi.mock("../../host", () => ({ host, errorText: (error: unknown) => String(error) }));
const ownRules = vi.hoisted(() => ({ show: (_: { tags?: string; variables: Record<string, string> }) => {} }));
vi.mock("../rules", () => ({
  followOwnRuleStyles: (_host: unknown, _path: string, apply: typeof ownRules.show) => { ownRules.show = apply; return () => {}; },
  followNoteRuleStyles: () => () => {},
  liveBlockEnd: () => null,
  ruleLineStyles: () => [],
  setRuleLineStyles: { of: () => [] },
}));

import type { EditorBackend } from "./contract";
import { Editor, type EditorProps } from "./Editor";
import { loadDrafts, useDraftStore } from "./registry";
import { RecordPanel } from "../record/RecordPanel";
import { adoptLooks } from "../looks/looks";
import { showPropertiesOf } from "./shownProperties";
import type { NotePropertiesPlace } from "../../host";
import { setState } from "../../state/vault";

Range.prototype.getClientRects ??= () => [] as unknown as DOMRectList; // jsdom has no layout

let dispose: (() => void) | undefined;
afterEach(() => {
  dispose?.();
  dispose = undefined;
  host.noteSchemaIds.mockReset().mockResolvedValue([]);
  delete document.documentElement.dataset.theme;
  document.body.replaceChildren();
});

async function open(
  path: string | (() => string),
  text: string,
  indexVersion: () => number = () => 1,
  actions: Pick<EditorProps, "onFollowLink" | "onInstantiate" | "onRename" | "footer" | "properties" | "propertiesPlace"> = {},
) {
  const saved: SourceEdit[][][] = [];
  const at = typeof path === "string" ? () => path : path;
  const first = at();
  const revision = { size: text.length, mtime_ms: 1, hash: "h0" };
  const backend: EditorBackend = {
    read: async () => ({ path: at(), text, revision, note_entity_id: null, lossy: false, vault_read_only: false }),
    save: async () => ({ outcome: "saved", revision }),
    saveEdits: async (_path, batches) => (saved.push(batches), { outcome: "saved", revision }),
    applyEdits: async (source) => source,
    check: async () => ({ state: "unchanged" }),
  };
  const root = document.createElement("div");
  document.body.append(root);
  dispose = render(() => (
    <Editor path={at()} backend={backend} vaultKey={first} scope="/vault" indexVersion={indexVersion()} {...actions} />
  ), root);
  const view = EditorView.findFromDOM(root.querySelector<HTMLElement>(".cm-content")!)!;
  await vi.waitFor(() => expect(view.state.doc.length).toBeGreaterThan(0));
  return { view, saved };
}

describe("Editor landmarks", () => {
  it("is a named group, so two panes do not make two regions with one name", async () => {
    await open("Alpha.md", "a");
    const editor = document.querySelector(".editor")!;
    expect(editor.tagName).toBe("DIV");
    expect(editor.getAttribute("role")).toBe("group");
    expect(editor.getAttribute("aria-label")).toBe("Editor");
  });
});

describe("Editor looks", () => {
  it("carries the tags of rules and the note's own look, and says when the look sets colors or a typeface", async () => {
    await open("Alpha.md", "a");
    const editor = document.querySelector<HTMLElement>(".editor")!;
    expect(editor.hasAttribute("data-style")).toBe(false);
    ownRules.show({ tags: "late", variables: { "--rule-accent": "red" } });
    adoptLooks({
      looks: [{ target: "note", name: "plain", by_hand: null, dark: [], values: [{ property: "background-color", value: "#102040" }] }],
      notes: { "Alpha.md": "plain", "Beta.md": "other" },
      css: "",
      themes: [],
    });
    expect(editor.dataset.style).toBe("late plain");
    // The look alone, which is what its block selects, so a rule's tag of the same name cannot.
    expect(editor.dataset.look).toBe("plain");
    expect(editor.hasAttribute("data-own-colors")).toBe(true);
    expect(editor.hasAttribute("data-own-paper")).toBe(true);
    expect(editor.style.getPropertyValue("--rule-accent")).toBe("red");
    expect(editor.hasAttribute("data-own-font")).toBe(false);
    adoptLooks({
      looks: [{ target: "note", name: "plain", by_hand: null, dark: [], values: [{ property: "font-family", value: "Georgia" }] }],
      notes: { "Alpha.md": "plain" },
      css: "",
      themes: [],
    });
    expect(editor.hasAttribute("data-own-font")).toBe(true);
    expect(editor.hasAttribute("data-own-colors")).toBe(false);
    // A text color alone brings no paper, so what floats over the note still needs a surface.
    adoptLooks({
      looks: [{ target: "note", name: "plain", by_hand: null, dark: [], values: [{ property: "color", value: "#102040" }] }],
      notes: { "Alpha.md": "plain" },
      css: "",
      themes: [],
    });
    expect(editor.hasAttribute("data-own-colors")).toBe(true);
    expect(editor.hasAttribute("data-own-paper")).toBe(false);
    adoptLooks({ looks: [], notes: {}, css: "", themes: [] });
    ownRules.show({ variables: {} });
    expect(editor.hasAttribute("data-style")).toBe(false);
    expect(editor.hasAttribute("data-own-colors")).toBe(false);
  });
});

describe("Editor line endings", () => {
  it("shows a CRLF note as separate lines", async () => {
    const { view } = await open("Crlf.md", "a\r\nb\r\nc");
    expect(view.state.doc.lines).toBe(3);
    expect(view.state.doc.toString()).toBe("a\nb\nc");
  });

  it("splits pasted CRLF into lines, so later offsets match the session", async () => {
    const { view } = await open("Lf.md", "a\nb");
    view.dispatch(view.state.replaceSelection("x\r\ny\r\n"));
    expect(view.state.doc.toString()).toBe("x\ny\na\nb");
    expect(view.state.doc.length).toBe(7);
  });
});

describe("Editor title", () => {
  it("keeps a refused name in the field with the reason", async () => {
    const onRename = vi.fn().mockRejectedValue(new Error("“Beta” already exists. Choose another name."));
    await open("Alpha.md", "a", undefined, { onRename });
    const title = document.querySelector<HTMLInputElement>(".editor-title")!;
    title.focus();
    title.value = "Beta";
    title.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    await vi.waitFor(() => expect(document.querySelector(".editor-title-error")?.textContent).toContain("already exists"));
    expect(title.value).toBe("Beta");
    expect(document.activeElement).toBe(title);
    title.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    await vi.waitFor(() => expect(document.querySelector(".editor-title-error")).toBeNull());
    expect(title.value).toBe("Alpha");
  });

  it("drops the reason when another note is shown", async () => {
    const [path, setPath] = createSignal("Alpha.md");
    const onRename = vi.fn().mockRejectedValue(new Error("“Beta” already exists."));
    await open(path, "a", undefined, { onRename });
    const title = document.querySelector<HTMLInputElement>(".editor-title")!;
    title.focus();
    title.value = "Beta";
    title.blur();
    await vi.waitFor(() => expect(document.querySelector(".editor-title-error")).not.toBeNull());
    setPath("Gamma.md");
    // Left by a click elsewhere, so the status bar still says it.
    expect(state.notice).toMatch(/^Alpha was not renamed\. .*already exists/);
    setPath("Alpha.md");
    expect(document.querySelector(".editor-title-error")).toBeNull();
  });

  it("says in the status bar that a rename was refused after another note was opened", async () => {
    const [path, setPath] = createSignal("Alpha.md");
    let refuse!: (reason: Error) => void;
    const onRename = vi.fn(() => new Promise<void>((_, reject) => { refuse = reject; }));
    await open(path, "a", undefined, { onRename });
    const title = document.querySelector<HTMLInputElement>(".editor-title")!;
    title.focus();
    title.value = "Beta";
    title.blur();
    await vi.waitFor(() => expect(onRename).toHaveBeenCalled());
    setPath("Gamma.md");
    refuse(new Error("“Beta” already exists."));
    await vi.waitFor(() => expect(state.notice).toMatch(/^Alpha was not renamed\. .*already exists/));
    setPath("Alpha.md");
    expect(document.querySelector(".editor-title-error")).toBeNull();
  });

  it("is read-only where renaming is not offered", async () => {
    await open("Alpha.md", "a");
    expect(document.querySelector<HTMLInputElement>(".editor-title")!.readOnly).toBe(true);
  });

  it("is marked as repeated when the note opens with its own name as a heading", async () => {
    const repeated = () => document.querySelector(".editor")!.hasAttribute("data-title-repeated");
    await open("Group/Alpha.md", "---\nstatus: open\n---\n\n# Alpha\n\nText");
    expect(repeated()).toBe(true);
    dispose?.();
    document.body.replaceChildren();
    const { view } = await open("Bravo.md", "Text\n\n# Bravo");
    expect(repeated()).toBe(false);
    // Typing never moves the page under the person.
    view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: "# Bravo" } });
    expect(repeated()).toBe(false);
  });
});

describe("Editor constructor triggers", () => {
  it("follows a pointer-activated preview link once with the UTF-16 target position", async () => {
    const onFollowLink = vi.fn();
    const { view } = await open("Alpha.md", "See [[Missing|the link]].", () => 1, { onFollowLink });
    view.focus();
    const link = await vi.waitFor(() => {
      const element = document.querySelector<HTMLElement>(".cm-lp-link");
      expect(element).not.toBeNull();
      return element!;
    });
    Object.defineProperty(view, "posAtCoords", { configurable: true, value: () => 6 });

    link.dispatchEvent(new MouseEvent("mousedown", { button: 0, bubbles: true, cancelable: true }));
    link.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));

    expect(onFollowLink).toHaveBeenCalledOnce();
    expect(onFollowLink).toHaveBeenCalledWith("Missing", 6, false);
  });

  it("does not follow a link for a click past the end of its line", async () => {
    const onFollowLink = vi.fn();
    const { view } = await open("Alpha.md", "See [[Missing|the link]]", () => 1, { onFollowLink });
    await vi.waitFor(() => expect(document.querySelector(".cm-lp-link")).not.toBeNull());
    // Right of the text, the pointer is on the line itself and the nearest position is its end,
    // which is also where the link ends.
    view.posAtCoords = () => view.state.doc.length;
    const event = new MouseEvent("mousedown", { button: 0, bubbles: true, cancelable: true });
    view.contentDOM.querySelector(".cm-line")!.dispatchEvent(event);

    expect(onFollowLink).not.toHaveBeenCalled();
  });

  it("puts the cursor at the end of the text on a click below it, but not beside it", async () => {
    const { view } = await open("Alpha.md", "First\nLast", () => 1, {
      footer: <section class="backlinks"><h2 class="backlinks-title">No notes link here</h2><button>Retry</button></section>,
    });
    const page = document.querySelector<HTMLElement>(".editor-scroll")!;
    page.getBoundingClientRect = () => new DOMRect(0, 0, 800, 600);
    Object.defineProperty(page, "clientWidth", { value: 780 });
    document.querySelector(".editor-surface")!.getBoundingClientRect = () => new DOMRect(100, 50, 600, 50);
    const press = (on: Element, clientX: number, clientY: number) => {
      view.contentDOM.blur();
      view.dispatch({ selection: { anchor: 0 } });
      const event = new MouseEvent("mousedown", { button: 0, clientX, clientY, bubbles: true, cancelable: true });
      on.dispatchEvent(event);
      return view.hasFocus && event.defaultPrevented && view.state.selection.main.head === view.state.doc.length;
    };

    expect(press(page, 300, 400)).toBe(true);
    expect(press(document.querySelector(".backlinks-title")!, 300, 200)).toBe(true);
    expect(press(page, 50, 60)).toBe(false); // beside the text
    expect(press(page, 790, 400)).toBe(false); // on the scrollbar
    expect(press(document.querySelector(".backlinks button")!, 300, 220)).toBe(false);
  });

  it("opens /instantiate for the named schema and removes the command only after creation", async () => {
    let created: (() => void) | undefined;
    const onInstantiate = vi.fn((_schemaId: string, markCreated: () => void) => { created = markCreated; });
    const { view } = await open("Alpha.md", "/instantiate Alpha", () => 1, { onInstantiate });
    view.focus();
    view.dispatch({ selection: { anchor: view.state.doc.length } });
    view.contentDOM.dispatchEvent(new KeyboardEvent("keydown", {
      key: "Enter",
      bubbles: true,
      cancelable: true,
    }));

    expect(onInstantiate).toHaveBeenCalledOnce();
    expect(onInstantiate).toHaveBeenCalledWith("Alpha", expect.any(Function));
    expect(view.state.doc.toString()).toBe("/instantiate Alpha");
    created?.();
    expect(view.state.doc.toString()).toBe("");
  });
});

describe("Editor task statuses", () => {
  it("draws tasks by the vault's status map once it arrives", async () => {
    await open("Tasks.md", "- [v] item\n");
    await vi.waitFor(() => expect(document.querySelector<HTMLInputElement>(".cm-lp-task")?.title).toBe("Verified"));
    expect(document.querySelector<HTMLInputElement>(".cm-lp-task")?.checked).toBe(true);
  });
});

describe("Editor theme changes", () => {
  it("rebuilds live preview decorations when the theme command runs", async () => {
    document.documentElement.dataset.theme = "light";
    const { view } = await open("Entry.md", "```view\nitem\n```");
    const widget = () => {
      let found: unknown;
      blockDecorations(view.state).between(0, view.state.doc.length, (_from, _to, deco) => {
        if (deco.spec.widget) found = deco.spec.widget;
      });
      return found;
    };
    const before = widget();
    const beforeInline = view.plugin(livePreviewPlugin)?.decorations;
    expect(before).toBeDefined();
    expect(beforeInline).toBeDefined();

    commands.find((command) => command.id === "toggle-theme")!.run();

    await vi.waitFor(() => {
      expect(widget()).not.toBe(before);
      expect(view.plugin(livePreviewPlugin)?.decorations).not.toBe(beforeInline);
    });
  });
});

describe("Editor view blocks", () => {
  it("keeps a distant view widget while typed prose waits for its parse", async () => {
    const source = "```view\nitem\n```\n\nprose";
    const { view } = await open("Entry.md", source);
    const widget = () => {
      let found: unknown;
      blockDecorations(view.state).between(0, view.state.doc.length, (_from, _to, deco) => {
        if (deco.spec.widget) found = deco.spec.widget;
      });
      return found;
    };
    await vi.waitFor(() => expect(widget()).toBeDefined());
    const before = widget();
    host.liveEdit.mockImplementationOnce(async (_key: string, revision: number) =>
      ({ revision, blocks: [], pages: [], view_blocks: [0] }));

    view.dispatch({ changes: { from: source.length, insert: " more" } });
    expect(widget()).toBe(before); // the parse is stale here

    await vi.waitFor(() => expect(host.liveEdit).toHaveBeenCalled());
    await Promise.resolve();
    expect(widget()).toBe(before);
  });
});

describe("Editor tables (REQ-EDT-23)", () => {
  it("saves what is typed in a cell, and undoes it through the note's session", async () => {
    const source = "| a | b |\r\n| - | - |\r\n| 1 |  2|\r\n";
    const { view, saved } = await open("Entry.md", source);
    const cell = await vi.waitFor(() => view.dom.querySelectorAll<HTMLElement>("td")[1]!);
    cell.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true }));
    const box = view.dom.querySelector("textarea")!;
    const type = (value: string) => {
      box.value = value;
      box.dispatchEvent(new InputEvent("input", { bubbles: true, inputType: "insertText" }));
    };
    const press = (key: string) => box.dispatchEvent(new KeyboardEvent("keydown", { key, ctrlKey: true, bubbles: true, cancelable: true }));

    type("2|");
    press("s");
    await vi.waitFor(() => expect(saved).toHaveLength(1));
    const at = view.state.doc.toString().indexOf("2");
    expect(saved[0]!.flat()).toEqual([{ from: at + 1, to: at + 1, insert: "\\|" }]);

    press("z");
    expect(view.state.doc.toString()).toBe(source.replace(/\r/g, ""));
    expect(view.dom.querySelector("textarea")).toBe(box);
    expect(box.value).toBe("2");
  });
});

describe("Editor keymap schemas", () => {
  it("exposes every matching schema and refreshes its set on index updates", async () => {
    const [indexVersion, setIndexVersion] = createSignal(1);
    host.noteSchemaIds.mockImplementation(async () =>
      indexVersion() === 1 ? ["item", "entry"] : ["entry"]);
    await open("item.md", "---\nfield: value\n---\n", indexVersion);

    const editor = document.querySelector<HTMLElement>(".editor")!;
    await vi.waitFor(() => expect(editor.dataset.schemaIds).toBe('["item","entry"]'));
    setIndexVersion(2);
    await vi.waitFor(() => expect(editor.dataset.schemaIds).toBe('["entry"]'));
  });

  it("does not apply a stale schema lookup after a newer index lookup", async () => {
    host.noteSchemaIds.mockReset();
    const pending: Array<(ids: string[]) => void> = [];
    host.noteSchemaIds.mockImplementation(() => new Promise<string[]>((resolve) => pending.push(resolve)));
    const [indexVersion, setIndexVersion] = createSignal(1);
    await open("item.md", "---\nfield: value\n---\n", indexVersion);

    const editor = document.querySelector<HTMLElement>(".editor")!;
    await vi.waitFor(() => expect(pending).toHaveLength(1));
    setIndexVersion(2);
    await vi.waitFor(() => expect(pending).toHaveLength(2));

    const resolveNewer = pending[1]!;
    resolveNewer(["entry"]);
    await vi.waitFor(() => expect(editor.dataset.schemaIds).toBe('["entry"]'));
    const resolveOlder = pending[0]!;
    resolveOlder(["item"]);
    await new Promise<void>((resolve) => queueMicrotask(resolve));
    expect(editor.dataset.schemaIds).toBe('["entry"]');
  });
});

describe("Editor block context menu", () => {
  const menuRequests = () => {
    const requests: Array<{ x: number; y: number }> = [];
    const listener = (event: Event) => requests.push((event as CustomEvent).detail);
    window.addEventListener("editor:block-menu", listener);
    return { requests, stop: () => window.removeEventListener("editor:block-menu", listener) };
  };

  it("asks for the block menu at the clicked block and moves the caret there", async () => {
    const { view } = await open("item.md", "# Alpha\n\nbody\n");
    const { requests, stop } = menuRequests();
    view.posAtCoords = () => 9;
    const event = new MouseEvent("contextmenu", { bubbles: true, cancelable: true, button: 2, clientX: 40, clientY: 60 });
    view.contentDOM.dispatchEvent(event);
    stop();

    expect(event.defaultPrevented).toBe(true);
    expect(requests).toEqual([expect.objectContaining({ x: 40, y: 60 })]);
    expect(view.state.selection.main.head).toBe(9);
  });

  it("leaves the native menu for a click inside a text selection", async () => {
    const { view } = await open("item.md", "# Alpha\n\nbody\n");
    view.dispatch({ selection: { anchor: 2, head: 6 } });
    const { requests, stop } = menuRequests();
    view.posAtCoords = () => 4;
    const event = new MouseEvent("contextmenu", { bubbles: true, cancelable: true, button: 2, clientX: 40, clientY: 60 });
    view.contentDOM.dispatchEvent(event);
    stop();

    expect(event.defaultPrevented).toBe(false);
    expect(requests).toEqual([]);
    expect(view.state.selection.main.from).toBe(2);
  });

  it("opens from the caret for the keyboard's context-menu key", async () => {
    const { view } = await open("item.md", "# Alpha\n\nbody\n");
    view.dispatch({ selection: { anchor: 10 } });
    view.coordsAtPos = () => ({ left: 12, right: 14, top: 20, bottom: 34 });
    const { requests, stop } = menuRequests();
    const event = new MouseEvent("contextmenu", { bubbles: true, cancelable: true, button: 0, clientX: 0, clientY: 0 });
    view.contentDOM.dispatchEvent(event);
    stop();

    expect(requests).toEqual([expect.objectContaining({ x: 12, y: 34 })]);
    expect(view.state.selection.main.head).toBe(10);
  });
});

describe("Editor title", () => {
  it("keeps focus while an input method is composing", async () => {
    await open("Alpha.md", "body");
    const title = document.querySelector<HTMLInputElement>(".editor-title")!;
    title.focus();
    for (const mark of [{ isComposing: true }, { keyCode: 229 }]) {
      title.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true, ...mark }));
    }
    expect(document.activeElement).toBe(title);
    title.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    expect(document.activeElement).not.toBe(title);
  });
});

describe("a note's properties (REQ-EDT-04)", () => {
  it("shows them in a card behind a button, and leaves them to a panel beside the note", async () => {
    const [beside, setBeside] = createSignal<string>();
    await open("Alpha.md", "---\nstatus: open\n---\nbody", undefined, {
      properties: (_place, close) => <button class="own-properties" onClick={close} />,
    });
    const editor = document.querySelector(".editor")!;
    const own = () => editor.querySelector<HTMLButtonElement>(".own-properties");
    const button = () => editor.querySelector<HTMLButtonElement>('button[aria-label="Properties"]');
    expect(own()).toBeNull();
    // The line of names and values in the text is for an editor without the card.
    expect(editor.hasAttribute("data-properties-shown")).toBe(true);
    button()!.click();
    expect(button()!.getAttribute("aria-expanded")).toBe("true");
    own()!.click();
    expect(own()).toBeNull();
    expect(document.activeElement).toBe(button());

    setState("current", "Alpha.md");
    commands.find((command) => command.id === "note.properties")!.run();
    expect(own()).not.toBeNull();

    const stop = render(() => { showPropertiesOf(beside); return null; }, document.createElement("div"));
    setBeside("Alpha.md");
    expect([own(), button()]).toEqual([null, null]);
    setBeside(undefined);
    expect(own()).not.toBeNull();
    stop();
    setState("current", null);
  });

  it("puts them where the layout says, and opens the card for hidden ones when asked", async () => {
    const [place, setPlace] = createSignal<NotePropertiesPlace>("above");
    await open("Alpha.md", "---\nstatus: open\n---\nbody", undefined, {
      properties: (at, close) => <div class="note-properties" data-place={at}><button onClick={close} /></div>,
      get propertiesPlace() { return place(); },
    });
    const editor = document.querySelector(".editor")!;
    const own = () => [...editor.querySelectorAll<HTMLElement>(".note-properties")];
    const goTo = () => commands.find((command) => command.id === "note.properties")!.run();
    setState("current", "Alpha.md");

    expect(own().map((each) => each.nextElementSibling?.className)).toEqual(["editor-surface"]);
    setPlace("below");
    expect(own().map((each) => each.previousElementSibling?.className)).toEqual(["editor-surface"]);
    setPlace("strip");
    expect(own().map((each) => [each.dataset.place, each === editor.lastElementChild])).toEqual([["strip", true]]);
    expect(editor.querySelector('button[aria-label="Properties"]')).toBeNull();
    goTo();
    expect(document.activeElement).toBe(own()[0].querySelector("button"));

    setPlace("hidden");
    expect(own()).toEqual([]);
    expect(editor.hasAttribute("data-properties-shown")).toBe(true);
    goTo();
    expect(own().map((each) => each.dataset.place)).toEqual(["card"]);
    own()[0].querySelector("button")!.click();
    expect(own()).toEqual([]);
    expect(editor.querySelector(".cm-editor")!.contains(document.activeElement)).toBe(true);
    setState("current", null);
  });
});

describe("Editor right click on text", () => {
  it("leaves the system's menu for a click on a line's own text", async () => {
    const { view } = await open("item.md", "# Alpha\n\nbody\n");
    const asked = vi.fn();
    window.addEventListener("editor:block-menu", asked);
    view.posAtCoords = () => 9;
    view.coordsAtPos = () => ({ left: 10, right: 80, top: 50, bottom: 70 });
    const event = new MouseEvent("contextmenu", { bubbles: true, cancelable: true, button: 2, clientX: 40, clientY: 60 });
    view.contentDOM.dispatchEvent(event);
    window.removeEventListener("editor:block-menu", asked);

    expect(event.defaultPrevented).toBe(false);
    expect(asked).not.toHaveBeenCalled();
  });
});

describe("Following panels (REQ-WRK-06)", () => {
  it("track the last focused editor's note without taking keyboard focus", async () => {
    const backend: EditorBackend = {
      read: async (path: string) => ({ path, text: path, revision: { size: 1, mtime_ms: 1, hash: "h0" }, note_entity_id: null, lossy: false, vault_read_only: false }),
      save: async () => ({ outcome: "saved", revision: { size: 1, mtime_ms: 1, hash: "h0" } }),
      saveEdits: async () => ({ outcome: "saved", revision: { size: 1, mtime_ms: 1, hash: "h0" } }),
      applyEdits: async (source) => source,
      check: async () => ({ state: "unchanged" }),
    };
    Range.prototype.getClientRects = () => [] as unknown as DOMRectList; // jsdom has no layout
    host.propertyInspector.mockResolvedValue({
      revision: { size: 1, mtime_ms: 1, hash: "h0" }, target: { scope: "file" }, breadcrumb: [],
      fields: [], properties: [], diagnostics: [], task_statuses: [], transitions: [],
    } as never);
    setState({ vaultKey: "Follow", current: "Alpha.md", treeParents: null });
    const [pinned, setPinned] = createSignal(true);
    const root = document.createElement("div");
    document.body.append(root);
    dispose = render(() => (
      <>
        <Editor path="Alpha.md" backend={backend} vaultKey="Follow" scope="/vault" indexVersion={1} />
        <Show when={pinned()}><Editor path="Beta.md" backend={backend} vaultKey="Follow" scope="/vault" indexVersion={1} /></Show>
        <RecordPanel />
      </>
    ), root);
    const [alpha, beta] = [...root.querySelectorAll<HTMLElement>(".cm-content")];
    const followed = () => root.querySelector<HTMLElement>(".record-panel")!.dataset.notePath;
    await vi.waitFor(() => expect(beta!.textContent).toBe("Beta.md"));

    for (const [editor, note] of [[beta!, "Beta.md"], [alpha!, "Alpha.md"], [beta!, "Beta.md"]] as const) {
      editor.focus();
      expect(followed()).toBe(note);
      expect(document.activeElement).toBe(editor);
    }
    setState("current", "Gamma.md"); // opening another note is followed
    expect(followed()).toBe("Gamma.md");
    setState("current", "Alpha.md");
    expect(followed()).toBe("Alpha.md");
    beta!.focus();
    setPinned(false); // a closed editor is not followed
    expect(followed()).toBe("Alpha.md");
  });
});

describe("A stored draft", () => {
  it("is in the editor before the note can be typed in", async () => {
    let answer!: (text: string) => void;
    useDraftStore({
      list: async () => ["Alpha.md"],
      read: () => new Promise<string>((resolve) => { answer = resolve; }),
      put: async () => {},
      remove: async () => {},
    });
    await loadDrafts("/vault");
    const revision = { size: 1, mtime_ms: 1, hash: "h0" };
    const backend: EditorBackend = {
      read: async () => ({ path: "Alpha.md", text: "disk", revision, note_entity_id: null, lossy: false, vault_read_only: false }),
      save: async () => ({ outcome: "saved", revision }),
      saveEdits: async () => ({ outcome: "saved", revision }),
      applyEdits: async (source) => source,
      check: async () => ({ state: "unchanged" }),
    };
    const root = document.createElement("div");
    document.body.append(root);
    dispose = render(() => <Editor path="Alpha.md" backend={backend} vaultKey="Draft" scope="/vault" indexVersion={1} />, root);
    const view = EditorView.findFromDOM(root.querySelector<HTMLElement>(".cm-content")!)!;
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(view.state.readOnly).toBe(true);
    answer("typed before the crash");
    await vi.waitFor(() => expect(view.state.doc.toString()).toBe("typed before the crash"));
    expect(view.state.readOnly).toBe(false);
  });
});

describe("Coming back to a note (REQ-EDT-17)", () => {
  async function twoNotes() {
    const files: Record<string, string> = { "Alpha.md": "one\ntwo\nthree\nfour", "Beta.md": "beta" };
    const revision = (path: string) => ({ size: 1, mtime_ms: 1, hash: files[path]! });
    const apply = (text: string, batches: SourceEdit[][]) => batches.reduce((now, edits) =>
      [...edits].sort((a, b) => b.from - a.from).reduce((t, e) => t.slice(0, e.from) + e.insert + t.slice(e.to), now), text);
    const backend: EditorBackend = {
      read: async (path) => ({ path, text: files[path]!, revision: revision(path), note_entity_id: `id of ${path}`, lossy: false, vault_read_only: false }),
      save: async (path, text) => (files[path] = text, { outcome: "saved", revision: revision(path) }),
      saveEdits: async (path, batches) => (files[path] = apply(files[path]!, batches), { outcome: "saved", revision: revision(path) }),
      applyEdits: async (source, batches) => apply(source, batches),
      check: async () => ({ state: "unchanged" }),
    };
    const vaultKey = crypto.randomUUID();
    const [at, setAt] = createSignal<{ path: string; line: number | null }>({ path: "Alpha.md", line: null });
    const root = document.createElement("div");
    document.body.append(root);
    dispose = render(() => <Editor path={at().path} line={at().line} backend={backend} vaultKey={vaultKey} scope="/two-notes" indexVersion={1} />, root);
    const view = EditorView.findFromDOM(root.querySelector<HTMLElement>(".cm-content")!)!;
    const show = async (path: string, line: number | null = null) => {
      setAt({ path, line });
      await vi.waitFor(() => expect(view.state.doc.toString()).toBe(files[path]));
      await new Promise((resolve) => setTimeout(resolve, 5));
    };
    await show("Alpha.md");
    const undo = () => view.contentDOM.dispatchEvent(new KeyboardEvent("keydown", { key: "z", ctrlKey: true, bubbles: true, cancelable: true }));
    return { files, view, show, undo };
  }

  it("undoes what was typed before another note was opened, and keeps the cursor", async () => {
    const { files, view, show, undo } = await twoNotes();
    view.dispatch({ changes: { from: 3, insert: " more" }, selection: { anchor: 8 }, userEvent: "input.type" });
    await show("Beta.md");
    await vi.waitFor(() => expect(files["Alpha.md"]).toBe("one more\ntwo\nthree\nfour"));
    undo(); // nothing of Beta's to undo, and Alpha's steps stay with Alpha
    expect(view.state.doc.toString()).toBe("beta");
    await show("Alpha.md");
    expect(view.state.selection.main.head).toBe(8);
    undo();
    expect(view.state.doc.toString()).toBe("one\ntwo\nthree\nfour");
  });

  it("goes to the line asked for instead of the place it was left", async () => {
    const { view, show } = await twoNotes();
    view.dispatch({ selection: { anchor: 6 } });
    await show("Beta.md");
    await show("Alpha.md", 3);
    expect(view.state.selection.main.head).toBe(8);
  });

  it("keeps the cursor inside a note that became shorter on disk, with nothing to undo", async () => {
    const { files, view, show, undo } = await twoNotes();
    view.dispatch({ changes: { from: 18, insert: "!" }, selection: { anchor: 19 }, userEvent: "input.type" });
    await show("Beta.md");
    await vi.waitFor(() => expect(files["Alpha.md"]).toMatch(/!$/));
    files["Alpha.md"] = "new";
    await show("Alpha.md");
    undo();
    expect(view.state.doc.toString()).toBe("new");
    expect(view.state.selection.main.head).toBe(3);
  });
});
