// @vitest-environment jsdom
import { createSignal } from "solid-js";
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const host = vi.hoisted(() => ({ propertyInspector: vi.fn(), linkSuggestForNote: vi.fn() }));
vi.mock("../../host", () => ({ host, errorText: (error: unknown) => (error as Error).message ?? String(error) }));

import type { PropertyPatch } from "../../host";
import { setState, state } from "../../state/vault";
import { PropertyInspector } from "./PropertyInspector";

const target = { scope: "file" } as const;
const field = (key: string, value_type: string, required = false) => ({
  key, value_type, enum_values: [], minimum: null, maximum: null, storage: "markdown", placement: "frontmatter",
  widget: null, required, prompt: false, computed: false, ...(value_type === "list" ? { items: { type: "string" } } : {}),
});
const fields = [field("status", "text", true), field("owner", "text", true), field("entries", "list")];
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

let root: HTMLDivElement;
let dispose: () => void;
/** The note's file, which the rows show once it is read again. */
let saved: Record<string, unknown>;
let hash: string;
let answers: ((applied: boolean) => void)[];
const patches: [string, PropertyPatch, string][] = [];
const [version, setVersion] = createSignal(1);
const [path, setPath] = createSignal("item.md");
const [saving, setSaving] = createSignal(false);
const [disk, setDisk] = createSignal("one");

const box = (label: string) => root.querySelector<HTMLInputElement>(`[aria-label="${label}"]`)!;
const focused = () => document.activeElement?.getAttribute("aria-label");
function type(label: string, text: string) {
  box(label).focus();
  box(label).value = text;
  box(label).dispatchEvent(new Event("input", { bubbles: true }));
}
const enter = (label: string) => box(label).dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
/** A browser fires change as a changed box is left, or on Enter. */
const change = (label: string) => box(label).dispatchEvent(new Event("change", { bubbles: true }));
async function answer(applied = true) {
  answers.shift()!(applied);
  await settle();
}
async function readAgain(values: Record<string, unknown>, next = "two") {
  saved = values;
  hash = next;
  setDisk(next);
  setVersion((value) => value + 1);
  await settle();
}

beforeEach(async () => {
  saved = { status: "open", owner: "Alpha", entries: ["a", "b", "c"] };
  hash = "one";
  answers = [];
  patches.length = 0;
  setPath("item.md");
  setSaving(false);
  setDisk("one");
  setState("notice", null);
  host.linkSuggestForNote.mockResolvedValue([]);
  host.propertyInspector.mockImplementation(async () => ({
    revision: { size: 1, mtime_ms: 1, hash }, target, breadcrumb: [{ target, label: "item.md" }], fields,
    properties: Object.entries(saved).map(([key, value]) => ({
      key, value, value_type: Array.isArray(value) ? "list" : "text", source_block_id: null, origin: "frontmatter",
      inheritance_depth: 0, conflicted: false, diagnostics: [],
    })),
    diagnostics: [], task_statuses: [], transitions: [],
  }));
  root = document.body.appendChild(document.createElement("div"));
  dispose = render(() => (
    <PropertyInspector
      path={path()} line={null} indexVersion={version()} disabled={() => false}
      saving={saving} behind={(shown) => shown.hash !== disk()}
      applyMarkdownPatch={(_target, key, patch, revision) => {
        patches.push([key, patch, revision.hash]);
        return new Promise((resolve) => { answers.push(resolve); });
      }}
    />
  ), root);
  await settle();
});
afterEach(() => {
  dispose();
  root.remove();
});

describe("the keyboard's place while a property is saved", () => {
  it("stays in the box on Enter, through the write and the reading back", async () => {
    type("status", "done");
    change("status");
    expect([focused(), box("status").disabled]).toEqual(["status", false]);
    await answer();
    setSaving(true);
    expect([focused(), box("status").disabled]).toEqual(["status", false]);
    setSaving(false);
    await readAgain({ ...saved, status: "done" });
    expect([focused(), box("status").value]).toEqual(["status", "done"]);
  });

  it("stays in the next box, and keeps what is typed there or typed on in the first", async () => {
    type("status", "done");
    change("status");
    type("owner", "Bra");
    await answer();
    await readAgain({ ...saved, status: "done" });
    expect([focused(), box("owner").value]).toEqual(["owner", "Bra"]);

    type("status", "done soon");
    await readAgain({ ...saved, status: "changed elsewhere" }, "three");
    expect(box("status").value).toBe("done soon");
  });

  it("stays on a value that was empty, which Enter writes once", async () => {
    await readAgain({ entries: [] });
    type("status", "open");
    enter("status");
    await answer();
    box("owner").focus();
    box("status").focus();
    expect(patches).toEqual([["status", { kind: "add", value: "open" }, "two"]]);
    await readAgain({ status: "open", entries: [] }, "three");
    expect(box("status").hasAttribute("data-empty-slot")).toBe(false);
    expect(focused()).toBe("status");
  });

  it("goes from a new list item to the button for the next one, and keeps the text of that one", async () => {
    box("Add to entries").click();
    type("entries item 4", "d");
    enter("entries item 4");
    await answer();
    expect(focused()).toBe("Add to entries");
    box("Add to entries").click();
    expect(box("entries item 4").value).toBe("");
    type("entries item 4", "e");
    await readAgain({ ...saved, entries: ["a", "b", "c", "d"] });
    expect([focused(), box("entries item 5").value]).toEqual(["entries item 5", "e"]);
  });
});

describe("a second edit before the first is saved", () => {
  it("waits for the write, the save and the reading back, then uses the new revision", async () => {
    type("status", "done");
    change("status");
    type("owner", "Bravo");
    change("owner");
    expect(patches).toHaveLength(1);
    setSaving(true);
    await answer();
    setDisk("two");
    setSaving(false);
    await settle();
    expect(patches).toHaveLength(1);
    await readAgain({ ...saved, status: "done" });
    expect(patches[1]).toEqual(["owner", { kind: "set", value: "Bravo" }, "two"]);
  });

  it("puts a second new list item after the first", async () => {
    for (const text of ["d", "e"]) {
      box("Add to entries").click();
      type("entries item 4", text);
      enter("entries item 4");
      await answer();
    }
    expect(patches.map(([, patch]) => patch)).toEqual([
      { kind: "set_list_item", value: { index: 3, value: "d" } },
      { kind: "set_list_item", value: { index: 4, value: "e" } },
    ]);
  });

  it("puts a new list item after one that is read back while it waits", async () => {
    box("Add to entries").click();
    type("entries item 4", "d");
    enter("entries item 4");
    await answer();
    box("Add to entries").click();
    type("entries item 4", "e");
    setSaving(true);
    enter("entries item 4");
    setDisk("two");
    setSaving(false);
    await readAgain({ ...saved, entries: ["a", "b", "c", "d"] });
    expect(patches[1]).toEqual(["entries", { kind: "set_list_item", value: { index: 4, value: "e" } }, "two"]);
    await answer();
    expect(focused()).toBe("Add to entries");
  });

  it("does not remove another list item than the one pointed at", async () => {
    box("Remove entries item 1").click();
    await answer();
    box("Remove entries item 2").click();
    await settle();
    expect(patches).toHaveLength(1);
    expect(root.querySelector('[role="status"]')!.textContent).toContain("The list changed");
  });

  it("says so when the note is left before its turn comes", async () => {
    type("status", "done");
    change("status");
    type("owner", "Bravo");
    change("owner");
    setPath("other.md");
    await answer();
    expect(patches).toHaveLength(1);
    expect(state.notice).toContain("owner was not saved in item.md");
  });
});
