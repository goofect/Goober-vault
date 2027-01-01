// First, so its @layer line sets the order before any part's own style sheet can.
import "./styles/index.css";
import { render } from "solid-js/web";
import { App } from "./App";
import { installKeys, keyLabelsForCommand, runCommand } from "./commands";
import { keyLabel } from "./features/file-tree/ContextMenu";
import { errorText, host } from "./host";
import { handleCatalogEvent, loadCatalog, resetCatalog } from "./features/catalog";
import { dispatchToEditors, flushEditors, loadDrafts, useActiveVault } from "./features/editor/registry";
import { guardFileDrops } from "./features/editor/imageInsert";
import { loadSplitCheck } from "./features/editor/splitCheck";
import { loadActiveTheme } from "./features/theme/apply";
import { refreshThemes } from "./features/theme/themeChoice";
import { refreshViews } from "./features/views/viewList";
import { handleLooksEvent, refreshLooks } from "./features/looks/looks";
import { handleFoldersEvent, refreshFolders } from "./features/folders/noteFolders";
import { restoreAppearance } from "./state/appearance";
import { applyGuards } from "./state/guards";
import { applyIconNames } from "./state/iconNames";
import { setVaultLifecycle } from "./state/lifecycle";
import { handleVaultEvent, reopenLastFolder, setState, state } from "./state/vault";

// Switching folders: editors finish saving first; afterwards, text kept from conflicts in
// earlier sessions is loaded and listed under "Not saved"; what the catalog already knows
// (blocks to review, devices) is read too.
useActiveVault(() => state.vaultKey);
setVaultLifecycle({
  beforeSwitch: async () => {
    await flushEditors();
    resetCatalog();
  },
  opened: async (root) => {
    await Promise.all([
      loadDrafts(root),
      loadCatalog(),
      loadActiveTheme(true),
      refreshThemes(),
      refreshViews(),
      refreshLooks(true),
      refreshFolders(true),
      import("./features/theme/freeFormCss").then((css) => css.loadFreeFormCss(true)),
    ]);
  },
});

installKeys();
if (/mac/i.test(navigator.platform)) {
  void import("./features/commands/menuBar")
    .then(({ installMenuBar }) => installMenuBar(runCommand))
    .catch((error) => console.error("Could not add the menu bar's commands:", error));
}
restoreAppearance();
applyGuards();
applyIconNames();
guardFileDrops(window);
// Tooltips load apart from the startup bundle: nothing is pointed at before the first paint.
void import("./features/icons/tooltip").then(({ installTooltips }) =>
  installTooltips((command) => keyLabelsForCommand(command).map(keyLabel).join(" · ")),
);
// `notes css` changes the switch outside the vault, where no vault event reports it.
window.addEventListener("focus", () => {
  if (state.info) void import("./features/theme/freeFormCss").then((css) => css.loadFreeFormCss());
});
// Window materials load apart from the startup bundle; most windows never show one.
void import("./features/theme/material").then((m) => m.watchWindowMaterial());
const root = document.getElementById("root")!;
// Links in note HTML never move the window; web and mail addresses open in the system's browser.
// The guard loads apart from the startup bundle, and is in place before anything is drawn.
const links = import("./linkGuard").then(({ guardLinks }) =>
  guardLinks(window, (url) => {
    void host.openExternal(url).catch((error) => setState("notice", `Could not open the link: ${errorText(error)}`));
  }),
);
void Promise.all([loadSplitCheck(), links]).then(() => render(() => <App />, root));

// Close the startup timer after the first frame is actually painted.
requestAnimationFrame(() =>
  requestAnimationFrame(() => {
    void host.uiReady();
    // Closing the window or quitting waits for saves; unsaved conflict text becomes a draft.
    void host.onCloseRequested(() => flushEditors().catch((error: unknown) => {
      // The window stays open, so say why.
      setState({ notice: null, error: `Not closed: editor saves did not finish. ${error}` });
      throw error;
    })).catch((error) => console.error("Could not register the close handler:", error));
    // Editors see each event first: they follow renames of the open note themselves.
    void host.subscribe((event) => {
      dispatchToEditors(event);
      handleCatalogEvent(event);
      handleLooksEvent(event);
      handleFoldersEvent(event);
      void handleVaultEvent(event);
    })
      .then(() => reopenLastFolder())
      .catch((error) => console.error("Could not subscribe to vault events:", error));
  }),
);
