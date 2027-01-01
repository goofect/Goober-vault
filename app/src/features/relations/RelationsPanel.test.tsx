// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { RelationRename, RelationSchema, RelationSchemas } from "../../host";

const relation = (name: string, over: Partial<RelationSchema> = {}): RelationSchema => ({
  name, declared: true, entry: "{}", uses: 0, notes: 0, referenced_by: [], files: [], problems: [], ...over,
});

const host = vi.hoisted(() => ({
  vaultGeneration: vi.fn(() => 7),
  relationSchemas: vi.fn(),
  relationSchemaSave: vi.fn(),
  relationSchemaDelete: vi.fn(),
  relationRenamePlan: vi.fn(),
  relationRename: vi.fn(),
}));
vi.mock("../../host", async (original) => ({
  ...(await original<typeof import("../../host")>()),
  host,
}));

import { setState } from "../../state/vault";
import RelationsPanel from "./RelationsPanel";
import { keepDraftsFor, showRelation } from "./state";

const listed: RelationSchemas = {
  relations: [
    relation("linked", { declared: false, uses: 2, notes: 1 }),
    relation("wide", {
      entry: JSON.stringify({ cardinality: "one", mine: 1, qualifiers: { by: { required: true } } }),
      uses: 3,
      notes: 2,
      referenced_by: ["child"],
      files: [".notes-app/rules/a.toml"],
    }),
  ],
  schema_ids: ["item"],
  file_hash: "h1",
  unreadable: null,
};

let root: HTMLDivElement;
let dispose: (() => void) | undefined;
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
const button = (name: string) =>
  [...root.querySelectorAll("button")].find((b) => (b.getAttribute("aria-label") ?? b.textContent) === name)!;
const field = (label: string) =>
  [...root.querySelectorAll("label")].find((l) => l.querySelector("span")?.textContent === label)!
    .querySelector<HTMLInputElement>("input, select, textarea")!;
const type = (label: string, value: string, event = "input") => {
  const input = field(label);
  input.value = value;
  input.dispatchEvent(new Event(event, { bubbles: true }));
};
const submit = () => root.querySelector("form.relation-form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
const rows = () => [...root.querySelectorAll(".relation-list button")].map((b) => b.textContent);
const choose = async (name: string) => {
  [...root.querySelectorAll<HTMLButtonElement>(".relation-list button")]
    .find((b) => b.querySelector(".relation-name")!.textContent === name)!.click();
  await settle();
};
const saved = () => JSON.parse(host.relationSchemaSave.mock.calls.at(-1)![1]);

beforeEach(async () => {
  vi.clearAllMocks();
  host.relationSchemas.mockResolvedValue(listed);
  host.relationSchemaSave.mockResolvedValue({ ...listed, file_hash: "h2" });
  host.relationSchemaDelete.mockResolvedValue({ ...listed, relations: [listed.relations[0]], file_hash: "h2" });
  root = document.createElement("div");
  document.body.append(root);
  setState({ info: { name: "Alpha" } as never, vaultKey: "a", readOnly: false });
  dispose = render(() => <RelationsPanel />, root);
  await settle();
});

afterEach(() => {
  dispose?.();
  dispose = undefined;
  root.remove();
  keepDraftsFor(null);
  setState({ info: null, readOnly: false });
});

describe("Relations panel (REQ-ONT-41)", () => {
  it("lists declared and written relations with their uses", () => {
    expect(rows()).toEqual(["linkednot declared, 2 uses", "wide3 uses"]);
  });

  it("saves a change and keeps what the form does not show", async () => {
    await choose("wide");
    expect(field("Most targets per note").value).toBe("1");
    type("Label", "Wide");
    type("Most targets per note", "3", "change");
    submit();
    await settle();
    expect(host.relationSchemaSave).toHaveBeenCalledWith("wide", expect.any(String), "h1", 7);
    expect(saved()).toEqual({ label: "Wide", max: 3, mine: 1, qualifiers: { by: { required: true } } });
    expect(root.querySelector(".relation-form > [role='status']")!.textContent).toBe("Saved.");
  });

  it("declares a relation that is only written, and a new one by name", async () => {
    await choose("linked");
    submit();
    await settle();
    expect(host.relationSchemaSave.mock.calls.at(-1)!.slice(0, 2)).toEqual(["linked", "{}"]);
    button("All relations").click();
    const name = field("New relation");
    name.value = "Beta";
    name.dispatchEvent(new Event("input", { bubbles: true }));
    root.querySelector("form.relation-add")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    await settle();
    expect(root.querySelector("h3")!.textContent).toBe("Beta");
    expect(root.textContent).toContain("Not declared yet");
  });

  it("declares the other side of an inverse without cutting the two apart", async () => {
    host.relationSchemas.mockResolvedValue({
      ...listed,
      relations: [
        relation("back", { declared: false, referenced_by: ["forth"] }),
        relation("forth", { entry: `{"inverse":"back"}` }),
      ],
    });
    setState("indexVersion", (version) => version + 1);
    await settle();
    expect(rows()[0]).toBe("backnamed by forth");
    await choose("back");
    submit();
    await settle();
    expect(saved()).toEqual({ inverse: "forth" });
  });

  it("says what a delete touches before it deletes", async () => {
    await choose("wide");
    button("Delete the relation wide").click();
    const confirm = root.querySelector("[aria-label='Confirm delete']")!;
    expect(confirm.textContent).toContain("Notes are not changed");
    expect(confirm.textContent).toContain("removed from: child");
    expect(confirm.textContent).toContain(".notes-app/rules/a.toml");
    expect(host.relationSchemaDelete).not.toHaveBeenCalled();
    button("Delete").click();
    await settle();
    expect(host.relationSchemaDelete).toHaveBeenCalledWith("wide", "h1", 7);
    expect(rows()).toEqual(["linkednot declared, 2 uses"]);
    expect(root.textContent).toContain("Deleted wide. Notes that write it still link.");
  });

  it("keeps an unsaved change and does not replace a declaration changed meanwhile without saying so", async () => {
    await choose("wide");
    type("Label", "Mine");
    button("All relations").click();
    expect(rows()[1]).toBe("wideunsaved, 3 uses");
    host.relationSchemas.mockResolvedValue({
      ...listed,
      relations: [listed.relations[0], { ...listed.relations[1], entry: `{"label":"Theirs"}` }],
      file_hash: "h9",
    });
    setState("indexVersion", (version) => version + 1);
    await settle();
    await choose("wide");
    expect(field("Label").value).toBe("Mine");
    submit();
    await settle();
    expect(host.relationSchemaSave).not.toHaveBeenCalled();
    expect(root.querySelector("[role='alert']")!.textContent).toContain("changed since you opened it");
    submit();
    await settle();
    expect(saved().label).toBe("Mine");
    expect(host.relationSchemaSave.mock.calls.at(-1)![2]).toBe("h9");
  });

  it("shows the relation it is asked for, and writes nothing in a read-only folder", async () => {
    setState("readOnly", true);
    showRelation("wide");
    await settle();
    expect(root.querySelector("h3")!.textContent).toBe("wide");
    expect(button("Delete the relation wide")).toBeUndefined();
    expect(root.querySelector<HTMLFieldSetElement>("fieldset.relation-fields")!.disabled).toBe(true);
    expect(button("Save").getAttribute("aria-disabled")).toBe("true");
    submit();
    expect(host.relationSchemaSave).not.toHaveBeenCalled();
  });
});

const preview: RelationRename = {
  from: "wide",
  to: "broad",
  plan: {
    id: "rename-relation-1", description: null, spec_hash: "s", status: "planned", catalog_changes: [], applied: [],
    files: [
      { path: ".notes-app/predicates.json", before_hash: "a", after_hash: "b", patches: [] },
      { path: "Alpha.md", before_hash: "c", after_hash: "d", patches: [] },
    ],
    skipped: [{ path: "Bravo.md", reason: "dirty_open_note" }],
  },
  lines: [{ path: "Alpha.md", line: 3, before: "wide:: [[Charlie]]", after: "broad:: [[Charlie]]" }],
  more_lines: 0,
  by_hand: [".notes-app/rules/a.toml"],
};

describe("Renaming a relation (REQ-ONT-42)", () => {
  const ask = async () => {
    await choose("wide");
    button("Rename the relation wide").click();
    type("New name", "broad");
    root.querySelector("form.relation-add")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    await settle();
  };

  it("previews every change and writes only when told to", async () => {
    host.relationRenamePlan.mockResolvedValue(preview);
    host.relationRename.mockResolvedValue({ ...preview.plan, status: "partial" });
    await ask();

    expect(host.relationRenamePlan).toHaveBeenCalledWith("wide", "broad", 7);
    expect(root.textContent).toContain("1 line in 1 note would change.");
    expect(root.textContent).toContain("Declarations that would change: .notes-app/predicates.json.");
    expect(root.textContent).toContain("Bravo.md: it has unsaved changes");
    expect(root.textContent).toContain("Change them by hand: .notes-app/rules/a.toml.");
    expect(root.querySelector("del")!.textContent).toBe("wide:: [[Charlie]]");
    expect(root.querySelector("ins")!.textContent).toBe("broad:: [[Charlie]]");
    expect(host.relationRename).not.toHaveBeenCalled();

    button("Rename").click();
    await settle();

    expect(host.relationRename).toHaveBeenCalledWith(preview, 7);
    expect(root.querySelector("h3")!.textContent).toBe("broad");
    expect(root.textContent).toContain("Renamed wide to broad. 1 file could not be changed and still writes wide.");
  });

  it("shows a new preview when things changed since the last one", async () => {
    host.relationRenamePlan.mockResolvedValue(preview);
    host.relationRename.mockRejectedValue({ code: "stale_plan", message: "changed" });
    await ask();
    button("Rename").click();
    await settle();

    expect(host.relationRenamePlan).toHaveBeenCalledTimes(2);
    expect(root.textContent).toContain("Something changed since the preview. This is a new one.");
    expect(button("Rename")).toBeDefined();
  });

  it("forgets the preview when the name is changed", async () => {
    host.relationRenamePlan.mockResolvedValue(preview);
    await ask();
    type("New name", "broader");

    expect(button("Rename")).toBeUndefined();
  });
});
