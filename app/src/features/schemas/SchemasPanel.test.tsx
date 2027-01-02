// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { SchemaFile } from "../../host";

const host = vi.hoisted(() => ({
  vaultGeneration: vi.fn(() => 7),
  schemaFiles: vi.fn(),
  schemaFileSave: vi.fn(),
  schemaFileDelete: vi.fn(),
}));
vi.mock("../../host", async (original) => ({
  ...(await original<typeof import("../../host")>()),
  host,
}));

import { setState } from "../../state/vault";
import { moveField, parseSchema, setChoices, setFieldType } from "./schema";
import SchemasPanel from "./SchemasPanel";
import { keepDraftsFor } from "./state";

const source = {
  $id: "item",
  mine: 1,
  properties: { zulu: { type: "string", pattern: "a" }, alpha: { type: "number" } },
  required: ["zulu"],
  "x-notes": { match: [{ folder: "Items" }, { property: "group", in: ["a"] }], shapes: [{ key: "alpha" }] },
};
const item: SchemaFile = {
  file: "item.schema.json", id: "item", text: JSON.stringify(source), hash: "h1", notes: 2,
  files: [".notes-app/rules/a.toml"], problems: [],
};
const broken: SchemaFile = { file: "bad.json", id: "bad", text: "{ no", hash: "h2", notes: 0, files: [], problems: ["not JSON"] };

let root: HTMLDivElement;
let dispose: (() => void) | undefined;
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
const button = (name: string) =>
  [...root.querySelectorAll("button")].find((b) => (b.getAttribute("aria-label") ?? b.textContent) === name)!;
const field = (label: string, within: ParentNode = root) =>
  within.querySelector<HTMLInputElement>(`[aria-label="${label}"]:is(input, select)`)
  ?? [...within.querySelectorAll("label")].find((l) => l.querySelector("span")?.textContent === label)!
    .querySelector<HTMLInputElement>("input, select, textarea")!;
const type = (input: HTMLInputElement, value: string, event = "input") => {
  input.value = value;
  input.dispatchEvent(new Event(event, { bubbles: true }));
};
const submit = () => root.querySelector("form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
const rows = () => [...root.querySelectorAll(".relation-list button")].map((b) => b.textContent);
const choose = (name: string) =>
  [...root.querySelectorAll<HTMLButtonElement>(".relation-list button")]
    .find((b) => b.querySelector(".relation-name")!.textContent === name)!.click();
const saved = () => JSON.parse(host.schemaFileSave.mock.lastCall![1]);
const property = (name: string) =>
  [...root.querySelectorAll<HTMLElement>(".schema-fields > li")].find((li) => li.querySelector(".relation-name")!.textContent === name)!;

beforeEach(async () => {
  vi.clearAllMocks();
  keepDraftsFor("none");
  host.schemaFiles.mockResolvedValue([broken, item]);
  host.schemaFileSave.mockResolvedValue([broken, item]);
  host.schemaFileDelete.mockResolvedValue([broken]);
  setState({ vaultKey: "one", info: {} as never, readOnly: false });
  root = document.body.appendChild(document.createElement("div"));
  dispose = render(() => <SchemasPanel />, root);
  await settle();
});

afterEach(() => {
  dispose?.();
  root.remove();
  setState({ vaultKey: null, info: null });
});

describe("Schemas (REQ-PRP-24)", () => {
  it("lists every schema, with its notes and a mark on one with a problem", () => {
    expect(rows()).toEqual(["bad0 notes", "item2 notes"]);
    expect(root.querySelectorAll('[aria-label="has problems"]')).toHaveLength(1);
  });

  it("saves a change and keeps the order and every member it does not show", async () => {
    choose("item");
    type(field("Folder"), "Things");
    field("Required", property("alpha")).click();
    type(field("Highest", property("alpha")), "9", "change");
    submit();
    await settle();
    expect(host.schemaFileSave).toHaveBeenCalledWith("item.schema.json", expect.any(String), "h1", 7);
    expect(saved()).toEqual({
      ...source,
      properties: { zulu: source.properties.zulu, alpha: { type: "number", maximum: 9 } },
      required: ["zulu", "alpha"],
      "x-notes": { ...source["x-notes"], match: [{ folder: "Things" }, { property: "group", in: ["a"] }] },
    });
    expect(Object.keys(saved().properties)).toEqual(["zulu", "alpha"]);
    expect(root.querySelector(".relation-status")!.textContent).toBe("Saved.");
  });

  it("adds a schema with a rule and a choice, and never without a choice", async () => {
    type(field("New schema"), "Reading List");
    submit();
    expect(root.querySelector("h3")!.textContent).toBe("reading-list");
    button("Add rule").click();
    type(field("Property name"), "kind");
    type(field("Property value"), "book");
    type(field("New property"), "state");
    button("Add property").click();
    type(field("Type", property("state")), "enum", "change");
    submit();
    expect(host.schemaFileSave).not.toHaveBeenCalled();
    expect(root.querySelector('[role="alert"]')!.textContent).toContain("Add a choice to state");
    type(property("state").querySelector<HTMLInputElement>('input[placeholder="Add…"]')!, "open", "change");
    submit();
    await settle();
    expect(host.schemaFileSave.mock.lastCall).toEqual(["reading-list.schema.json", expect.any(String), null, 7]);
    expect(saved()).toMatchObject({
      $id: "reading-list",
      properties: { state: { type: "string", enum: ["open"] } },
      "x-notes": { match: [{ property: "kind", equals: "book" }] },
    });
  });

  it("shows a file it cannot read as text, so it can be put right", async () => {
    choose("bad");
    expect(root.querySelector(".relation-problems")!.textContent).toBe("not JSON");
    const text = root.querySelector<HTMLTextAreaElement>(".schema-source")!;
    expect(text.value).toBe("{ no");
    expect(text.closest("details")!.open).toBe(true);
    text.value = '{ "$id": "bad" }';
    text.dispatchEvent(new Event("input", { bubbles: true }));
    expect(root.querySelector(".schema-fields")).not.toBeNull();
    submit();
    await settle();
    expect(host.schemaFileSave).toHaveBeenCalledWith("bad.json", '{ "$id": "bad" }', "h2", 7);
  });

  it("says so before it replaces a file that changed meanwhile", async () => {
    choose("item");
    type(field("Folder"), "Things");
    host.schemaFiles.mockResolvedValue([{ ...item, hash: "h9" }]);
    setState("indexVersion", (n) => n + 1);
    await settle();
    submit();
    expect(host.schemaFileSave).not.toHaveBeenCalled();
    expect(root.querySelector('[role="alert"]')!.textContent).toContain("changed since");
  });

  it("deletes only after saying what stays", async () => {
    choose("item");
    button("Delete the schema item").click();
    expect(root.querySelector(".relation-confirm")!.textContent).toContain(".notes-app/rules/a.toml");
    expect(host.schemaFileDelete).not.toHaveBeenCalled();
    button("Delete").click();
    await settle();
    expect(host.schemaFileDelete).toHaveBeenCalledWith("item.schema.json", "h1", 7);
    expect(rows()).toEqual(["bad0 notes"]);
  });

  it("keeps what a change does not touch", () => {
    const moved = moveField(parseSchema(item.text)!, "alpha", -1);
    expect(Object.keys(moved.properties as object)).toEqual(["alpha", "zulu"]);
    expect(setFieldType({ type: "string", title: "T", "x-notes": { kind: "link", storage: "app" } }, "date"))
      .toEqual({ type: "string", format: "date", title: "T", "x-notes": { storage: "app" } });
    expect(setChoices({ enum: [1, "two"] }, ["1", "two", "three"]).enum).toEqual([1, "two", "three"]);
  });
});
