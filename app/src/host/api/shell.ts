// Native dialogs, assets, events, metrics and window zoom.

import { Channel, invoke } from "@tauri-apps/api/core";
import { ask, message, open } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import { read, adopt, generation, setEventChannel } from "../transport";
import type { AppliedWindowMaterial, Metrics, ThemeLoad, VaultEnvelope, VaultEvent } from "../types";

export const shellApi = {
  async pickFolder(title = "Open folder"): Promise<string | null> {
    const picked = await open({ directory: true, multiple: false, title });
    return typeof picked === "string" ? picked : null;
  },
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
  async pickFile(title: string, extensions: string[]): Promise<string | null> {
    const picked = await open({ multiple: false, title, filters: [{ name: title, extensions }] });
    return typeof picked === "string" ? picked : null;
  },
  /** One zoom step; the host applies it and keeps it in workspace state (D31). */
  windowZoom: (change: import("../types").ZoomChange) => invoke<number>("window_zoom", { change }),
  themeActive: () => read<ThemeLoad>("theme_active"),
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
