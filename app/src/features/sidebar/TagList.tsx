import { createResource, For, Show } from "solid-js";
import { errorText, host, type TagCount } from "../../host";
import { runSearch, state } from "../../state/vault";
import { TagIcon } from "../icons";
import { PanelNotice } from "../states/PanelNotice";

export function TagList() {
  const [tags, { refetch }] = createResource(
    () => state.indexVersion + (state.info ? 1 : 0),
    () => host.tagList().catch((error: unknown) => `Could not load: ${errorText(error)}`),
    // A string says why the list could not be read.
    { initialValue: null as TagCount[] | string | null },
  );
  const list = () => (typeof tags.latest === "string" ? undefined : tags.latest);
  // A nested tag gets a row for each parent, with no count when no note is tagged with it.
  const rows = () => {
    const found = new Map<string, number | null>();
    for (const tag of list() ?? []) {
      const parts = tag.name.split("/");
      for (let depth = 1; depth < parts.length; depth++) {
        const parent = parts.slice(0, depth).join("/");
        if (!found.has(parent)) found.set(parent, null);
      }
      found.set(tag.name, tag.notes);
    }
    return [...found].map(([name, notes]) => ({ name, notes }));
  };
  return (
    <div class="tag-list" role="group" aria-label="Tags">
      <Show when={list()?.length} fallback={
        <Show when={tags.latest}>
          <Show when={list()} fallback={<PanelNotice kind="error" class="empty" text={String(tags.latest)} retry={() => void refetch()} />}>
            <PanelNotice kind="empty" class="empty" text="No tags in this folder." />
          </Show>
        </Show>
      }>
        <For each={rows()}>
          {(t) => (
            <button class="tag-row" title={t.notes === null ? `#${t.name}` : `#${t.name} (${t.notes})`} style={{ "--depth": String(t.name.split("/").length - 1) }} onClick={() => void runSearch(`#${t.name}`)}>
              <TagIcon aria-hidden="true" />
              <span class="tag-name">{t.name.split("/").pop()}</span>
              <span class="tag-count">{t.notes}</span>
            </button>
          )}
        </For>
      </Show>
    </div>
  );
}
