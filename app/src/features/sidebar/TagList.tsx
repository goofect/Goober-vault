import { createResource, For, Show } from "solid-js";
import { errorText, host, type TagCount } from "../../host";
import { runSearch, state } from "../../state/vault";
import { TagIcon } from "../icons";

export function TagList() {
  const [tags] = createResource(
    () => state.indexVersion + (state.info ? 1 : 0),
    () => host.tagList().catch((error: unknown) => `Could not load: ${errorText(error)}`),
    // A string says why the list could not be read.
    { initialValue: null as TagCount[] | string | null },
  );
  const list = () => (typeof tags.latest === "string" ? undefined : tags.latest);
  return (
    <div class="tag-list" role="group" aria-label="Tags">
      <Show when={list()?.length} fallback={<Show when={tags.latest}><p class="empty" role="status">{list() ? "No tags in this folder." : String(tags.latest)}</p></Show>}>
        <For each={list()}>
          {(t) => (
            <button class="tag-row" title={`#${t.name} (${t.notes})`} style={{ "--depth": String(t.name.split("/").length - 1) }} onClick={() => void runSearch(`#${t.name}`)}>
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
