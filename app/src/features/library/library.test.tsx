// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { render } from "solid-js/web";
import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";

const libraryMock = vi.hoisted(() => ({
  libraryList: vi.fn(),
  libraryInspect: vi.fn(),
  libraryConvertPdf: vi.fn(),
  libraryAddWork: vi.fn(),
  librarySuggest: vi.fn(),
  libraryCitation: vi.fn(),
  libraryExcerpt: vi.fn(),
  libraryMark: vi.fn(),
  libraryArticle: vi.fn(),
  librarySearch: vi.fn(),
  onLibraryEvent: vi.fn(),
}));
const hostMock = vi.hoisted(() => ({ linkCitingNotes: vi.fn(async () => [] as unknown[]), linkResolve: vi.fn(), pickFolder: vi.fn(), pickFile: vi.fn(), askYesNo: vi.fn() }));

vi.mock("../../host", () => ({
  host: hostMock,
  errorText: (error: unknown) =>
    error && typeof error === "object" && "message" in error ? String((error as { message: unknown }).message) : String(error),
}));
vi.mock("../../host/api/library", () => ({ libraryApi: libraryMock, LIBRARY_EVENT: "library://event" }));

import { followLink, setState } from "../../state/vault";
import { closeLibrary, libraryOpen, libraryTab, openLibrary, openReference, toggleLibrary } from "./state";
import { LibraryDrawer } from "./LibraryDrawer";
import { parseRef } from "./refs";
import { insertIntoEditor } from "./editorBridge";
import { ReferencePanel } from "./ReferencePanel";
import { ReaderPanel } from "./ReaderPanel";
import { LibraryManager } from "./LibraryManager";

const hit = (articleId: string, workId = "reference-one") => ({
  work_id: workId,
  work_name: "Reference One",
  article_id: articleId,
  title: articleId,
  snippet: [{ text: "about ", hit: false }, { text: "Alpha", hit: true }],
  score: 1,
  reasons: ["title_match" as const],
});

// jsdom has no layout; CodeMirror measures text ranges after a scroll.
Range.prototype.getClientRects ??= () => [] as unknown as DOMRectList;
Range.prototype.getBoundingClientRect ??= () => new DOMRect();

let cleanup: (() => void) | undefined;
let views: EditorView[] = [];

function mountEditor(path: string, doc: string): EditorView {
  const pane = document.createElement("section");
  pane.dataset.notePath = path;
  document.body.append(pane);
  const view = new EditorView({ state: EditorState.create({ doc }), parent: pane });
  views.push(view);
  return view;
}

beforeEach(() => {
  vi.clearAllMocks();
  closeLibrary();
  libraryMock.onLibraryEvent.mockResolvedValue(() => {});
  setState({ current: null, notice: null, error: null, vaultKey: "vault-1" });
});

afterEach(() => {
  cleanup?.();
  cleanup = undefined;
  for (const view of views) view.destroy();
  views = [];
  document.body.innerHTML = "";
});

describe("ref links", () => {
  it("are read like the core reads them, also when already decoded", () => {
    const read = (href: string) => {
      const target = parseRef(href);
      return target && [target.work_id, target.article_id];
    };
    expect(read("ref:reference-one/topics/alpha%20one")).toEqual(["reference-one", "topics/alpha one"]);
    expect(read("Ref:a/100% of%20alpha#lead")).toEqual(["a", "100% of alpha"]);
    expect(read("ref:a/%FF%20alpha")).toEqual(["a", "%FF%20alpha"]);
    for (const other of ["https://example.org", "ref:", "ref:work", "refx:a/b"]) expect(parseRef(other)).toBeNull();
  });

  it("open in the reader instead of being resolved as note links", async () => {
    await followLink("ref:reference-one/alpha");
    expect(hostMock.linkResolve).not.toHaveBeenCalled();
    expect(libraryOpen()).toBe(true);
    expect(libraryTab()).toBe("reader");
  });

  it("toggle the drawer only when the same tab is asked for twice", () => {
    toggleLibrary("reference");
    expect(libraryOpen()).toBe(true);
    toggleLibrary("search");
    expect(libraryTab()).toBe("search");
    toggleLibrary("search");
    expect(libraryOpen()).toBe(false);
  });
});

describe("inserting into the note", () => {
  it("puts citations at the cursor and excerpts on lines of their own", () => {
    const view = mountEditor("item.md", "See  here.");
    view.dispatch({ selection: { anchor: 4 } });
    insertIntoEditor(view, "[Alpha, Reference One](ref:reference-one/alpha)");
    expect(view.state.doc.toString()).toBe("See [Alpha, Reference One](ref:reference-one/alpha) here.");

    view.dispatch({ selection: { anchor: view.state.doc.length } });
    insertIntoEditor(view, "> Alpha.\n> — credit", true);
    expect(view.state.doc.toString()).toMatch(/here\.\n\n> Alpha\.\n> — credit\n$/);
  });
});

describe("Reference panel", () => {
  it("asks about the note being edited and keeps only the newest answer", async () => {
    const view = mountEditor("notes/item.md", "Alpha is a topic.\n\nMore text.");
    setState({ current: "notes/item.md" });
    libraryMock.librarySuggest.mockImplementation(async (request: { revision: number }) => ({
      revision: request.revision,
      groups: [{ title: "Alpha", score: 1, reasons: ["title_match"], pinned: false, variants: [hit("alpha")] }],
    }));
    libraryMock.libraryCitation.mockResolvedValue("[Alpha, Reference One](ref:reference-one/alpha)");

    const root = document.createElement("div");
    document.body.append(root);
    cleanup = render(() => <ReferencePanel />, root);

    await vi.waitFor(() => expect(root.querySelector(".library-group-title")?.textContent).toBe("Alpha"));
    const request = libraryMock.librarySuggest.mock.calls[0][0];
    expect(request).toMatchObject({ path: "notes/item.md", mode: "follow_cursor", cursor_line: 1 });
    expect(request.text).toContain("Alpha is a topic.");
    expect(root.querySelector(".library-reason")?.textContent).toBe("Title in note");
    expect(root.querySelector("mark")?.textContent).toBe("Alpha");

    view.dispatch({ selection: { anchor: view.state.doc.length } });
    [...root.querySelectorAll("button")].find((button) => button.textContent === "Cite")!.click();
    await vi.waitFor(() => expect(view.state.doc.toString()).toContain("(ref:reference-one/alpha)"));
  });

  it("drops an answer that a newer question overtook", async () => {
    mountEditor("item.md", "Alpha");
    setState({ current: "item.md" });
    libraryMock.librarySuggest.mockResolvedValue({
      revision: -1,
      groups: [{ title: "Stale", score: 1, reasons: [], pinned: false, variants: [hit("stale")] }],
    });
    const root = document.createElement("div");
    document.body.append(root);
    cleanup = render(() => <ReferencePanel />, root);
    await vi.waitFor(() => expect(libraryMock.librarySuggest).toHaveBeenCalled());
    await Promise.resolve();
    expect(root.querySelector(".library-group-title")).toBeNull();
  });
});

describe("reader", () => {
  it("shows the sanitized article in a frame that cannot run scripts or reach the network", async () => {
    libraryMock.libraryArticle.mockResolvedValue({
      work_id: "reference-one",
      work_name: "Reference One",
      article_id: "topics/alpha one",
      title: "Alpha one",
      aliases: [],
      lead: "Alpha.",
      html: "<p>Alpha <a href=\"ref:reference-one/beta\">Beta</a></p>",
      categories: ["Group"],
      license: null,
      attribution: null,
      source_url: null,
      href: "ref:reference-one/topics/alpha%20one",
    });
    const root = document.createElement("div");
    document.body.append(root);
    cleanup = render(() => <ReaderPanel />, root);
    openReference({ work_id: "reference-one", article_id: "topics/alpha one" });

    await vi.waitFor(() => expect(root.querySelector("iframe")).not.toBeNull());
    expect(libraryMock.libraryArticle).toHaveBeenCalledWith("reference-one", "topics/alpha one");
    const frame = root.querySelector("iframe")!;
    expect(frame.getAttribute("sandbox")).toBe("allow-same-origin");
    const srcdoc = frame.getAttribute("srcdoc") ?? "";
    expect(srcdoc).toContain("default-src &#39;none&#39;".replace(/&#39;/g, "'"));
    expect(srcdoc).toContain("<a href=\"ref:reference-one/beta\">Beta</a>");
    expect(root.textContent).toContain("License: not declared by the work");
    // REQ-LIB-09: the notes citing the work are listed under the article.
    expect(hostMock.linkCitingNotes).toHaveBeenCalledWith("reference-one");
  });
});

describe("notes citing a work", () => {
  it("lists them under the article", async () => {
    libraryMock.libraryArticle.mockResolvedValue({
      work_id: "reference-one",
      work_name: "Reference One",
      article_id: "alpha",
      title: "Alpha",
      aliases: [],
      lead: "Alpha.",
      html: "<p>Alpha</p>",
      categories: [],
      license: null,
      attribution: null,
      source_url: null,
      href: "ref:reference-one/alpha",
    });
    hostMock.linkCitingNotes.mockResolvedValue([{ source_path: "Group/Entry.md", article_id: "alpha", line: 3 }]);
    const root = document.createElement("div");
    document.body.append(root);
    cleanup = render(() => <ReaderPanel />, root);
    openReference({ work_id: "reference-one", article_id: "alpha" });
    await vi.waitFor(() => expect(root.querySelector(".library-citing")).not.toBeNull());
    expect(root.querySelector(".library-citing li")?.textContent).toBe("Group/Entry, line 3");
  });
});

describe("library manager", () => {
  it("shows what a source would take before adding it", async () => {
    libraryMock.libraryList.mockResolvedValue([]);
    hostMock.pickFolder.mockResolvedValue("/elsewhere/reference");
    libraryMock.libraryInspect.mockResolvedValue({
      name: "reference",
      format: "folder",
      source_path: "/elsewhere/reference",
      entries: 3,
      source_bytes: 2048,
      estimated_index_bytes: 4096,
      estimated_light_bytes: 1024,
      disk_budget_bytes: null,
      over_budget: false,
      license: "CC BY-SA 4.0",
      attribution: null,
      already_added: null,
    });
    libraryMock.libraryAddWork.mockResolvedValue({});

    const root = document.createElement("div");
    document.body.append(root);
    cleanup = render(() => <LibraryManager />, root);
    await vi.waitFor(() => expect(root.textContent).toContain("No works yet"));

    [...root.querySelectorAll("button")].find((button) => button.textContent === "Add folder…")!.click();
    await vi.waitFor(() => expect(root.textContent).toContain("3 entries, 2.0 KB"));
    expect(root.textContent).toContain("License: CC BY-SA 4.0");

    [...root.querySelectorAll("button")].find((button) => button.textContent === "Add light")!.click();
    await vi.waitFor(() => expect(libraryMock.libraryAddWork).toHaveBeenCalledWith("/elsewhere/reference", true));
  });

  it("converts a picked PDF and offers to add the result", async () => {
    libraryMock.libraryList.mockResolvedValue([]);
    libraryMock.onLibraryEvent.mockResolvedValue(() => {});
    hostMock.pickFile.mockResolvedValue("/elsewhere/Alpha.pdf");
    libraryMock.libraryConvertPdf.mockResolvedValue("/elsewhere/Alpha.zim");
    libraryMock.libraryInspect.mockResolvedValue({
      name: "Alpha",
      format: "zim",
      source_path: "/elsewhere/Alpha.zim",
      entries: 3,
      source_bytes: 2048,
      estimated_index_bytes: 4096,
      estimated_light_bytes: 1024,
      disk_budget_bytes: null,
      over_budget: false,
      license: null,
      attribution: null,
      already_added: null,
    });
    const root = document.createElement("div");
    document.body.append(root);
    cleanup = render(() => <LibraryManager />, root);

    [...root.querySelectorAll("button")].find((button) => button.textContent === "Convert PDF…")!.click();
    await vi.waitFor(() => expect(root.textContent).toContain("Saved as /elsewhere/Alpha.zim"));
    expect(hostMock.pickFile).toHaveBeenCalledWith("Convert a PDF file", ["pdf"]);
    expect(libraryMock.libraryConvertPdf).toHaveBeenCalledWith("/elsewhere/Alpha.pdf");
    expect(libraryMock.libraryInspect).toHaveBeenCalledWith("/elsewhere/Alpha.zim");
  });

  it("adds a ZIM file through the file dialog", async () => {
    libraryMock.libraryList.mockResolvedValue([]);
    libraryMock.onLibraryEvent.mockResolvedValue(() => {});
    hostMock.pickFile.mockResolvedValue(null);
    const root = document.createElement("div");
    document.body.append(root);
    cleanup = render(() => <LibraryManager />, root);

    [...root.querySelectorAll("button")].find((button) => button.textContent === "Add ZIM…")!.click();
    await vi.waitFor(() => expect(hostMock.pickFile).toHaveBeenCalledWith("Add a ZIM file", ["zim"]));
  });
});

describe("library drawer keys", () => {
  it("stays open on an Escape that belongs to an input method", () => {
    const root = document.createElement("div");
    document.body.append(root);
    libraryMock.libraryList.mockResolvedValue([]);
    libraryMock.onLibraryEvent.mockResolvedValue(() => {});
    openLibrary("search");
    const dispose = render(() => <LibraryDrawer />, root);
    const drawer = root.querySelector(".library-drawer")!;
    drawer.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, isComposing: true }));
    expect(libraryOpen()).toBe(true);
    drawer.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(libraryOpen()).toBe(false);
    dispose();
    root.remove();
  });
});
