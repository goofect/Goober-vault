import { createRoot } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("../commands/CatalogStatus", () => ({ CatalogStatus: () => null }));
const stylesheet = vi.hoisted(() => ({ loadFreeFormCss: vi.fn(async () => true) }));
vi.mock("../theme/freeFormCss", () => stylesheet);

import { host, type LayoutDocument } from "../../host";
import { setState, state } from "../../state/vault";
import { followLayoutTheme } from "../theme/layoutTheme";
import { toggleNoteBar } from "./layoutSetting";

const layout = (id: string, extra: Partial<LayoutDocument["spec"]> = {}): LayoutDocument => ({
  spec: { format: 2, id, name: null, root: { node_type: "tabs", id: `${id}-tabs`, panels: [] }, docks: [], ...extra },
  hash: id,
  read_only: false,
  diagnostics: [],
  raw: {},
});

const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(() => {
  vi.restoreAllMocks();
  setState({ vaultKey: "vault", readOnly: false, activeLayoutId: null, layoutRegistry: { layouts: [layout("plain"), layout("quiet", { theme: "quiet" })], diagnostics: [] } });
});

describe("a layout as a whole design", () => {
  it("draws with the theme the layout names, and gives the choice back after", async () => {
    const themeActive = vi.spyOn(host, "themeActive").mockResolvedValue({ theme_id: null, css_variables: {}, diagnostics: [] });
    const dispose = createRoot((dispose) => { followLayoutTheme(); return dispose; });
    setState("activeLayoutId", "quiet");
    await tick();
    expect(themeActive).toHaveBeenLastCalledWith("quiet");
    // The theme's own stylesheet is read again, after the host has the layout's theme.
    await vi.waitFor(() => expect(stylesheet.loadFreeFormCss).toHaveBeenCalledTimes(1));
    setState("activeLayoutId", "plain");
    await tick();
    expect(themeActive).toHaveBeenLastCalledWith(null);
    expect(themeActive).toHaveBeenCalledTimes(2);
    dispose();
  });

  it("writes a layout file that hides the note bar when the built-in layout is in use", async () => {
    const save = vi.spyOn(host, "layoutSaveText").mockImplementation(async (request) => layout(request.id, { note_bar_hidden: true }));
    await toggleNoteBar();
    expect(JSON.parse(save.mock.calls[0]![0].raw_json)).toMatchObject({ note_bar: "hidden", docks: { left: expect.anything() } });
    expect(state.activeLayoutId).toBe("layout-3");
  });

  it("shows the bar again in a layout that hid it", async () => {
    setState("layoutRegistry", { layouts: [layout("quiet", { note_bar_hidden: true })], diagnostics: [] });
    setState("activeLayoutId", "quiet");
    vi.spyOn(host, "layoutReadText").mockResolvedValue({ text: "{}", hash: "h" });
    const edit = vi.spyOn(host, "layoutMakerEdit").mockResolvedValue({ changed: true, document: layout("quiet") } as never);
    await toggleNoteBar();
    expect(edit.mock.calls[0]![0].edit).toEqual({ op: "set_note_bar", hidden: false });
  });

});
