import { render } from "solid-js/web";
import { App } from "./App";
import { installKeys } from "./commands";
import { errorText, host } from "./host";
import { handleCatalogEvent, loadCatalog, resetCatalog } from "./features/catalog";
import { dispatchToEditors, flushEditors, loadDrafts } from "./features/editor";
import { guardFileDrops } from "./features/editor/imageInsert";
import { loadSplitCheck } from "./features/editor/splitCheck";
import { loadActiveTheme } from "./features/theme/apply";
import { setVaultLifecycle } from "./state/lifecycle";
import { handleVaultEvent, reopenLastFolder, setState } from "./state/vault";
import { guardLinks } from "./linkGuard";
import "./styles/index.css";

// Switching folders: editors finish saving first; afterwards, text kept from conflicts in
// earlier sessions is loaded and listed under "Not saved"; what the catalog already knows
// (blocks to review, devices) is read too.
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
    ]);
  },
});

installKeys();
guardFileDrops(window);
// Links in note HTML never move the window; web and mail addresses open in the system's browser.
guardLinks(window, (url) => {
  void host.openExternal(url).catch((error) => setState("notice", `Could not open the link: ${errorText(error)}`));
});
// Window materials load apart from the startup bundle; most windows never show one.
void import("./features/theme/material").then((m) => m.watchWindowMaterial());
const root = document.getElementById("root")!;
void loadSplitCheck().then(() => render(() => <App />, root));

// Close the startup timer after the first frame is actually painted.
requestAnimationFrame(() =>
  requestAnimationFrame(() => {
    void host.uiReady();
    // Closing the window or quitting waits for saves; unsaved conflict text becomes a draft.
    void host.onCloseRequested(flushEditors).catch((error) => console.error("Could not register the close handler:", error));
    // Editors see each event first: they follow renames of the open note themselves.
    void host.subscribe((event) => {
      dispatchToEditors(event);
      handleCatalogEvent(event);
      void handleVaultEvent(event);
    })
      .then(() => reopenLastFolder())
      .catch((error) => console.error("Could not subscribe to vault events:", error));
  }),
);
