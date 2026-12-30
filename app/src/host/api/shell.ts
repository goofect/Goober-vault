// Native dialogs, assets, events, metrics and window zoom.

import { Channel, invoke } from "@tauri-apps/api/core";
import { ask, message } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import { read, adopt, generation, setEventChannel } from "../transport";
import type { AppliedWindowMaterial, FreeFormCssLoad, LookChange, LookTarget, Metrics, NoteLooks, ThemeDocument, ThemeList, ThemeLoad, VaultEnvelope, VaultEvent } from "../types";

export const shellApi = {
  async pickFolder(title = "Open folder"): Promise<string | null> {
    // Rust opens the dialog, so it knows which paths the person chose.
    return invoke<string | null>("pick_folder", { title });
  },
  /** Asks for a name and place, makes that folder, and returns its path. */
  createFolder: () => invoke<string | null>("create_folder"),
  /** Opens a web or mail address with the system's default app. The capability file
   *  refuses every other scheme. */
  openExternal: (url: string) => openUrl(url),
  /** A native yes/no question; true only when the person says yes. */
  askYesNo: (message: string, title: string) => ask(message, { title, kind: "warning" }),
  /** Asks whether a folder carrying a known vault ID is a copy or the same vault moved
   *  (D67). Null when the person cancels. */
  async askCopyOrMove(text: string): Promise<"copy" | "move" | null> {
    const copy = "It is a copy";
    const moved = "It moved here";
    const answer = await message(text, {
      title: "Same vault in two places",
      kind: "warning",
      buttons: { yes: copy, no: moved, cancel: "Cancel" },
    });
    if (answer === copy || answer === "Yes") return "copy";
    if (answer === moved || answer === "No") return "move";
    return null;
  },
  pickFile: (title: string, extensions: string[]) => invoke<string | null>("pick_file", { title, extensions }),
  /** One zoom step; the host applies it and keeps it in workspace state (D31). */
  windowZoom: (change: import("../types").ZoomChange) => invoke<number>("window_zoom", { change }),
  themeActive: (layoutTheme: string | null = null) => read<ThemeLoad>("theme_active", { layoutTheme }),
  themeList: () => read<ThemeList>("theme_list"),
  themeChoose: (id: string | null) => invoke<void>("theme_choose", { id, generation }),
  /** Names the layout or theme of this folder, for devices that have not chosen (REQ-WRK-58). */
  folderLayoutSet: (id: string) => invoke<void>("folder_layout_set", { id, generation }),
  folderThemeSet: (id: string) => invoke<void>("folder_theme_set", { id, generation }),
  /** A theme's content as its file writes it (REQ-WRK-55). */
  themeRead: (id: string) => read<ThemeDocument>("theme_read", { id }),
  themePreview: (document: ThemeDocument) => read<ThemeLoad>("theme_preview", { document }),
  themeSave: (before: ThemeDocument, after: ThemeDocument) => invoke<void>("theme_save", { before, after, generation }),
  backdropImport: (source: string) => invoke<string>("backdrop_import", { source, generation }),
  backdropRead: (name: string) => invoke<ArrayBuffer>("backdrop_read", { name }),
  themeCreate: (name: string, copyOf: string | null) => invoke<ThemeDocument>("theme_create", { name, copyOf, generation }),
  /** The vault's own stylesheet, filtered by the core, when this device's switch is on. */
  freeFormCssLoad: () => read<FreeFormCssLoad>("free_form_css_load"),
  freeFormCssSetEnabled: (enabled: boolean) =>
    invoke<FreeFormCssLoad>("free_form_css_set_enabled", { enabled, generation }),
  /** The workbench is up with this version, or did not keep it (`applied` false). */
  freeFormCssReady: (hash: string, applied: boolean) =>
    invoke<void>("free_form_css_ready", { hash, applied, generation }),
  /** Every look, and the notes that have one (REQ-WRK-30). */
  noteLooks: () => read<NoteLooks>("note_looks"),
  noteLookSet: (paths: string[], look: string | null) =>
    invoke<NoteLooks>("note_look_set", { paths, look, generation }),
  noteLookChange: (target: LookTarget, name: string, changes: LookChange[]) =>
    invoke<NoteLooks>("note_look_change", { target, name, changes, generation }),
  /** The font families installed on this device. */
  deviceFonts: () => invoke<string[]>("device_fonts"),
  /** The native material the window shows now, resolved again by the shell (D154). */
  windowMaterialRefresh: () => invoke<AppliedWindowMaterial>("window_material_refresh"),
  assetUrl: (path: string) => read<string>("asset_url", { path }),
  /** Vault events, only from the vault the screens show (see `generation`). */
  subscribe(onEvent: (e: VaultEvent) => void): Promise<void> {
    const eventChannel = setEventChannel(new Channel<VaultEnvelope>());
    eventChannel.onmessage = (envelope) => {
      if (envelope.generation < generation) return;
      adopt(envelope.generation);
      onEvent(envelope.event);
    };
    return invoke<void>("vault_subscribe", { onEvent: eventChannel });
  },
  uiReady: () => invoke<number>("ui_ready"),
  metrics: () => invoke<Metrics>("metrics"),
};
