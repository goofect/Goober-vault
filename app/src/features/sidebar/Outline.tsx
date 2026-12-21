// The open note's headings. Choosing one opens the note at its line.

import { createResource, For, Match, Switch } from "solid-js";
import { host, type IndexedBlock } from "../../host";
import { openNote, setState, state } from "../../state/vault";

export interface OutlineHeading {
  line: number;
  depth: number;
  text: string;
}

/** A heading path is its headings joined by "#". A heading may itself contain "#", so the
 *  path is read against the headings above it rather than split. */
export function outlineHeadings(blocks: readonly Pick<IndexedBlock, "kind" | "line" | "heading_path">[]): OutlineHeading[] {
  const above: string[] = [];
  const headings: OutlineHeading[] = [];
  for (const block of blocks) {
    const path = block.heading_path;
    if (block.kind !== "heading" || path === null) continue;
    while (above.length && !path.startsWith(`${above.at(-1)}#`)) above.pop();
    const parent = above.at(-1);
    headings.push({ line: block.line, depth: above.length, text: parent === undefined ? path : path.slice(parent.length + 1) });
    above.push(path);
  }
  return headings;
}

function open(path: string, line: number) {
  // The editor scrolls when the line changes, so the same heading can be chosen again.
  setState("scrollToLine", null);
  void openNote(path, line);
}

export function Outline() {
  const [outline] = createResource(
    () => (state.current ? { path: state.current, version: state.indexVersion } : false),
    async ({ path }) => {
      try {
        return { path, headings: outlineHeadings((await host.noteBlocks(path)).blocks), problem: null };
      } catch (e) {
        return { path, headings: [], problem: (e as { message?: string }).message ?? "Could not read the headings." };
      }
    },
  );
  /** Only what was read for the note now open; a refresh of it keeps the list in place. */
  const shown = () => (outline.latest?.path === state.current ? outline.latest : undefined);
  return (
    <div class="outline-list" role="group" aria-label="Outline">
      <Switch>
        <Match when={!state.current}><p class="empty">No note open.</p></Match>
        <Match when={shown()?.problem}>{(problem) => <p class="empty">{problem()}</p>}</Match>
        <Match when={shown()?.headings.length === 0}><p class="empty">No headings in this note.</p></Match>
        <Match when={shown()}>
          {(found) => (
            <For each={found().headings}>
              {(heading) => (
                <button class="outline-row" title={heading.text} style={{ "--depth": String(heading.depth) }} onClick={() => open(found().path, heading.line)}>
                  {heading.text}
                </button>
              )}
            </For>
          )}
        </Match>
      </Switch>
    </div>
  );
}
