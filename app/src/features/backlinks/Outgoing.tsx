// The notes the open note links to, with the ones that don't exist yet marked (REQ-VUE-30).

import { createMemo, For, Show } from "solid-js";
import { host, type OutgoingLink } from "../../host";
import { followLink, isRelativeLink, openNote, state } from "../../state/vault";
import { openConstructorCreation } from "../constructors/actions";
import { NewNoteIcon } from "../icons";
import { PanelNotice } from "../states/PanelNotice";
import { folderName } from "../views/viewField";
import { linksOf } from "./linksOf";
import "./backlinks.css";

const noteName = (path: string) => path.split("/").pop()!.replace(/\.md$/i, "");
/** Not known to be missing: a `./` link is not resolved, so it is not marked as uncreated. */
const uncreated = (link: OutgoingLink) => link.missing && !isRelativeLink(link.path);

/** A missing note is offered for creation; opening it first finds one made since. */
function open(link: OutgoingLink) {
  if (!link.missing) return void openNote(link.path);
  const create = () => openConstructorCreation({ schemaHints: [], title: noteName(link.path), plainNotePath: link.path });
  void followLink(link.path, state.readOnly ? undefined : create);
}

export function Outgoing(props: { path: string }) {
  const { read, refetch } = linksOf(() => props.path, (path) => host.linkOutgoing(path));
  // One row for each note, however often it is linked.
  const notes = createMemo(() => {
    const found = new Map<string, OutgoingLink>();
    for (const link of read()?.found ?? []) {
      const key = link.path.toLowerCase();
      if (!found.has(key)) found.set(key, link);
    }
    return [...found.values()];
  });

  return (
    <section class="outgoing" aria-label="Links to">
      <h2 class="backlinks-title">
        <Show when={notes().length} fallback={read()?.problem ? "Links to" : read() ? "Links to no notes" : "Loading links…"}>
          Links to {notes().length} {notes().length === 1 ? "note" : "notes"}
        </Show>
      </h2>
      <Show when={read()?.problem}>
        {(problem) => <PanelNotice kind="error" text={problem()} retry={() => void refetch()} />}
      </Show>
      <ul class="outgoing-list">
        <For each={notes()}>
          {(link) => (
            <li>
              <button
                type="button"
                class="outgoing-link"
                data-missing={uncreated(link) ? "" : undefined}
                aria-label={uncreated(link) ? `${noteName(link.path)}, not created yet` : undefined}
                data-tip={uncreated(link) ? "Not created yet" : undefined}
                title={link.missing ? undefined : link.path}
                onClick={() => open(link)}
              >
                <span class="outgoing-name">{noteName(link.path)}</span>
                <Show when={!isRelativeLink(link.path) && folderName(link.path)}>{(folder) => <span class="outgoing-folder">{folder()}</span>}</Show>
                <Show when={uncreated(link)}><NewNoteIcon aria-hidden="true" /></Show>
              </button>
            </li>
          )}
        </For>
      </ul>
    </section>
  );
}
