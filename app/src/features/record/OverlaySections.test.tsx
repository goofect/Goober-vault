// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hostMock = vi.hoisted(() => ({ noteOverlay: vi.fn() }));
const openNote = vi.hoisted(() => vi.fn());
vi.mock("../../host", () => ({ host: hostMock }));
vi.mock("../../state/vault", async () => ({
  ...(await vi.importActual<typeof import("../../state/vault")>("../../state/vault")),
  openNote,
}));

import { setState } from "../../state/vault";
import { OverlaySections, overlayHasContent } from "./OverlaySections";

const ref = (path: string, title = path.replace(".md", "")) => ({ entity_id: path, kind: "note", path, title });
const plain = {
  entity_id: "id-a",
  status: "active",
  labels: [{ label: "Alpha", lang: "", kind: "pref", scope_note: null, origin: "frontmatter" }],
  redirects_out: [],
  redirects_in: [],
  inferred: [],
  inferred_truncated: false,
  assertions: [],
};

let root: HTMLDivElement;
let dispose: (() => void) | undefined;
const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

async function mount(path = "Alpha.md") {
  root = document.createElement("div");
  document.body.append(root);
  dispose = render(() => <OverlaySections path={path} />, root);
  await flush();
}

beforeEach(() => {
  vi.clearAllMocks();
  setState({ vaultKey: "V", indexVersion: 1 });
});
afterEach(() => {
  dispose?.();
  root?.remove();
});

describe("OverlaySections", () => {
  it("renders nothing for a note with no enrichment", async () => {
    hostMock.noteOverlay.mockResolvedValue(plain);
    await mount();
    expect(hostMock.noteOverlay).toHaveBeenCalledWith("Alpha.md");
    expect(root.innerHTML).toBe("");
    expect(overlayHasContent(null)).toBe(false);
    expect(overlayHasContent(plain)).toBe(false);
  });

  it("renders nothing when the read fails", async () => {
    hostMock.noteOverlay.mockRejectedValue(new Error("boom"));
    await mount();
    expect(root.innerHTML).toBe("");
  });

  it("lists inferred relations by predicate with a trace and opens the other note", async () => {
    hostMock.noteOverlay.mockResolvedValue({
      ...plain,
      inferred: [
        {
          predicate: "rel", direction: "out", other: ref("Gamma.md"), depth: 2, rule_kind: "transitive", rule_id: "rel",
          trace: [
            { predicate: "rel", source: ref("Alpha.md"), target: ref("Beta.md") },
            { predicate: "rel", source: ref("Beta.md"), target: ref("Gamma.md") },
          ],
        },
        { predicate: "peer", direction: "in", other: ref("Delta.md"), depth: 1, rule_kind: "symmetric", rule_id: "peer", trace: [] },
      ],
    });
    await mount();
    const section = root.querySelector('[aria-label="Inferred relations"]')!;
    expect([...section.querySelectorAll("h4")].map((h) => h.textContent)).toEqual(["rel", "peer"]);
    const transitive = section.querySelector<HTMLElement>('[data-rule="transitive"]')!;
    expect(transitive.textContent).toContain("2 steps");
    expect(transitive.querySelectorAll(".overlay-trace li")).toHaveLength(2);
    // A row with no understood trace offers no "Why".
    expect(section.querySelector('[data-rule="symmetric"] details')).toBeNull();
    transitive.querySelector<HTMLButtonElement>(".overlay-link")!.click();
    expect(openNote).toHaveBeenCalledWith("Gamma.md");
  });

  it("shows status, redirects, non-file labels and qualifiers", async () => {
    hostMock.noteOverlay.mockResolvedValue({
      ...plain,
      status: "merged",
      labels: [...plain.labels, { label: "Nickname", lang: "en", kind: "alt", scope_note: "informal", origin: "catalog" }],
      redirects_out: [{ other: ref("Beta.md"), kind: "merged_into", effective_year: 2020 }],
      assertions: [{
        predicate: "rel", target: "Beta.md",
        qualifiers: [
          { key: "since", value_type: "number", value: "2020", origin: "child_block" },
          { key: "source", value_type: "text", value: "ledger", origin: "catalog" },
          { key: "empty", value_type: "unset", value: null, origin: "span" },
        ],
      }],
    });
    await mount();
    expect(root.querySelector('[aria-label="Status and redirects"]')!.textContent).toContain("merged into");
    expect(root.querySelector('[aria-label="Status and redirects"]')!.textContent).toContain("2020");
    expect(root.querySelector('[aria-label="Labels"]')!.textContent).toContain("Nickname");
    const qualifiers = root.querySelector('[aria-label="Relation qualifiers"]')!;
    expect(qualifiers.querySelectorAll("li")).toHaveLength(3);
    expect(qualifiers.querySelector('[data-origin="catalog"] .overlay-badge')?.textContent).toBe("catalog");
    expect(qualifiers.textContent).toContain("\u2014");
  });

  it("ignores an answer that arrives after the note changed", async () => {
    let finish: (value: unknown) => void = () => {};
    hostMock.noteOverlay.mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    hostMock.noteOverlay.mockResolvedValueOnce(plain);
    await mount();
    setState("indexVersion", 2);
    await flush();
    finish({ ...plain, status: "deprecated" });
    await flush();
    expect(root.innerHTML).toBe("");
  });
});
