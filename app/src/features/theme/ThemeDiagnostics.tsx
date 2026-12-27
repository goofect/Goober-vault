import { For, Show } from "solid-js";
import { currentThemeWarnings } from "./apply";

/** The theme loader's non-blocking warnings, listed in the Problems panel. */
export function ThemeDiagnostics() {
  const warnings = currentThemeWarnings;

  return (
    <section class="problems-panel-section" aria-label="Theme warnings">
      <h3>Theme warnings</h3>
      <Show when={warnings().length > 0} fallback={<p>No theme warnings.</p>}>
        <ul data-part="diagnostic-list">
          <For each={warnings()}>
            {(issue) => (
              <li>
                <strong>{issue.path}</strong>
                <span>{issue.message}</span>
              </li>
            )}
          </For>
        </ul>
      </Show>
    </section>
  );
}
