// Unsaved drafts and the close handshake.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { CLOSE_FLUSH_TIMEOUT_MS, CLOSE_REQUESTED_EVENT } from "../transport";
import type { CloseRequest } from "../types";

export const draftsApi = {
  draftPut: (path: string, text: string) => invoke<void>("draft_put", { path, text }),
  draftList: () => invoke<string[]>("draft_list"),
  draftRead: (path: string) => invoke<string | null>("draft_read", { path }),
  draftDelete: (path: string) => invoke<void>("draft_delete", { path }),
  /**
   * Registers the UI's bounded save flush for native window-close and app-quit requests.
   * A thrown handler or one that takes more than 15 seconds cancels that close request.
   */
  async onCloseRequested(handler: () => Promise<void>): Promise<() => void> {
    let work: Promise<boolean> | null = null;
    const flush = (): Promise<boolean> => {
      if (!work) {
        const current = Promise.resolve()
          .then(handler)
          .then(() => true, (error: unknown) => {
            console.error("Close was canceled because editor saves did not finish:", error);
            return false;
          });
        work = current.finally(() => { work = null; });
      }

      const current = work!;
      let timer: ReturnType<typeof setTimeout> | undefined;
      const timeout = new Promise<boolean>((resolve) => {
        timer = setTimeout(() => resolve(false), CLOSE_FLUSH_TIMEOUT_MS);
      });
      return Promise.race([current, timeout]).finally(() => {
        if (timer !== undefined) clearTimeout(timer);
      });
    };

    const unlisten = await listen<CloseRequest>(CLOSE_REQUESTED_EVENT, async ({ payload }) => {
      const allow = await flush();
      try {
        await invoke<void>("close_request_complete", { requestId: payload.requestId, allow });
      } catch (error) {
        console.error("Could not finish the close request:", error);
      }
    });

    try {
      await invoke<void>("close_handler_ready", { ready: true });
    } catch (error) {
      unlisten();
      throw error;
    }

    let disposed = false;
    return () => {
      if (disposed) return;
      disposed = true;
      unlisten();
      void invoke<void>("close_handler_ready", { ready: false }).catch((error: unknown) => {
        console.error("Could not unregister the close handler:", error);
      });
    };
  },
};
