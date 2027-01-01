import { For, lazy, Match, onCleanup, onMount, Show, Suspense, Switch } from "solid-js";
import { cursorPosition } from "../editor/cursor";
import { parkedPaths } from "../editor/registry";
import { unknownCommandDiagnostics } from "../../commands";
import { currentThemeWarnings } from "../theme/apply";
import { SettingsIcon, UndoIcon } from "../icons";
import { openSettings } from "../settings/settingsState";
import { lastRename, lastTrashed, undoRename, undoTrash } from "../file-tree/actions";
import { backupAndRecreateVaultIdentity, chooseDataFolder, openUnsaved, refreshMetrics, refreshReadOnly, setState, state } from "../../state/vault";
import type { Diagnostic, KeymapDiagnostic, LayoutDiagnostic, LayoutRegistry } from "../../host";
import { arrangeOpen, LAYOUT_EDITOR, toggleArrange } from "../arrange/arrangeState";
import { ActiveLayoutSelect } from "../workspace/ActiveLayoutSelect";
import { dressOf } from "../theme/apply";
import { LayoutButtonView } from "../workspace/ButtonsPanel";
import { attachContextMenu, type MenuItem } from "../file-tree/ContextMenu";
import { moveStatusItem, PART_NAMES, placeStatus, resetStatus, STATUS_PARTS, statusItems, statusPlace, toggleStatusPart } from "./statusSetting";
import type { LayoutStatusPart } from "../../host";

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
    <details data-part="status-diagnostics">
      <summary>{props.summary}</summary>
      <ul class="start" data-part="diagnostic-list">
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

/** The bar's menu: where it sits, what it shows, and the order. `index` is the item it was
 *  asked for on, or -1. */
export function statusMenu(index: number): MenuItem[] {
  const shown = statusItems();
  const items: MenuItem[] = [];
  if (index > 0) items.push({ label: "Move left", run: () => void moveStatusItem(index, -1) });
  if (index >= 0 && index < shown.length - 1) items.push({ label: "Move right", run: () => void moveStatusItem(index, 1) });
  STATUS_PARTS.forEach((part, i) => {
    const name = PART_NAMES[part];
    items.push({ label: name[0]!.toUpperCase() + name.slice(1), checked: shown.includes(part), separated: i === 0, run: () => void toggleStatusPart(part) });
  });
  items.push(
    statusPlace() === "top"
      ? { label: "Move the bar to the bottom", separated: true, run: () => void placeStatus("bottom") }
      : { label: "Move the bar to the top", separated: true, run: () => void placeStatus("top") },
    { label: "Hide the status bar", run: () => void placeStatus("hidden") },
    { label: "Reset the status bar", run: () => void resetStatus() },
  );
  return items;
}

/** Right-click, Shift+F10 and the Menu key on the bar open its menu. */
function barMenu(bar: HTMLElement) {
  let under: Element | null = null;
  // Seen before the menu is asked for, so it knows which item was meant.
  bar.addEventListener("contextmenu", (event) => { under = event.target as Element; }, true);
  bar.addEventListener("keydown", () => { under = document.activeElement; }, true);
  onCleanup(attachContextMenu(bar, () => {
    const item = under?.closest<HTMLElement>("[data-status-item]");
    return state.vaultKey ? statusMenu(item ? Number(item.dataset.statusItem) : -1) : [];
  }));
}

/** One of the items a person can hide and order. */
function StatusPart(props: { part: LayoutStatusPart }) {
  return (
    <Switch>
      <Match when={props.part === "notes" && state.info}>
        {(i) => (
          <span title={metricsText(i().note_count, i().scan_ms)}>
            {state.opening ? "Indexing…" : `${i().note_count.toLocaleString()} ${i().note_count === 1 ? "note" : "notes"}`}
          </span>
        )}
      </Match>
      <Match when={props.part === "layout" && !arrangeOpen() && state.workspaceStateLoadedFor === state.vaultKey && state.layoutRegistry?.layouts.length}>
        <ActiveLayoutSelect
          layouts={state.layoutRegistry!.layouts}
          activeId={state.activeLayoutId}
          onChange={(id) => setState("activeLayoutId", id)}
        />
      </Match>
      <Match when={props.part === "arrange" && state.vaultKey && state.workspaceStateLoadedFor === state.vaultKey && !state.readOnly && !arrangeOpen()}>
        <button class="link-button" data-arrange-button onClick={toggleArrange}>{LAYOUT_EDITOR}</button>
      </Match>
      <Match when={props.part === "position" && (state.current ? cursorPosition() : null)}>
        {(c) => <span>Line {(c() as { line: number; column: number }).line}, column {(c() as { line: number; column: number }).column}</span>}
      </Match>
    </Switch>
  );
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
    <footer
      ref={barMenu}
      data-part="statusbar"
      data-layer="shell"
      data-place={statusPlace()}
      {...dressOf("bar")}
    >
      <Show when={state.readOnly && state.info}>
        <Show when={identityIssue()}>
          {(issue) => (
            <span data-part="status-error" role="alert">
              Read-only: {issue().message}
            </span>
          )}
        </Show>
        <Show when={!identityIssue()}>
          <span data-part="status-error" role="alert">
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
          <span data-part="status-error">
            Per-vault drafts and state under the old ID will not reattach after recovery.
          </span>
          <button class="link-button" onClick={() => void backupAndRecreateVaultIdentity()}>
            Back up and recreate
          </button>
        </Show>
      </Show>
      <Show when={state.error}>{(e) => <span data-part="status-error" role="alert">{e()}</span>}</Show>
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
      <Show when={lastTrashed()}>
        <button class="link-button" onClick={() => void undoTrash()}>
          <UndoIcon aria-hidden="true" />
          Undo move to trash
        </button>
      </Show>
      <Show when={state.info && parkedPaths(state.info.root).length > 0}>
        <span data-part="status-unsaved">
          Not saved:
          <For each={parkedPaths(state.info!.root)}>
            {(path) => (
              <button class="link-button" data-part="status-unsaved-path" title={path} onClick={() => openUnsaved(path)}>{path}</button>
            )}
          </For>
        </span>
      </Show>
      <Suspense>
        <CatalogStatus />
      </Suspense>
      <For each={statusPlace() === "hidden" ? [] : statusItems()}>
        {(item, index) => (
          <span data-part="status-item" data-status-item={index()}>
            {typeof item === "string" ? <StatusPart part={item} /> : <LayoutButtonView item={item} />}
          </span>
        )}
      </For>
      <span data-part="status-spacer" />
      <Show when={currentThemeWarnings().length}>
        {(count) => <span role="status">{count()} theme {count() === 1 ? "warning" : "warnings"}</span>}
      </Show>
      <Show when={state.diagnostics.length > 0}>
        <details data-part="status-diagnostics">
          <summary>{diagnosticsSummary(state.diagnostics)}</summary>
          <ul data-part="diagnostic-list">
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
      <Show when={statusPlace() !== "hidden"}>
        <button class="link-button" data-settings-button aria-label="Settings" onClick={() => openSettings()}>
          <SettingsIcon aria-hidden="true" />
        </button>
      </Show>
    </footer>
  );
}
