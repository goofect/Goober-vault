import { render } from "solid-js/web";
import { App } from "./App";
import { installKeys } from "./commands";
import { host } from "./host";
import { handleCatalogEvent, loadCatalog, resetCatalog } from "./features/catalog";
import { dispatchToEditors, flushEditors, loadDrafts } from "./features/editor";
import { loadSplitCheck } from "./features/editor/splitCheck";
import { loadActiveTheme } from "./features/theme/apply";
import { loadFreeFormCss } from "./features/theme/freeFormCss";
import { setVaultLifecycle } from "./state/lifecycle";
import { handleVaultEvent, reopenLastFolder, state } from "./state/vault";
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
      loadFreeFormCss(true),
    ]);
  },
});

installKeys();
// The device switch lives outside the vault, so no vault event reports a change made by
// `notes css`; looking again when the window regains focus picks it up.
window.addEventListener("focus", () => {
  if (state.info) void loadFreeFormCss();
});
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
