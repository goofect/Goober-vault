// @vitest-environment jsdom
import { render } from "solid-js/web";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ThemeDocument, ThemeLoad } from "../../../host";

const hostMock = vi.hoisted(() => ({
  themeActive: vi.fn(),
  themeRead: vi.fn(),
  themePreview: vi.fn(),
  themeSave: vi.fn(),
  themeCreate: vi.fn(),
  themeList: vi.fn(),
  themeChoose: vi.fn(),
  deviceFonts: vi.fn(),
  freeFormCssLoad: vi.fn(),
}));
vi.mock("../../../host", async (importOriginal) => {
  const real = await importOriginal<typeof import("../../../host")>();
  return { ...real, host: { ...real.host, ...hostMock } };
});

import { loadActiveTheme } from "../apply";
import { openThemeEditor, themeEditorOpen } from "../editorOpen";
import { ThemeEditor } from "./ThemeEditor";
import { freeThemeName, joinAlpha, splitAlpha, valueOf, withOwnDark, withValue } from "./themeEdits";

const alpha: ThemeDocument = { id: "alpha", name: "Alpha", tokens: { "--radius": "4px", "--ink-primary": "#111111" }, dark: null };

/** A small stand-in for the core: one theme file that a save replaces whole, if unchanged. */
let file: ThemeDocument | null;
let root: HTMLDivElement;
let dispose: () => void;
const settle = () => new Promise((resolve) => setTimeout(resolve, 30));
const load = (): ThemeLoad => ({ theme_id: file?.id ?? null, css_variables: {}, diagnostics: [] });
const button = (label: string) => [...root.querySelectorAll("button")].find((each) =>
  each.textContent?.trim() === label || each.getAttribute("aria-label") === label)!;
async function press(label: string) {
  button(label).click();
  await settle();
}
async function type(label: string, value: string) {
  const field = root.querySelector<HTMLInputElement>(`input[aria-label="${label}"]`)!;
  field.value = value;
  field.dispatchEvent(new Event("change", { bubbles: true }));
  await settle();
}

beforeEach(async () => {
  vi.clearAllMocks();
  file = structuredClone(alpha);
  hostMock.themeActive.mockImplementation(async () => load());
  hostMock.themeRead.mockImplementation(async () => structuredClone(file));
  hostMock.themePreview.mockImplementation(async () => load());
  hostMock.themeSave.mockImplementation(async (before: ThemeDocument, after: ThemeDocument) => {
    if (JSON.stringify(before) !== JSON.stringify(file)) throw { message: "theme 'Alpha' changed since it was read" };
    file = structuredClone(after);
  });
  hostMock.themeCreate.mockImplementation(async (name: string) => (file = { id: "made", name, tokens: {}, dark: null }));
  hostMock.themeList.mockResolvedValue({ themes: [{ id: "alpha", name: "Alpha" }], chosen: null });
  hostMock.themeChoose.mockImplementation(async () => void loadActiveTheme());
  hostMock.deviceFonts.mockResolvedValue([]);
  hostMock.freeFormCssLoad.mockResolvedValue({ enabled: false, safe_start: false, css: "", hash: "", keep_previous: false });
  root = document.body.appendChild(document.createElement("div"));
  dispose = render(() => <ThemeEditor />, root);
  await settle();
});
afterEach(() => {
  dispose();
  root.remove();
});

describe("the theme editor", () => {
  it("leaves the keys of an input method to it", () => {
    openThemeEditor();
    const name = root.querySelector('input[aria-label="Name of the theme"]')!;
    name.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, isComposing: true }));
    expect(themeEditorOpen()).toBe(true);
    name.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(themeEditorOpen()).toBe(false);
  });

  it("saves each change to the theme drawn now, and takes it back", async () => {
    await press("Shapes and spacing");
    await press("Corners");
    await type("Corners, in px", "9");
    expect(file!.tokens["--radius"]).toBe("9px");

    await press("Undo");
    expect(file!.tokens["--radius"]).toBe("4px");
    await press("Redo");
    expect(file!.tokens["--radius"]).toBe("9px");

    await press("Reset");
    expect(file!.tokens).not.toHaveProperty("--radius");
  });

  it("sets a color through the picker and a choice through its button", async () => {
    await press("Text");
    await type("Text, as a code", "#335577");
    expect(file!.tokens["--ink-primary"]).toBe("#335577");

    await press("Shapes and spacing");
    await press("Heading letters");
    await press("uppercase");
    expect(file!.tokens["--heading-case"]).toBe("uppercase");
    await press("uppercase");
    expect(file!.tokens).not.toHaveProperty("--heading-case");
  });

  it("sets how one part of the window looks", async () => {
    await press("Parts of the window");
    await press("Tabs");
    await press("Weight");
    await press("600");
    expect(file!.tokens["--tab-weight"]).toBe("600");
    await press("Status bar");
    await press("Text color");
    await type("Text color, as a code", "#335577");
    expect(file!.tokens["--bar-ink"]).toBe("#335577");
  });

  it("does not overwrite a file that changed, and shows what it holds now", async () => {
    await press("Shapes and spacing");
    await press("Corners");
    file = { ...alpha, tokens: { "--radius": "20px" } };
    await type("Corners, in px", "9");

    expect(file.tokens["--radius"]).toBe("20px");
    expect(root.querySelector('[role="alert"]')!.textContent).toContain("changed since it was read");
    expect(root.querySelector<HTMLInputElement>('input[aria-label="Corners, in px"]')!.value).toBe("20");
    expect(button("Undo").getAttribute("aria-disabled")).toBe("true");
  });

  it("offers to make a theme where there is none", async () => {
    file = null;
    await loadActiveTheme();
    await settle();
    expect(root.textContent).toContain("plain look");

    await press("New theme");
    expect(hostMock.themeCreate).toHaveBeenCalledWith("New theme", null);
    expect(hostMock.themeChoose).toHaveBeenCalledWith("made");
    expect(root.querySelector<HTMLInputElement>('input[aria-label="Name of the theme"]')!.value).toBe("New theme");
  });
});

describe("theme edits", () => {
  it("writes a color to the appearance shown once dark has its own", () => {
    const own = withOwnDark(alpha, true);
    expect(own.dark).toEqual({ "--ink-primary": "#111111" });

    const changed = withValue(own, "--ink-primary", "#eeeeee", true);
    expect(valueOf(changed, "--ink-primary", false)).toBe("#111111");
    expect(valueOf(changed, "--ink-primary", true)).toBe("#eeeeee");
    // A shape is one for both.
    expect(withValue(changed, "--radius", "8px", true).tokens["--radius"]).toBe("8px");
    expect(withOwnDark(changed, false).dark).toBeNull();
  });

  it("keeps a see-through color's opacity, and gives a new theme a free name", () => {
    expect(splitAlpha("#33445580")).toEqual({ color: "#334455", alpha: 50 });
    expect(joinAlpha("#334455", 50)).toBe("#33445580");
    expect(joinAlpha("#334455", 100)).toBe("#334455");
    expect(freeThemeName("New theme", ["New theme", "New theme 2"])).toBe("New theme 3");
  });
});
