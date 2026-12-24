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

  it("says when the layout's own theme stands before the choice", async () => {
    vi.spyOn(host, "themeChoose").mockResolvedValue();
    setState({
      activeLayoutId: "main",
      layoutRegistry: { layouts: [{ spec: { format: 2, id: "main", name: null, theme: "alpha", root: { node_type: "tabs", id: "tabs", panels: [] }, docks: [] }, hash: "1", read_only: false, diagnostics: [], raw: {} }], diagnostics: [] },
    });
    run("theme.use.beta");
    await vi.waitFor(() => expect(state.notice).toContain("own theme"));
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
