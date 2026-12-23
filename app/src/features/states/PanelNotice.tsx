// What a list shows in place of its rows: nothing to show, still reading, or could not read
// (REQ-VUE-25). The text keeps its own role and class, so each panel stays addressable.

import { Show } from "solid-js";
import { AlertIcon } from "../icons";
import "./states.css";

export function PanelNotice(props: {
  kind: "empty" | "loading" | "error";
  text: string;
  class?: string;
  /** Offers to read again. Give it for a failure that another read could mend. */
  retry?: () => void;
}) {
  return (
    <div class="panel-state" data-kind={props.kind}>
      <Show when={props.kind === "error"}><AlertIcon class="icon" aria-hidden="true" /></Show>
      <p class={props.class} role={props.kind === "error" ? "alert" : "status"}>{props.text}</p>
      <Show when={props.retry}>
        {(retry) => <button type="button" class="panel-state-retry" onClick={() => retry()()}>Try again</button>}
      </Show>
    </div>
  );
}
