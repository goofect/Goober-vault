import { createResource, For, Show } from "solid-js";
import { host, type Backlink } from "../../host";
import { openNote, state } from "../../state/vault";

/** Notes that link here, under the note's text. Read again whenever the index changes. */
export function Backlinks(props: { path: string }) {
  const [links] = createResource(
    () => [props.path, state.indexVersion] as const,
    ([path]) => host.linkBacklinks(path).catch(() => [] as Backlink[]),
  );
  const bySource = () => {
    const groups = new Map<string, Backlink[]>();
    for (const l of links() ?? []) {
      if (l.source_path === props.path) continue; // links to itself are not backlinks
      groups.set(l.source_path, [...(groups.get(l.source_path) ?? []), l]);
    }
    return [...groups.entries()];
  };
  return (
    <section class="backlinks" aria-label="Linked from">
      <h2 class="backlinks-title">
        <Show when={bySource().length} fallback="No notes link here">
          Linked from {bySource().length} {bySource().length === 1 ? "note" : "notes"}
        </Show>
      </h2>
      <For each={bySource()}>
        {([source, list]) => (
          <button class="backlink" onClick={() => void openNote(source, list[0].line)}>
            <span class="backlink-path">{source.replace(/\.md$/i, "")}</span>
            <span class="backlink-lines">
              {list.length === 1 ? `line ${list[0].line}` : `lines ${list.map((l) => l.line).join(", ")}`}
            </span>
          </button>
        )}
      </For>
    </section>
  );
}
