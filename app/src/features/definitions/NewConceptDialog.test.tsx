// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { concepts, hostMock } = vi.hoisted(() => ({
  concepts: { check: vi.fn(), add: vi.fn() },
  hostMock: { vaultGeneration: vi.fn() },
}));
vi.mock("../../host/api/concepts", () => ({ conceptsApi: concepts }));
vi.mock("../../host", () => ({
  host: hostMock,
  errorText: (error: unknown) => (error && typeof error === "object" && "message" in error ? String(error.message) : String(error)),
}));

import type { ConceptCheck, ConceptQuery } from "../../host";
import { newConceptRequest, openNewConcept, setNewConceptRequest } from "./dialogState";
import { NewConceptDialog } from "./NewConceptDialog";
import { flush, restoreDialog, stubDialog } from "./testDialog";

const topics = { id: "topics", title: "Topics" };
/** A check as the core would answer it. */
function answer(query: ConceptQuery, over: Partial<ConceptCheck> = {}): ConceptCheck {
  const id = query.id ?? "free-will";
  return {
    schemes: [topics], id, free_id: id, matches: [],
    scheme_id: query.new_scheme != null ? "my-topics" : query.scheme ?? "",
    file_hash: query.scheme ? "h1" : null,
    ...over,
  };
}

let root: HTMLDivElement;
let dispose: (() => void) | undefined;
let done: ReturnType<typeof vi.fn>;

beforeEach(() => {
  stubDialog();
  done = vi.fn();
  concepts.check.mockReset().mockImplementation(async (query: ConceptQuery) => answer(query));
  concepts.add.mockReset().mockResolvedValue("topics:free-will");
  hostMock.vaultGeneration.mockReset().mockReturnValue(4);
  root = document.createElement("div");
  document.body.append(root);
  dispose = render(() => <NewConceptDialog />, root);
});
afterEach(() => {
  dispose?.();
  root.remove();
  setNewConceptRequest(null);
  restoreDialog();
});

const get = (label: string) => root.querySelector<HTMLInputElement>(`[aria-label="${label}"]`)!;
const dialog = () => root.querySelector<HTMLDialogElement>("dialog")!;
const button = (text: string) => [...root.querySelectorAll("button")].find((b) => b.textContent === text)!;
async function type(label: string, value: string) {
  const element = get(label);
  element.value = value;
  element.dispatchEvent(new Event("input", { bubbles: true }));
  element.dispatchEvent(new Event("change", { bubbles: true }));
  await flush();
}
const save = async () => {
  root.querySelector("form")!.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
  await flush();
};
async function open(name = "Free Will") {
  openNewConcept(name, done as unknown as (inner: string) => void);
  await flush();
  await flush();
}

describe("New concept", () => {
  it("shows the suggested ID and writes only on confirming, then gives the link", async () => {
    await open();
    expect(get("Name").value).toBe("Free Will");
    expect(get("ID").value).toBe("free-will");
    expect([...root.querySelectorAll("option")].map((o) => o.textContent)).toEqual(["Topics", "New scheme…"]);
    expect(concepts.add).not.toHaveBeenCalled();

    await type("Scope note", "the ability to choose");
    await save();
    expect(concepts.add).toHaveBeenCalledWith({
      name: "Free Will", scheme: "topics", new_scheme: null, id: "free-will",
      scope_note: "the ability to choose", expected_hash: "h1",
    }, 4);
    expect(done).toHaveBeenCalledWith("topics:free-will|Free Will");
    expect(dialog().open).toBe(false);
    expect(newConceptRequest()).toBeNull();
  });

  it("writes nothing when cancelled", async () => {
    await open();
    button("Cancel").click();
    await flush();
    expect(concepts.add).not.toHaveBeenCalled();
    expect(done).not.toHaveBeenCalled();
    expect(newConceptRequest()).toBeNull();
  });

  it("offers the concept that has the name, or a separate one under the next number", async () => {
    concepts.check.mockImplementation(async (query: ConceptQuery) => answer(query, {
      free_id: "free-will-2",
      matches: [{ id: "free-will", label: "Free will", shown: "Free will", scope_note: "in ethics", active: true }],
    }));
    concepts.add.mockResolvedValue("topics:free-will-2");
    await open();
    expect(root.textContent).toContain("in ethics");
    expect(root.textContent).toContain("free-will-2");
    await save();
    expect(concepts.add.mock.calls[0]![0]).toMatchObject({ id: "free-will-2" });

    await open();
    button("Use this one").click();
    await flush();
    expect(done).toHaveBeenLastCalledWith("topics:free-will|Free will");
    expect(concepts.add).toHaveBeenCalledTimes(1);
  });

  it("makes a new scheme by its title, with an ID the person may change", async () => {
    concepts.check.mockImplementation(async (query: ConceptQuery) => answer(query, { schemes: [] }));
    concepts.add.mockResolvedValue("mine:free-will");
    await open();
    await type("Scheme title", "My Topics");
    expect(get("Scheme ID").value).toBe("my-topics");
    await type("Scheme ID", "mine");
    await save();
    expect(concepts.add).toHaveBeenCalledWith({
      name: "Free Will", scheme: "mine", new_scheme: "My Topics", id: "free-will",
      scope_note: null, expected_hash: null,
    }, 4);
    expect(done).toHaveBeenCalledWith("mine:free-will|Free Will");
  });

  it("keeps the dialog and says why when the write is refused", async () => {
    concepts.add.mockRejectedValue({ message: "invalid query: An ID holds letters, digits and hyphens." });
    await open();
    await save();
    expect(root.querySelector('[role="alert"]')?.textContent).toBe("An ID holds letters, digits and hyphens.");
    expect(dialog().open).toBe(true);
    expect(done).not.toHaveBeenCalled();
  });
});
