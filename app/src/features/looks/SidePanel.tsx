// The box at the right that the style panel and the theme editor are: it takes the focus and gives it
// back, closes with Escape, and undoes with the usual keys.

import { createUniqueId, onCleanup, onMount, type ParentProps } from "solid-js";
import { composing } from "../../ime";
import "./looks.css";

export function SidePanel(props: ParentProps<{ title: string; kind?: string; close: () => void; undo: () => unknown; redo: () => unknown }>) {
  let panel!: HTMLElement;
  const id = createUniqueId();
  onMount(() => {
    const before = document.activeElement;
    panel.focus({ preventScroll: true });
    onCleanup(() => {
      if (before instanceof HTMLElement && before.isConnected && (panel.contains(document.activeElement) || document.activeElement === document.body)) before.focus({ preventScroll: true });
    });
  });
  return (
    <section
      ref={panel}
      class={props.kind ? `look-panel ${props.kind}` : "look-panel"}
      data-layer="overlay"
      role="dialog"
      aria-labelledby={`${id}-title`}
      tabIndex={-1}
      onKeyDown={(event) => {
        if (composing(event)) return;
        const mod = event.metaKey || event.ctrlKey;
        // A text box undoes its own typing.
        const typing = event.target instanceof HTMLInputElement && event.target.type !== "range";
        if (event.key === "Escape") props.close();
        else if (mod && !typing && event.key.toLowerCase() === "z") void (event.shiftKey ? props.redo() : props.undo());
        else return;
        event.preventDefault();
        event.stopPropagation();
      }}
    >
      <h2 id={`${id}-title`} class="visually-hidden">{props.title}</h2>
      <div class="look-block">{props.children}</div>
    </section>
  );
}
