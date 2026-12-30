// What is in the folder's trash, each with a way back (REQ-STO-30): a panel a layout can hold, and
// the sheet that "Show trash" opens when the layout holds none.

import { createEffect, createSignal, For, on, onCleanup, Show } from "solid-js";
import { errorText, host, type TrashEntry } from "../../host";
import { state } from "../../state/vault";
import { restore, trashChanges } from "../file-tree/actions";
import { FileIcon, FolderIcon, NoteIcon, UndoIcon } from "../icons";
import { IconButton } from "../icons/IconButton";
import { PanelNotice } from "../states/PanelNotice";
import { markPanelOnScreen } from "../workspace/panelsOnScreen";
import "./trash.css";

const ICONS = { folder: FolderIcon, note: NoteIcon, attachment: FileIcon };

const nameOf = (entry: TrashEntry) => (entry.from ?? entry.name).split("/").pop()!.replace(/\.md$/i, "");
const placeOf = ({ from }: TrashEntry) =>
  from === null ? "old place not known" : from.includes("/") ? `from ${from.slice(0, from.lastIndexOf("/"))}` : "from the top of the folder";
const when = (ms: number) => new Date(ms).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });

export default function TrashPanel() {
  const [entries, setEntries] = createSignal<TrashEntry[] | null>(null);
  const [error, setError] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  /** What the last restore came to, said here too: a sheet covers the status bar. */
  const [outcome, setOutcome] = createSignal("");
  let list: HTMLUListElement | undefined;
  let version = 0;
  let folder: string | null = null;
  markPanelOnScreen("trash");
  onCleanup(() => { version += 1; });

  async function load() {
    const current = ++version;
    try {
      const next = await host.trashList();
      if (current !== version) return;
      setEntries(next);
      setError("");
    } catch (cause) {
      if (current === version) setError(errorText(cause));
    }
  }

  createEffect(on(() => [state.vaultKey, state.info !== null, state.indexVersion, trashChanges()] as const, ([key, ready]) => {
    if (key !== folder) {
      folder = key;
      version += 1;
      setEntries(null);
      setOutcome("");
    }
    if (ready) void load();
  }));

  async function bringBack(entry: TrashEntry, at: number) {
    if (busy()) return;
    setBusy(true);
    await restore(entry.name, entry.from);
    setOutcome(state.error ?? state.notice ?? "");
    await load();
    setBusy(false);
    // The row is gone: the keyboard goes on from the one that took its place.
    const buttons = list?.querySelectorAll<HTMLButtonElement>("button");
    if (document.activeElement === document.body) buttons?.[Math.min(at, buttons.length - 1)]?.focus();
  }

  return (
    <section class="side-panel" data-side-panel="trash" aria-label="Trash">
      <Show when={state.info} fallback={<PanelNotice kind="empty" class="empty" text="No folder open." />}>
        <p class="trash-outcome" role="status">{outcome()}</p>
        <Show when={!error()} fallback={<PanelNotice kind="error" text={`The trash could not be read: ${error()}`} retry={() => void load()} />}>
          <Show when={entries()} fallback={<PanelNotice kind="loading" text="Reading the trash…" />}>
            {(shown) => (
              <Show when={shown().length} fallback={<PanelNotice kind="empty" class="empty" text="The trash is empty." />}>
                <ul class="trash-list" ref={list}>
                  <For each={shown()}>{(entry, at) => {
                    const Icon = ICONS[entry.kind];
                    return (
                      <li>
                        <Icon class="icon" aria-hidden="true" />
                        <span class="trash-name">{nameOf(entry)}</span>
                        <span class="trash-place">
                          {placeOf(entry)}{entry.trashed_ms === null ? "" : `, ${when(entry.trashed_ms)}`}
                        </span>
                        <Show when={!state.readOnly}>
                          <IconButton label={`Restore ${nameOf(entry)}`} icon={UndoIcon} disabled={busy()} press={() => void bringBack(entry, at())} />
                        </Show>
                      </li>
                    );
                  }}</For>
                </ul>
              </Show>
            )}
          </Show>
        </Show>
      </Show>
    </section>
  );
}
