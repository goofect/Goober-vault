import { beforeEach, describe, expect, it, vi } from "vitest";

import { commandsForCurrentWorkspace, unknownCommandDiagnostics } from "../../commands";
import { host } from "../../host";
import { setState, state } from "../../state/vault";
import { loadActiveTheme } from "./apply";
import { refreshThemes } from "./themeChoice";

const themes = [{ id: "alpha", name: "Alpha" }, { id: "beta", name: "Beta" }];
const ids = () => commandsForCurrentWorkspace().map((command) => command.id).filter((id) => id.startsWith("theme."));
const run = (id: string) => commandsForCurrentWorkspace().find((command) => command.id === id)!.run();
const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(async () => {
  vi.restoreAllMocks();
  vi.spyOn(host, "themeActive").mockResolvedValue({ theme_id: null, css_variables: {}, diagnostics: [] });
  vi.spyOn(host, "freeFormCssLoad").mockResolvedValue({ enabled: false, safe_start: false, css: "", theme_css: "", hash: "", keep_previous: false });
  vi.spyOn(host, "themeList").mockResolvedValue({ themes, chosen: null });
  setState({ activeLayoutId: null, layoutRegistry: null, keymapFile: null, notice: null });
  await refreshThemes();
});

describe("choosing a theme", () => {
  it("offers each theme as a command and keeps what is picked", async () => {
    const choose = vi.spyOn(host, "themeChoose").mockResolvedValue();
    expect(ids()).toEqual(["theme.use.alpha", "theme.use.beta"]);

    vi.spyOn(host, "themeList").mockResolvedValue({ themes, chosen: "beta" });
    run("theme.use.beta");
    await tick();
    expect(choose).toHaveBeenCalledWith("beta");
    // A choice can be given back once there is one.
    expect(ids()).toEqual(["theme.use.alpha", "theme.use.beta", "theme.use_vault"]);
    run("theme.use_vault");
    await tick();
    expect(choose).toHaveBeenLastCalledWith(null);
  });

  it("changes the theme of a layout that names one", async () => {
    const choose = vi.spyOn(host, "themeChoose").mockResolvedValue();
    const spec = { format: 2, id: "main", name: null, theme: "alpha", root: { node_type: "tabs" as const, id: "tabs", panels: [] }, docks: [] };
    const document = { spec, hash: "1", read_only: false, diagnostics: [], raw: {} };
    vi.spyOn(host, "layoutReadText").mockResolvedValue({ text: "{}", hash: "1" });
    const edit = vi.spyOn(host, "layoutMakerEdit").mockResolvedValue({
      document: { ...document, spec: { ...spec, theme: "beta" }, hash: "2" }, text: "{}", previous_text: "{}", changed: true, reapplied: false,
    });
    setState({ vaultKey: "vault", readOnly: false, activeLayoutId: "main", layoutRegistry: { layouts: [document], diagnostics: [] } });

    run("theme.use.beta");

    await vi.waitFor(() => expect(state.layoutRegistry?.layouts[0].spec.theme).toBe("beta"));
    expect(edit).toHaveBeenCalledWith(expect.objectContaining({ id: "main", edit: { op: "set_theme", theme: "beta" } }));
    // The choice kept for layouts without a theme stays as it was.
    expect(choose).not.toHaveBeenCalled();
  });

  it("knows a key bound to a theme", () => {
    setState("keymapFile", { bindings: [{ chord: "Mod+1", command: "theme.use.alpha", when: null }] } as never);
    expect(unknownCommandDiagnostics()).toEqual([]);
  });
});

describe("naming the folder's own layout and theme", () => {
  const named = () => commandsForCurrentWorkspace().map((command) => command.id).filter((id) => id.endsWith(".folder_default"));

  it("offers what is in use, writes it, and offers nothing in a read-only folder", async () => {
    const layout = vi.spyOn(host, "folderLayoutSet").mockResolvedValue();
    const theme = vi.spyOn(host, "folderThemeSet").mockResolvedValue();
    expect(named()).toEqual([]);

    vi.spyOn(host, "themeActive").mockResolvedValue({ theme_id: "alpha", css_variables: {}, diagnostics: [] });
    vi.spyOn(host, "windowMaterialRefresh").mockResolvedValue("none");
    await loadActiveTheme();
    setState("activeLayoutId", "one");
    expect(named()).toEqual(["layout.folder_default", "theme.folder_default"]);
    run("layout.folder_default");
    run("theme.folder_default");
    await tick();
    expect(layout).toHaveBeenCalledWith("one");
    expect(theme).toHaveBeenCalledWith("alpha");
    expect(state.notice).toContain("theme");

    setState("readOnly", true);
    expect(named()).toEqual([]);
    setState("readOnly", false);
  });
});
