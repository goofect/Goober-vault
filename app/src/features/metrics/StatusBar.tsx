import { For, lazy, onCleanup, onMount, Show, Suspense } from "solid-js";
import { cursorPosition } from "../editor/cursor";
import { parkedPaths } from "../editor/registry";
import { unknownCommandDiagnostics } from "../../commands";
import { currentThemeWarnings } from "../theme/apply";
import { UndoIcon } from "../icons";
import { lastRename, undoRename } from "../file-tree/actions";
import { backupAndRecreateVaultIdentity, chooseDataFolder, openUnsaved, refreshMetrics, refreshReadOnly, setState, state } from "../../state/vault";
import type { Diagnostic, KeymapDiagnostic, LayoutDiagnostic, LayoutRegistry } from "../../host";
import { arrangeOpen, toggleArrange } from "../arrange/arrangeState";
import { ActiveLayoutSelect } from "../workspace/ActiveLayoutSelect";
import { dressOf, surfaceOf } from "../looks/looks";

// The sync and identity status is not needed for first paint.
const CatalogStatus = lazy(() => import("../catalog/CatalogStatus").then(({ CatalogStatus: component }) => ({ default: component })));

const ms = (n: number) => `${n < 10 ? n.toFixed(1) : Math.round(n)} ms`;
const mb = (bytes: number) => `${(bytes / 1048576).toFixed(1)} MB`;

/** Notes on the index and cursor at the left; problems at the right. Experiment 2's
 *  numbers are in the index item's tooltip. */
function metricsText(notes: number, scanMs: number): string {
  const parts = [`${notes} notes`, `scan ${ms(scanMs)}`];
  if (state.metrics?.startup_ms != null) parts.push(`startup ${ms(state.metrics.startup_ms)}`);
  if (state.metrics) parts.push(`core ${mb(state.metrics.core_rss_bytes)}`);
  return parts.join(" · ");
}

/** Downloads in progress are not problems: count them apart, so a download never hides
 *  a real problem behind it. */
export function diagnosticsSummary(diagnostics: readonly Diagnostic[]): string {
  const downloading = diagnostics.filter((issue) => issue.kind === "downloading").length;
  const problems = diagnostics.length - downloading;
  const parts: string[] = [];
  if (downloading > 0) parts.push(`${downloading} downloading`);
  if (problems > 0) parts.push(`${problems} ${problems === 1 ? "problem" : "problems"} in the vault`);
  return parts.join(" · ");
}

export function keymapDiagnosticsSummary(diagnostics: readonly KeymapDiagnostic[]): string {
  return `${diagnostics.length} keymap ${diagnostics.length === 1 ? "diagnostic" : "diagnostics"}`;
}

/** Unreadable layout files, then the problems inside the layouts that did load. */
export function layoutDiagnostics(registry: LayoutRegistry | null): LayoutDiagnostic[] {
  if (!registry) return [];
  return [
    ...registry.diagnostics,
    ...registry.layouts.flatMap((layout) => layout.diagnostics.map((issue) => ({
      ...issue,
      path: `.notes-app/layouts/${layout.spec.id}.json${issue.path}`,
    }))),
  ];
}

function FileDiagnostics(props: { summary: string; source: string; issues: readonly KeymapDiagnostic[] }) {
  return (
    <details class="status-diagnostics">
      <summary>{props.summary}</summary>
      <ul class="diagnostic-list">
        <For each={props.issues}>
          {(issue) => (
            <li>
              <strong title={issue.path || props.source}>{issue.path || props.source}</strong>
              <span>{issue.message}</span>
            </li>
          )}
        </For>
      </ul>
    </details>
  );
}

export function identityRecoveryIssue(readOnly: boolean, diagnostics: readonly Diagnostic[]): Diagnostic | null {
  return readOnly ? diagnostics.find((issue) => issue.kind === "invalid_vault_identity") ?? null : null;
}

export function StatusBar() {
  const identityIssue = () => identityRecoveryIssue(state.readOnly, state.diagnostics);
  const keymapIssues = () => [...(state.keymapFile?.diagnostics ?? []), ...unknownCommandDiagnostics()];

  onMount(() => {
    void refreshMetrics();
    const t = setInterval(() => void refreshMetrics(), 5000);
    onCleanup(() => clearInterval(t));
  });

  return (
    <footer class="status-bar" data-part="statusbar" {...dressOf("status_bar")} style={{ "--space-surface": surfaceOf("status_bar") }}>
      <Show when={state.readOnly && state.info}>
        <Show when={identityIssue()}>
          {(issue) => (
            <span class="status-error" role="alert">
              Read-only: {issue().message}
            </span>
          )}
        </Show>
        <Show when={!identityIssue()}>
          <span class="status-error" role="alert">
            Read-only: no local folder can hold this vault's index and drafts, so nothing is saved.
            Changes made outside the app still show.
          </span>
        </Show>
        <button class="link-button" onClick={() => void refreshReadOnly()}>
          Refresh
        </button>
        <button class="link-button" onClick={() => void chooseDataFolder()}>
          Choose a local folder
        </button>
        <Show when={identityIssue()}>
          <span class="status-error">
            Per-vault drafts and state under the old ID will not reattach after recovery.
          </span>
          <button class="link-button" onClick={() => void backupAndRecreateVaultIdentity()}>
            Back up and recreate
          </button>
        </Show>
      </Show>
      <Show when={state.error}>{(e) => <span class="status-error" role="alert">{e()}</span>}</Show>
      <Show when={!state.error && state.notice}>{(n) => <span role="status">{n()}</span>}</Show>
      <Show when={keymapIssues().length}>
        <FileDiagnostics summary={keymapDiagnosticsSummary(keymapIssues())} source="Keymap" issues={keymapIssues()} />
      </Show>
      <Show when={layoutDiagnostics(state.layoutRegistry).length}>
        {(count) => (
          <FileDiagnostics
            summary={`${count()} layout ${count() === 1 ? "diagnostic" : "diagnostics"}`}
            source="Layouts"
            issues={layoutDiagnostics(state.layoutRegistry)}
          />
        )}
      </Show>
      <Show when={lastRename()}>
        <button class="link-button" onClick={() => void undoRename()}>
          <UndoIcon aria-hidden="true" />
          Undo rename
        </button>
      </Show>
      <Show when={state.info && parkedPaths(state.info.root).length > 0}>
        <span class="status-unsaved">
          Not saved:
          <For each={parkedPaths(state.info!.root)}>
            {(path) => (
              <button class="link-button status-unsaved-path" title={path} onClick={() => openUnsaved(path)}>{path}</button>
            )}
          </For>
        </span>
      </Show>
      <Suspense>
        <CatalogStatus />
      </Suspense>
      <Show when={state.info}>
        {(i) => (
          <span title={metricsText(i().note_count, i().scan_ms)}>
            {state.opening ? "Indexing…" : `${i().note_count.toLocaleString()} ${i().note_count === 1 ? "note" : "notes"}`}
          </span>
        )}
      </Show>
      <Show when={!arrangeOpen() && state.workspaceStateLoadedFor === state.vaultKey && state.layoutRegistry?.layouts.length}>
        <ActiveLayoutSelect
          layouts={state.layoutRegistry!.layouts}
          activeId={state.activeLayoutId}
          onChange={(id) => setState("activeLayoutId", id)}
        />
      </Show>
      <Show when={state.vaultKey && state.workspaceStateLoadedFor === state.vaultKey && !state.readOnly && !arrangeOpen()}>
        <button class="link-button" data-arrange-button onClick={toggleArrange}>Arrange</button>
      </Show>
      <Show when={state.current ? cursorPosition() : null}>
        {(c) => <span>Line {c().line}, column {c().column}</span>}
      </Show>
      <span class="status-spacer" />
      <Show when={currentThemeWarnings().length}>
        {(count) => <span role="status">{count()} theme {count() === 1 ? "warning" : "warnings"}</span>}
      </Show>
      <Show when={state.diagnostics.length > 0}>
        <details class="status-diagnostics">
          <summary>{diagnosticsSummary(state.diagnostics)}</summary>
          <ul class="diagnostic-list">
            <For each={state.diagnostics}>
              {(issue) => (
                <li>
                  <strong title={issue.path || "Vault"}>{issue.path || "Vault"}</strong>
                  <span>{issue.message}</span>
                </li>
              )}
            </For>
          </ul>
        </details>
      </Show>
    </footer>
  );
}
