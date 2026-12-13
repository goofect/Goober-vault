import { For, Show } from "solid-js";
import type { FormulaDiagnostic } from "../../host";

interface Props {
  diagnostics: readonly FormulaDiagnostic[];
}

function severityLabel(severity: FormulaDiagnostic["severity"]): string {
  return severity === "warning" ? "Warning" : "Info";
}

/** Non-blocking diagnostics from the visual rules currently evaluated for this note. */
export function RuleDiagnostics(props: Props) {
  return (
    <Show when={props.diagnostics.length > 0}>
      <section class="editor-rule-diagnostics" aria-label="Rule diagnostics" role="status" aria-live="polite">
        <ul>
          <For each={props.diagnostics}>
            {(diagnostic) => (
              <li data-severity={diagnostic.severity}>
                <span class="editor-rule-diagnostic-severity">{severityLabel(diagnostic.severity)}</span>
                <span>{diagnostic.message}</span>
              </li>
            )}
          </For>
        </ul>
      </section>
    </Show>
  );
}
