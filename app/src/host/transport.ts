// The transport under the Host API client: Tauri `invoke`, the vault generation that
// stale answers are checked against, and small helpers every feature API shares. Only
// the files in `host/` import this.

import { Channel, invoke } from "@tauri-apps/api/core";
import type { HostError, VaultEnvelope } from "./types";

export const CLOSE_FLUSH_TIMEOUT_MS = 15_000;
export const CLOSE_REQUESTED_EVENT = "host://close-requested";

// Retain the channel for the lifetime of the renderer while Rust holds its callback.
let eventChannel: Channel<VaultEnvelope> | undefined;

/** Keeps the vault event channel alive and returns it. */
export function setEventChannel(channel: Channel<VaultEnvelope>): Channel<VaultEnvelope> {
  eventChannel = channel;
  return eventChannel;
}

/** The generation of the vault the screens show. Each `vault_open` makes a higher one;
 *  events and read results from an older one are dropped. Exported as a live binding:
 *  importers always read the current value, and only `adopt` changes it. */
export let generation = 0;

export function adopt(g: number) {
  if (g > generation) generation = g;
}

const vaultChanged = (): HostError => ({ code: "vault_changed", message: "Another folder was opened meanwhile." });

export function localToday(): string {
  const date = new Date();
  const year = date.getFullYear().toString().padStart(4, "0");
  const month = (date.getMonth() + 1).toString().padStart(2, "0");
  const day = date.getDate().toString().padStart(2, "0");
  return `${year}-${month}-${day}`;
}

/** A read of the open vault. If another folder opens before the answer arrives, the
 *  answer is about the old vault and is refused with `vault_changed`. Writes are not
 *  wrapped: they go to the vault they were sent to, and their outcome is still true. */
export async function read<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  const asked = generation;
  const result = await invoke<T>(command, args);
  if (generation !== asked) throw vaultChanged();
  return result;
}
