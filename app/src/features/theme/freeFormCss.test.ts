// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const host = vi.hoisted(() => ({ freeFormCssLoad: vi.fn(), freeFormCssSetEnabled: vi.fn(), freeFormCssReady: vi.fn(async () => {}) }));
const lineHeightsMove = vi.hoisted(() => vi.fn(() => false));
vi.mock("../../host", async (original) => ({ ...(await original<typeof import("../../host")>()), host }));
vi.mock("../workspace/Workspace", () => ({ lineHeightsMove }));

import type { FreeFormCssLoad } from "../../host";
import { setState, state } from "../../state/vault";
import { loadFreeFormCss, setFreeFormCssEnabled } from "./freeFormCss";

class FakeSheet {
  text = "";
  replaceSync(text: string) {
    this.text = text;
  }
}

const version = (hash: string, patch: Partial<FreeFormCssLoad> = {}): FreeFormCssLoad => ({
  enabled: true,
  safe_start: false,
  css: `.${hash} {}`,
  theme_css: "",
  hash,
  keep_previous: false,
  ...patch,
});
const off = version("", { enabled: false, css: "" });
const shown = () => (document.adoptedStyleSheets as unknown as FakeSheet[]).map((sheet) => sheet.text);

beforeEach(async () => {
  vi.stubGlobal("CSSStyleSheet", FakeSheet);
  Object.defineProperty(document, "adoptedStyleSheets", { value: [], writable: true, configurable: true });
  document.body.innerHTML = '<div class="workspace-shell"></div><dialog data-part="palette"></dialog>';
  host.freeFormCssLoad.mockResolvedValue(off);
  await loadFreeFormCss(true);
  vi.clearAllMocks();
  setState("notice", null);
});

afterEach(() => {
  vi.unstubAllGlobals();
  document.body.replaceChildren();
});

describe("the vault's own stylesheet", () => {
  it("goes into the last layer, and a new version replaces it", async () => {
    host.freeFormCssLoad.mockResolvedValueOnce(version("alpha")).mockResolvedValueOnce(version("beta"));
    await loadFreeFormCss();
    expect(shown()).toEqual(["@layer theme-css {\n\n}\n@layer user-override {\n.alpha {}\n}"]);
    await loadFreeFormCss();
    expect(shown()).toEqual(["@layer theme-css {\n\n}\n@layer user-override {\n.beta {}\n}"]);
  });

  it("applies nothing with the switch off", async () => {
    host.freeFormCssLoad.mockResolvedValue({ ...version("alpha"), enabled: false });
    await loadFreeFormCss();
    expect(shown()).toEqual([]);
  });

  it("says that the workbench is up only once it is on screen", async () => {
    document.body.replaceChildren();
    host.freeFormCssLoad.mockResolvedValue(version("alpha"));
    await loadFreeFormCss();
    await new Promise((resolve) => setTimeout(resolve, 120));
    expect(host.freeFormCssReady).not.toHaveBeenCalled();
    document.body.innerHTML = '<div class="workspace-shell"></div><dialog data-part="palette"></dialog>';
    await vi.waitFor(() => expect(host.freeFormCssReady).toHaveBeenCalledWith("alpha", true));
  });

  it("takes back a version that moves lines, says so, and does not measure it twice", async () => {
    host.freeFormCssLoad.mockResolvedValueOnce(version("alpha")).mockResolvedValue(version("beta"));
    await loadFreeFormCss();
    lineHeightsMove.mockReturnValueOnce(true);
    await loadFreeFormCss();
    expect(shown()).toEqual(["@layer theme-css {\n\n}\n@layer user-override {\n.alpha {}\n}"]);
    expect(state.notice).toMatch(/not applied/);
    await vi.waitFor(() => expect(host.freeFormCssReady).toHaveBeenCalledWith("beta", false));
    await loadFreeFormCss();
    expect(lineHeightsMove).toHaveBeenCalledTimes(2);
  });

  it("keeps what is applied when the new file is skipped or cannot be read", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    host.freeFormCssLoad.mockResolvedValueOnce(version("alpha"))
      .mockResolvedValueOnce(version("beta", { css: "", keep_previous: true }))
      .mockRejectedValueOnce(new Error("unavailable"));
    await loadFreeFormCss();
    await loadFreeFormCss();
    await loadFreeFormCss();
    expect(shown()).toHaveLength(1);
    expect(shown()[0]).toContain(".alpha");
  });

  it("starts another vault with nothing applied, and drops an answer that was overtaken", async () => {
    host.freeFormCssLoad.mockResolvedValueOnce(version("alpha"));
    await loadFreeFormCss();
    let answer!: (loaded: FreeFormCssLoad) => void;
    host.freeFormCssLoad.mockReturnValueOnce(new Promise((resolve) => { answer = resolve; })).mockResolvedValueOnce(off);
    const first = loadFreeFormCss(true);
    expect(shown()).toEqual([]);
    await loadFreeFormCss();
    answer(version("beta"));
    await first;
    expect(shown()).toEqual([]);
  });

  it("turns off here even when the switch cannot be written", async () => {
    host.freeFormCssLoad.mockResolvedValueOnce(version("alpha"));
    await loadFreeFormCss();
    host.freeFormCssSetEnabled.mockRejectedValueOnce({ code: "io", message: "The disk is full." });
    await expect(setFreeFormCssEnabled(false)).rejects.toMatchObject({ code: "io" });
    expect(shown()).toEqual([]);
  });

  it("says that a safe start leaves it out", async () => {
    host.freeFormCssLoad.mockResolvedValueOnce({ ...off, safe_start: true });
    await loadFreeFormCss(true);
    expect(shown()).toEqual([]);
    expect(state.notice).toMatch(/Safe start/);
  });
});
