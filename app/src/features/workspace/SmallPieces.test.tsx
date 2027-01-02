import { render } from "solid-js/web";
import type { JSX } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hostMock = vi.hoisted(() => ({ propertyInspector: vi.fn(), search: vi.fn() }));
vi.mock("../../host", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../host")>()),
  host: { ...(await importOriginal<typeof import("../../host")>()).host, ...hostMock },
}));

import { setState, state } from "../../state/vault";
import { LabelPiece, PathPiece, PropertyPiece, SearchBoxPiece } from "./SmallPieces";

const field = (key: string, value_type: string, more = {}) => ({ key, value_type, enum_values: [], minimum: null, maximum: null, storage: "markdown", placement: null, widget: null, required: false, prompt: false, computed: false, ...more });
const value = (key: string, value_type: string, of: unknown) => ({ key, value_type, value: of, origin: "file", source_block_id: null, conflicted: false, diagnostics: [] });
const note = {
  revision: { size: 1, mtime_ms: 1, hash: "one" }, target: { scope: "file" }, breadcrumb: [], diagnostics: [], transitions: [],
  fields: [field("state", "enum", { enum_values: ["open", "done"] })],
  properties: [value("owner", "text", "Bravo"), value("count", "number", 12)],
};

let dispose: (() => void) | undefined;
const show = (piece: () => JSX.Element) => { dispose = render(piece, document.body); return document.body; };
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(() => {
  hostMock.propertyInspector.mockResolvedValue(note);
  setState({ vaultKey: "one", current: "items/more/Alpha.md", info: { note_count: 1 } as never, diagnostics: [] });
});
afterEach(() => {
  dispose?.();
  document.body.replaceChildren();
  setState({ vaultKey: null, current: null, info: null, query: "", hits: [] });
});

describe("small pieces", () => {
  it("tell what the app knows, in words of their own or the person's", async () => {
    show(() => <>
      <LabelPiece text="" value="notes" badge={false} />
      <LabelPiece text="All {} here" value="notes" badge />
      <LabelPiece text="" value="folder" badge={false} />
      <LabelPiece text="Owner: {}" value="property" property="owner" badge={false} />
      <LabelPiece text="Only words" badge={false} />
    </>);
    await settle();
    expect([...document.querySelectorAll("[data-part=label]")].map((each) => each.textContent)).toEqual(["1 note", "All 1 here", "items/more", "Owner: Bravo", "Only words"]);
    setState("info", "note_count", 1200);
    expect(document.querySelector("[data-part=label]")!.textContent).toBe(`${(1200).toLocaleString()} notes`);
  });

  it("show one property and nothing else, also one the note does not have yet", async () => {
    show(() => <>
      <PropertyPiece property="count" form="number" />
      <PropertyPiece property="state" form="text" />
      <PropertyPiece property="kind" form="select" options={["one", "two"]} />
      <PropertyPiece property="ready" form="checkbox" />
      <PropertyPiece property="" />
    </>);
    await settle();
    await settle();
    const fields = [...document.querySelectorAll<HTMLElement>(".record-field")];
    expect(fields.map((each) => each.querySelectorAll(".property-inspector-row").length)).toEqual([1, 1, 1, 1]);
    expect(fields[0].querySelector("input")!.value).toBe("12");
    expect(fields[0].querySelectorAll(".property-inspector-steps button")).toHaveLength(2);
    // What a type declares comes before the form.
    expect([...fields[1].querySelectorAll("option")].map((each) => each.textContent)).toEqual(["Choose…", "open", "done"]);
    expect([...fields[2].querySelectorAll("option")].map((each) => each.textContent)).toEqual(["Choose…", "one", "two"]);
    expect(fields[3].querySelector<HTMLInputElement>("input[type=checkbox]")!.checked).toBe(false);
    expect(fields.some((each) => each.querySelector(".record-panel-header, .property-inspector-new"))).toBe(false);
    expect(document.querySelector("[data-part=piece-problem]")!.textContent).toBe("Name a property in the Layout editor.");
  });

  it("say where the open note is", () => {
    show(() => <PathPiece />);
    expect([...document.querySelectorAll("li")].map((each) => each.textContent)).toEqual(["items", "more", "Alpha"]);
    expect(document.querySelector("[aria-current=page]")!.textContent).toBe("Alpha");
    setState("current", null);
    expect(document.querySelector("nav")!.textContent).toBe("No note open.");
  });

  it("show what the search box finds only while it is in use", () => {
    setState({ query: "alpha", hits: [{ kind: "name", path: "items/Alpha.md", line: null, snippet: "" } as never] });
    show(() => <><SearchBoxPiece /><button>Away</button></>);
    const found = () => document.querySelectorAll("[data-part=search-found] .result").length;
    expect(found()).toBe(0);
    document.querySelector("input")!.focus();
    expect(found()).toBe(1);
    document.querySelector<HTMLElement>(".result")!.focus();
    expect(found()).toBe(1);
    [...document.querySelectorAll("button")].at(-1)!.focus();
    expect(found()).toBe(0);
    expect(state.query).toBe("alpha");
  });
});
