import { For, Show } from "solid-js";
import { currentThemeWarnings } from "./apply";
import "./diagnostics.css";

/** Displays non-blocking theme loader warnings in the app's diagnostics surface. */
export function ThemeDiagnostics() {
  const warnings = currentThemeWarnings;

  return (
    <Show when={warnings().length > 0}>
      <details class="status-diagnostics theme-status-diagnostics" aria-label="Theme diagnostics">
        <summary>
          {warnings().length} theme {warnings().length === 1 ? "warning" : "warnings"}
        </summary>
        <ul class="diagnostic-list">
          <For each={warnings()}>
            {(issue) => (
              <li>
                <strong>{issue.path}</strong>
                <span>{issue.message}</span>
              </li>
            )}
          </For>
        </ul>
      </details>
    </Show>
  );
}
