// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { hostMock } = vi.hoisted(() => ({
  hostMock: { propertyInspector: vi.fn(), noteRead: vi.fn(), typeDefine: vi.fn(), typeMatchCounts: vi.fn(), vaultGeneration: vi.fn() },
}));
vi.mock("../../host", () => ({
  host: hostMock,
  errorText: (error: unknown) => (error && typeof error === "object" && "message" in error ? String(error.message) : String(error)),
}));

import type { TypeMatch } from "../../host";
import { commands, commandsForCurrentWorkspace } from "../../commands";
import { setState, state } from "../../state/vault";
import { DefineTypeDialog } from "./DefineTypeDialog";
import { defineTypeRequest, openDefineType, setDefineTypeRequest } from "./dialogState";
import { flush, restoreDialog, stubDialog } from "./testDialog";

const property = (key: string, value_type: string, value: unknown, origin = "frontmatter") => ({
  key, value_type, value, source_block_id: null, origin, inheritance_depth: 0, conflicted: false, diagnostics: [],
});
const inspector = (properties: unknown[]) => ({ properties, fields: [], breadcrumb: [], diagnostics: [] });
const own = [
  property("group", "text", "Bravo"),
  property("count", "number", 3),
  property("owner", "link", "[[Alpha]]"),
  property("filled", "text", "x", "default"),
  property("computed", "number", 1, "virtual"),
];

let root: HTMLDivElement;
let dispose: (() => void) | undefined;

beforeEach(() => {
  stubDialog();
  hostMock.propertyInspector.mockReset().mockResolvedValue(inspector(own));
  hostMock.vaultGeneration.mockReset().mockReturnValue(1);
  hostMock.noteRead.mockReset().mockResolvedValue({ text: "" });
  hostMock.typeMatchCounts.mockReset().mockImplementation(async (rules: unknown[]) => rules.map(() => 1));
  hostMock.typeDefine.mockReset().mockResolvedValue(".notes-app/schemas/item.schema.json");
  root = document.createElement("div");
  document.body.append(root);
  dispose = render(() => <DefineTypeDialog />, root);
});
afterEach(() => {
  dispose?.();
  root.remove();
  setDefineTypeRequest(null);
  setState({ readOnly: false, current: null, notice: null });
  restoreDialog();
});

const get = <T extends HTMLElement = HTMLInputElement>(label: string) => root.querySelector<T>(`[aria-label="${label}"]`)!;
const dialog = () => root.querySelector<HTMLDialogElement>("dialog")!;
function type(element: HTMLInputElement | HTMLSelectElement, value: string) {
  element.value = value;
  element.dispatchEvent(new Event("input", { bubbles: true }));
  element.dispatchEvent(new Event("change", { bubbles: true }));
}
const save = async () => {
  root.querySelector("form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
  await flush();
};
const description = (element: Element) => (element.getAttribute("aria-describedby") ?? "")
  .split(" ").map((id) => (id ? root.querySelector(`#${id}`)?.textContent : "")).join(" ").trim();
async function open(path = "Items/Alpha.md") {
  openDefineType(path);
  await flush();
}
const alert = () => root.querySelector('[role="alert"]')?.textContent ?? "";

describe("Make a type from a note", () => {
  it("lists the note's own properties and their types, all optional", async () => {
    await open();
    expect(hostMock.propertyInspector).toHaveBeenCalledWith("Items/Alpha.md", undefined, { scope: "file" });
    const rows = [...root.querySelectorAll(".definition-fields li")].map((row) => row.textContent);
    expect(rows).toEqual([
      expect.stringContaining("group"),
      expect.stringContaining("count"),
      expect.stringContaining("owner"),
    ]);
    expect(rows[1]).toContain("Number");
    expect(rows[2]).toContain("Link");
    for (const box of root.querySelectorAll<HTMLInputElement>('.definition-fields input[type="checkbox"]')) {
      expect(box.checked).toBe(false);
    }
  });

  it("saves into the folder it was opened in, never one opened meanwhile", async () => {
    await open();
    hostMock.vaultGeneration.mockReturnValue(2);
    type(get("Type name"), "item");
    await save();
    expect(hostMock.typeDefine.mock.calls[0][1]).toBe(1);
  });

  it("is not closed by the answer to a save that an earlier request sent", async () => {
    let finish!: (value: unknown) => void;
    hostMock.typeDefine.mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    await open();
    type(get("Type name"), "item");
    await save();
    setDefineTypeRequest(null);
    await open("Items/Bravo.md");
    finish(".notes-app/schemas/item.schema.json");
    await flush();
    expect(dialog().hasAttribute("open")).toBe(true);
    expect(defineTypeRequest()).toEqual({ path: "Items/Bravo.md" });
  });

  it("defines a type that matches notes by a property", async () => {
    await open();
    expect(get("Notes where a property has a value").checked).toBe(true);
    // Only text can mark a type.
    expect([...get<HTMLSelectElement>("Property").options].map((option) => option.value)).toEqual(["group", "owner"]);
    expect(get("Value").value).toBe("Bravo");
    type(get("Type name"), "item");
    get("Require count").click();
    await save();
    expect(hostMock.typeDefine).toHaveBeenCalledWith({
      id: "item",
      matches: { kind: "property", value: { key: "group", value: "Bravo" } },
      fields: [
        { key: "group", value_type: "text", required: false },
        { key: "count", value_type: "number", required: true },
        { key: "owner", value_type: "link", required: false },
      ],
    }, 1);
    expect(dialog().hasAttribute("open")).toBe(false);
    expect(defineTypeRequest()).toBeNull();
    expect(state.notice).toContain("item");
  });

  /** Counts as the host would: by property value, or by folder. */
  const notes = (counts: Record<string, number>) => hostMock.typeMatchCounts.mockImplementation(async (rules: TypeMatch[]) =>
    rules.map((rule) => counts[rule.kind === "folder" ? rule.value : `${rule.value.key}=${rule.value.value}`] ?? 0));
  const count = () => root.querySelector('[role="status"]')!.textContent;

  it("says how many notes the rule takes, as it is changed", async () => {
    notes({ "group=Bravo": 1, "group=Delta": 4, Items: 7 });
    await open();
    expect(count()).toBe("1 note matches now.");
    expect(description(root.querySelector("fieldset")!)).toBe("1 note matches now.");
    type(get("Value"), "Delta");
    await flush();
    expect(count()).toBe("4 notes match now. All of them get this type.");
    type(get("Value"), "Echo");
    await flush();
    expect(count()).toBe("No note matches now.");
    get("Notes in a folder").click();
    await flush();
    expect(count()).toBe("7 notes match now. All of them get this type.");
    hostMock.typeMatchCounts.mockRejectedValueOnce({ code: "invalid_query", message: "Name a folder inside the vault." });
    type(get("Folder"), "Items//");
    await flush();
    expect(count()).toBe("");
  });

  it.each([
    ["a property only this note has", { "group=Bravo": 6, "owner=[[Alpha]]": 1, Items: 1 }, "owner"],
    ["the folder, when it holds only this note", { "group=Bravo": 6, "owner=[[Alpha]]": 2, Items: 1 }, null],
    ["the first property, when every rule takes others", { "group=Bravo": 6, "owner=[[Alpha]]": 2, Items: 3 }, "group"],
  ])("starts from %s", async (_name, counts, key) => {
    notes(counts);
    await open();
    expect(get("Notes in a folder").checked).toBe(key === null);
    expect(get<HTMLSelectElement>("Property")?.value ?? null).toBe(key);
  });

  it("fills in the value when another property is chosen", async () => {
    await open();
    type(get<HTMLSelectElement>("Property"), "owner");
    expect(get("Value").value).toBe("[[Alpha]]");
  });

  it("defines a type that matches a folder", async () => {
    await open();
    get("Notes in a folder").click();
    expect(get("Folder").value).toBe("Items");
    type(get("Type name"), "item");
    await save();
    expect(hostMock.typeDefine.mock.calls[0][0].matches).toEqual({ kind: "folder", value: "Items" });
  });

  it("falls back to the folder when no property can mark a type", async () => {
    hostMock.propertyInspector.mockResolvedValue(inspector([property("count", "number", 3)]));
    await open();
    expect(get("Notes in a folder").checked).toBe(true);
    expect(get("Notes where a property has a value").disabled).toBe(true);
    expect(description(get("Notes where a property has a value"))).toBe("No property of this note has a text value.");
  });

  it("ties each error to the field at fault", async () => {
    const submit = () => root.querySelector<HTMLButtonElement>("button[type=submit]")!;
    const faulty = () => [...root.querySelectorAll("[aria-invalid=true]")].map((field) => field.getAttribute("aria-label"));
    await open();
    expect(description(get("Notes where a property has a value"))).toBe("");

    type(get("Type name"), "My/Item");
    await save();
    expect(faulty()).toEqual(["Type name"]);
    expect(description(get("Type name"))).toContain("lowercase letters");

    type(get("Type name"), "item");
    type(get("Value"), " ");
    await save();
    expect(faulty()).toEqual(["Value"]);
    expect(description(get("Value"))).toContain("Enter the value");
    expect(description(get("Type name"))).toBe("");

    get("Notes in a folder").click();
    type(get("Folder"), "");
    await save();
    expect(faulty()).toEqual(["Folder"]);
    expect(description(get("Folder"))).toContain("Name a folder");

    type(get("Folder"), "..");
    hostMock.typeDefine.mockRejectedValueOnce({ code: "invalid_query", message: "invalid query: Name a folder inside the vault." });
    await save();
    expect(faulty()).toEqual(["Folder"]);

    hostMock.typeDefine.mockRejectedValueOnce({ code: "stale_plan", message: "a type named 'item' already exists" });
    await save();
    expect(faulty()).toEqual(["Type name"]);
    expect(description(get("Type name"))).toContain("already exists");

    hostMock.typeDefine.mockRejectedValueOnce({ code: "io", message: "The disk is full." });
    await save();
    expect(faulty()).toEqual([]);
    expect(description(submit())).toBe("The disk is full.");
  });

  it("asks for a usable name and keeps what was entered when refused", async () => {
    await open();
    type(get("Type name"), "My/Item");
    await save();
    expect(alert()).toContain("lowercase letters");
    expect(hostMock.typeDefine).not.toHaveBeenCalled();

    hostMock.typeDefine.mockRejectedValue({ code: "stale_plan", message: "a type named 'item' already exists" });
    type(get("Type name"), "item");
    await save();
    expect(alert()).toContain("already exists");
    expect(dialog().hasAttribute("open")).toBe(true);
    expect(get("Type name").value).toBe("item");
  });
});

describe("type.define command", () => {
  const command = () => commands.find((item) => item.id === "type.define")!;

  it("opens the dialog for the open note", () => {
    expect(command().title).toBe("Make a type from this note");
    setState("current", "Items/Alpha.md");
    command().run();
    expect(defineTypeRequest()).toEqual({ path: "Items/Alpha.md" });
  });

  it("says so when no note is open", () => {
    command().run();
    expect(defineTypeRequest()).toBeNull();
    expect(state.notice).toContain("Open a note");
  });

  it("is not offered in a read-only vault", () => {
    setState({ readOnly: true, current: "Items/Alpha.md" });
    expect(commandsForCurrentWorkspace().some((item) => item.id === "type.define")).toBe(false);
    command().run();
    expect(defineTypeRequest()).toBeNull();
  });
});

describe("a type name typed as words", () => {
  it("is saved in lowercase with hyphens, over properties in the note's own order", async () => {
    hostMock.noteRead.mockResolvedValue({ text: "---\nowner: Alpha\ngroup: north\n---\n" });
    await open();
    type(get("Type name"), "Item Entry");
    await save();
    expect(hostMock.typeDefine.mock.calls[0]![0].id).toBe("item-entry");
    const keys = hostMock.typeDefine.mock.calls[0]![0].fields.map((field: { key: string }) => field.key);
    expect(keys.indexOf("owner")).toBeLessThan(keys.indexOf("group"));
  });
});
