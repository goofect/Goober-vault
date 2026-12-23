import { For, Show } from "solid-js";
import { markWords } from "./plainLine";

/** Text with the given words marked. */
export function Marked(props: { text: string; words: readonly string[] }) {
  return (
    <For each={markWords(props.text, props.words)}>
      {(part) => <Show when={part.hit} fallback={part.text}><mark>{part.text}</mark></Show>}
    </For>
  );
}
