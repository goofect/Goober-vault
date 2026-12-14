// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from "vitest";
import { host, type FreeFormCssLoad } from "../../host";
import { applyFreeFormCss, loadFreeFormCss, wrapFreeFormCss } from "./freeFormCss";

const load = (patch: Partial<FreeFormCssLoad> = {}): FreeFormCssLoad => ({
  enabled: true,
  css: ".item { color: red; }",
  diagnostics: [],
  keep_previous: false,
  ...patch,
});

class FakeSheet {
  text = "";
  replaceSync(text: string) {
    if (text.includes("throw")) throw new Error("rejected");
    this.text = text;
  }
}

const appliedText = () =>
  [...(document.adoptedStyleSheets ?? []), ...document.querySelectorAll<HTMLStyleElement>("#free-form-css")]
    .map((sheet) =>
      sheet instanceof HTMLStyleElement ? (sheet.textContent ?? "") : (sheet as unknown as FakeSheet).text,
    )
    .join("");

afterEach(() => {
  applyFreeFormCss(null);
  vi.restoreAllMocks();
});

describe("free-form stylesheet", () => {
  it("adopts one constructed stylesheet and replaces it on reload, keeping it when replacement fails", () => {
    vi.stubGlobal("CSSStyleSheet", FakeSheet);
    Object.defineProperty(document, "adoptedStyleSheets", { value: [], writable: true, configurable: true });
    try {
      vi.spyOn(console, "error").mockImplementation(() => {});
      applyFreeFormCss(load());
      applyFreeFormCss(load({ css: ".entry { color: blue; }" }));
      expect(document.adoptedStyleSheets).toHaveLength(1);
      expect(appliedText()).toContain("color: blue");
      applyFreeFormCss(load({ css: "throw" }));
      expect(appliedText()).toContain("color: blue");
      applyFreeFormCss(load({ enabled: false }));
      expect(document.adoptedStyleSheets).toHaveLength(0);
    } finally {
      vi.unstubAllGlobals();
      delete (document as unknown as Record<string, unknown>).adoptedStyleSheets;
    }
  });

  it("wraps the serialized text in the last layer", () => {
    expect(wrapFreeFormCss(".item {}")).toBe("@layer user-override {\n.item {}\n}");
    applyFreeFormCss(load());
    expect(appliedText()).toContain("user-override");
    expect(appliedText()).toContain("color: red");
  });

  it("applies nothing when the switch is off, whatever text came with it", () => {
    applyFreeFormCss(load({ enabled: false }));
    expect(appliedText()).toBe("");
  });

  it("turning it off removes what was applied", () => {
    applyFreeFormCss(load());
    applyFreeFormCss(load({ enabled: false, css: "" }));
    expect(appliedText()).toBe("");
  });

  it("keeps the previous stylesheet when the new version is refused", () => {
    applyFreeFormCss(load());
    applyFreeFormCss(load({ css: "", keep_previous: true }));
    expect(appliedText()).toContain("color: red");
  });

  it("keeps the previous stylesheet when a reload fails", async () => {
    applyFreeFormCss(load());
    vi.spyOn(host, "freeFormCssLoad").mockRejectedValue(new Error("unavailable"));
    vi.spyOn(console, "error").mockImplementation(() => {});
    await loadFreeFormCss();
    expect(appliedText()).toContain("color: red");
  });

  it("applies a later successful reload and ignores a superseded one", async () => {
    let finishFirst!: (value: FreeFormCssLoad) => void;
    const spy = vi.spyOn(host, "freeFormCssLoad");
    spy.mockReturnValueOnce(new Promise((resolve) => { finishFirst = resolve; }));
    spy.mockResolvedValueOnce(load({ css: ".entry { color: blue; }" }));
    const first = loadFreeFormCss();
    await loadFreeFormCss();
    finishFirst(load({ css: ".topic { color: green; }" }));
    await first;
    expect(appliedText()).toContain("color: blue");
    expect(appliedText()).not.toContain("green");
  });

  it("a new vault starts with nothing applied", async () => {
    applyFreeFormCss(load());
    vi.spyOn(host, "freeFormCssLoad").mockRejectedValue(new Error("unavailable"));
    vi.spyOn(console, "error").mockImplementation(() => {});
    await loadFreeFormCss(true);
    expect(appliedText()).toBe("");
  });
});
