// One window for the layout, this device's appearance and the status bar (REQ-WRK-67). It holds
// no setting of its own: each control calls what the matching command calls.

import { createResource, createSignal, For, onMount, Show, type JSX } from "solid-js";
import { commands } from "../../commands";
import { showsDark, toggleDensity, toggleLightDark } from "../../state/appearance";
import { guardOn, toggleGuard } from "../../state/guards";
import { iconNamesShown, toggleIconNames } from "../../state/iconNames";
import { setState, state } from "../../state/vault";
import { arrangeOpen, editLayoutJson, toggleArrange } from "../arrange/arrangeState";
import { PART_NAMES, placeStatus, resetStatus, STATUS_PARTS, statusItems, statusPlace, toggleStatusPart } from "../metrics/statusSetting";
import { paused, togglePaused } from "../theme/backdropMotion";
import { openThemeEditor } from "../theme/editorOpen";
import { chooseTheme, refreshThemes, themeList } from "../theme/themeChoice";
import { ActiveLayoutSelect } from "../workspace/ActiveLayoutSelect";
import { activeLayout } from "../workspace/layoutSetting";
import type { LayoutStatusPlace } from "../../host";
import { closeSettings } from "./settingsState";
import "./settings.css";

const TABS = ["Layout", "Appearance", "Status bar"] as const;
type Tab = (typeof TABS)[number];

const capital = (words: string) => words.charAt(0).toUpperCase() + words.slice(1);

function Check(props: { label: string; checked: boolean; disabled?: boolean; change: () => void }) {
  return (
    <label class="settings-check">
      <input
        type="checkbox"
        checked={props.checked}
        disabled={props.disabled}
        onChange={(event) => {
          // The box follows the setting, so one that could not be changed stays as it was.
          event.currentTarget.checked = props.checked;
          props.change();
          event.currentTarget.checked = props.checked;
        }}
      />
      {props.label}
    </label>
  );
}

export function Settings() {
  let dialog!: HTMLDialogElement;
  const [tab, setTab] = createSignal<Tab>("Layout");
  // Some of this device's switches are only in storage, so a change reads them again.
  const [flips, setFlips] = createSignal(0);
  const read = (value: () => boolean) => (flips(), value());
  const flip = (change: () => unknown) => {
    change();
    setFlips((count) => count + 1);
  };
  const [css] = createResource(() => import("../theme/freeFormCss"));

  onMount(() => {
    dialog.showModal();
    void refreshThemes();
  });

  /** Closes the window first, so what opens next is not behind it. */
  const leave = (then?: () => void) => {
    dialog.close();
    closeSettings();
    then?.();
  };

  const move = (event: KeyboardEvent & { currentTarget: HTMLElement }) => {
    const by = ["ArrowDown", "ArrowRight"].includes(event.key) ? 1 : ["ArrowUp", "ArrowLeft"].includes(event.key) ? -1 : 0;
    if (!by) return;
    event.preventDefault();
    const next = TABS[(TABS.indexOf(tab()) + by + TABS.length) % TABS.length]!;
    setTab(next);
    event.currentTarget.querySelectorAll<HTMLButtonElement>("[role=tab]")[TABS.indexOf(next)]!.focus();
  };

  const themeInUse = () => activeLayout()?.spec.theme ?? themeList().chosen ?? "";
  const canWrite = () => Boolean(state.vaultKey) && !state.readOnly && state.workspaceStateLoadedFor === state.vaultKey;

  const panels: Record<Tab, () => JSX.Element> = {
    Layout: () => (
      <Show
        when={state.vaultKey && !arrangeOpen()}
        fallback={<p class="settings-hint">{state.vaultKey ? "Finish arranging to choose another layout." : "Open a folder to choose its layout."}</p>}
      >
        <Show
          when={state.layoutRegistry?.layouts.length}
          fallback={<p class="settings-hint">This folder has no layout file yet. Arrange makes one.</p>}
        >
          <ActiveLayoutSelect
            layouts={state.layoutRegistry!.layouts}
            activeId={state.activeLayoutId}
            onChange={(id) => setState("activeLayoutId", id)}
          />
        </Show>
        <div class="settings-row">
          <button class="button" disabled={!canWrite()} onClick={() => leave(toggleArrange)}>Arrange</button>
          <button class="button" onClick={() => leave(() => editLayoutJson())}>Edit as JSON</button>
        </div>
      </Show>
    ),
    Appearance: () => (
      <>
        <label class="settings-field">
          Theme
          <select
            value={themeInUse()}
            onChange={({ currentTarget: select }) => void chooseTheme(select.value || null).then(() => { select.value = themeInUse(); })}
          >
            <option value="">The folder's own</option>
            <For each={themeList().themes}>{(theme) => <option value={theme.id} selected={theme.id === themeInUse()}>{theme.name}</option>}</For>
          </select>
        </label>
        <div class="settings-row">
          <button class="button" onClick={() => leave(openThemeEditor)}>Edit theme</button>
        </div>
        <Check label="Dark" checked={showsDark()} change={toggleLightDark} />
        <Check label="Compact" checked={read(() => document.documentElement.dataset.density === "compact")} change={() => flip(toggleDensity)} />
        <Check label="Show icon names" checked={read(iconNamesShown)} change={() => flip(toggleIconNames)} />
        <Check label="Pause the live background" checked={paused()} change={togglePaused} />
        <fieldset class="settings-group">
          <legend>Your own CSS</legend>
          <Check
            label="Apply free-form CSS"
            disabled={!state.info || !css()}
            checked={css()?.freeFormCssOn() ?? false}
            change={() => commands.find((command) => command.id === "css.free_form.toggle")!.run()}
          />
          <Check label="Keep the focus outline over it" checked={read(() => guardOn("focus"))} change={() => flip(() => toggleGuard("focus"))} />
          <Check label="Keep reduced motion over it" checked={read(() => guardOn("motion"))} change={() => flip(() => toggleGuard("motion"))} />
        </fieldset>
      </>
    ),
    "Status bar": () => (
      <Show when={state.vaultKey} fallback={<p class="settings-hint">Open a folder to change its status bar.</p>}>
        <label class="settings-field">
          Place
          <select
            disabled={!canWrite()}
            value={statusPlace()}
            onChange={({ currentTarget: select }) => void placeStatus(select.value as LayoutStatusPlace).then(() => { select.value = statusPlace(); })}
          >
            <option value="bottom">Bottom</option>
            <option value="top">Top</option>
            <option value="hidden">Hidden</option>
          </select>
        </label>
        <fieldset class="settings-group">
          <legend>Shows</legend>
          <For each={STATUS_PARTS}>
            {(part) => (
              <Check
                label={capital(PART_NAMES[part])}
                disabled={!canWrite()}
                checked={statusItems().includes(part)}
                change={() => void toggleStatusPart(part)}
              />
            )}
          </For>
        </fieldset>
        <div class="settings-row">
          <button class="button" disabled={!canWrite()} onClick={() => void resetStatus()}>Reset the status bar</button>
        </div>
      </Show>
    ),
  };

  return (
    <dialog ref={dialog} class="settings" data-dialog data-layer="overlay" aria-labelledby="settings-title" onClose={closeSettings}>
      <h2 id="settings-title">Settings</h2>
      <div class="settings-tabs" role="tablist" aria-orientation="vertical" aria-label="Settings" onKeyDown={move}>
        <For each={TABS}>
          {(name) => (
            <button
              type="button"
              role="tab"
              id={`settings-tab-${TABS.indexOf(name)}`}
              aria-selected={tab() === name}
              aria-controls="settings-panel"
              tabindex={tab() === name ? 0 : -1}
              onClick={() => setTab(name)}
            >
              {name}
            </button>
          )}
        </For>
      </div>
      <div id="settings-panel" class="settings-panel" role="tabpanel" aria-labelledby={`settings-tab-${TABS.indexOf(tab())}`}>
        {panels[tab()]()}
      </div>
      <div class="settings-done">
        <button class="button" data-kind="primary" onClick={() => leave()}>Done</button>
      </div>
    </dialog>
  );
}
