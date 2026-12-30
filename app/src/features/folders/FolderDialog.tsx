// Which other folders show a note, and which of its pages each one opens (REQ-WRK-61).
// Every tick is saved at once; the note's file stays where it is and is not written.

import { createMemo, createResource, createSignal, For, onMount, Show } from "solid-js";
import { errorText } from "../../host";
import { pagesApi } from "../../host/api/pages";
import { setState, state } from "../../state/vault";
import { adoptFolders, closeFolderDialog, foldersOf } from "./noteFolders";
import "./folders.css";

const name = (path: string) => path.slice(path.lastIndexOf("/") + 1).replace(/\.md$/i, "");
const parent = (path: string) => path.split("/").slice(0, -1).join("/");
const label = (folder: string) => folder || "Top of the folder";

export function FolderDialog(props: { path: string }) {
  let dialog!: HTMLDialogElement;
  const [filter, setFilter] = createSignal("");
  const [problem, setProblem] = createSignal("");
  const [saving, setSaving] = createSignal(false);
  const [pages] = createResource(
    () => props.path,
    (path) => pagesApi.notePages(path).catch((error) => {
      setProblem(errorText(error));
      return [] as string[];
    }),
  );

  onMount(() => dialog.showModal());

  const home = () => parent(props.path);
  const listed = () => foldersOf(props.path);
  const all = createMemo(() => ["", ...state.entries.filter((entry) => entry.kind === "folder").map((entry) => entry.path)]);
  /** Every folder but the note's own, and any it is listed in that is no longer there. */
  const folders = createMemo(() => {
    const there = new Set(all());
    const gone = Object.keys(listed()).filter((folder) => !there.has(folder));
    const wanted = filter().trim().toLowerCase();
    return [...all(), ...gone]
      .filter((folder) => folder !== home())
      .filter((folder) => !wanted || label(folder).toLowerCase().includes(wanted))
      .map((folder) => ({ folder, gone: !there.has(folder) }));
  });

  async function set(folder: string, chosen: string[] | null) {
    setSaving(true);
    setProblem("");
    try {
      adoptFolders(await pagesApi.noteFolderSet(props.path, folder, chosen));
    } catch (error) {
      setProblem(errorText(error));
    } finally {
      setSaving(false);
    }
  }

  /** The note's pages, then any this folder names that the note no longer has. */
  const choices = (folder: string) => {
    const there = pages() ?? [];
    return [...there, ...(listed()[folder] ?? []).filter((page) => !there.includes(page))];
  };

  const toggle = (folder: string, page: string, on: boolean) => {
    const now = listed()[folder] ?? [];
    void set(folder, on ? [...now, page] : now.filter((other) => other !== page));
  };

  return (
    <dialog ref={dialog} class="folder-dialog" data-dialog="folders" data-layer="overlay" aria-labelledby="folder-dialog-title" onClose={() => { closeFolderDialog(); if (problem()) setState("notice", problem()); }}>
      <h2 id="folder-dialog-title">Show “{name(props.path)}” in other folders</h2>
      <p class="folder-dialog-help">
        The note stays in {home() || "the top folder"}. A ticked folder lists it too. Tick pages to open only those from that folder.
      </p>
      <input
        class="folder-dialog-filter"
        type="search"
        aria-label="Find a folder"
        placeholder="Find a folder"
        value={filter()}
        onInput={(event) => setFilter(event.currentTarget.value)}
      />
      <ul class="folder-dialog-list">
        <For each={folders()} fallback={<li class="empty">No other folder to show it in.</li>}>
          {(row) => (
            <li>
              <label>
                <input
                  type="checkbox"
                  checked={listed()[row.folder] !== undefined}
                  disabled={saving()}
                  onChange={(event) => void set(row.folder, event.currentTarget.checked ? [] : null)}
                />
                {label(row.folder)}
                <Show when={row.gone}> <span class="folder-dialog-gone">(folder not found)</span></Show>
              </label>
              <Show when={listed()[row.folder] !== undefined && !row.gone && choices(row.folder).length}>
                <fieldset class="folder-dialog-pages">
                  <legend>Pages it opens{listed()[row.folder]?.length ? "" : " (all)"}</legend>
                  <For each={choices(row.folder)}>
                    {(page) => (
                      <label>
                        <input
                          type="checkbox"
                          checked={listed()[row.folder]?.includes(page) ?? false}
                          disabled={saving()}
                          onChange={(event) => toggle(row.folder, page, event.currentTarget.checked)}
                        />
                        {page}
                        <Show when={pages() && !pages()!.includes(page)}> <span class="folder-dialog-gone">(no such page now)</span></Show>
                      </label>
                    )}
                  </For>
                </fieldset>
              </Show>
            </li>
          )}
        </For>
      </ul>
      <p class="folder-dialog-problem" role="alert">{problem()}</p>
      <div class="folder-dialog-actions">
        <button class="button" data-kind="primary" onClick={() => dialog.close()}>Done</button>
      </div>
    </dialog>
  );
}
