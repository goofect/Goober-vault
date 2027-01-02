// The buttons a piece shows, or the entries of its menu (REQ-WRK-32): one row for each,
// which opens to change that one and is dragged to put them in another order.

import { createMemo, createSignal, For, onCleanup, Show } from "solid-js";
import { commandsForCurrentWorkspace } from "../../commands";
import type { LayoutButton, LayoutMenuList } from "../../host";
import { state } from "../../state/vault";
import { ChevronDownIcon, ChevronUpIcon, GripVerticalIcon, NoneIcon, PlusIcon, TrashIcon } from "../icons";
import { IconButton } from "../icons/IconButton";
import { COMMAND_STATES } from "../workspace/commandStates";
import { LAYOUT_ICONS } from "../workspace/layoutIcons";
import type { Item } from "./arrangeTree";
import { Fold } from "./Fold";

type Panel = Record<string, unknown>;
type Entry = LayoutButton & Panel;

const LISTS: ReadonlyArray<{ list: LayoutMenuList; label: string }> = [
  { list: "views", label: "All saved views" },
  { list: "layouts", label: "All layouts" },
  { list: "extensions", label: "What extensions add" },
];

/** The buttons one member of a panel holds, or the entries of its menu. */
export function ButtonList(props: {
  item: Item;
  change: (panel: Panel) => void;
  member?: "items" | "menu";
  legend?: string;
  /** What is shown while the panel names none of its own. */
  unset?: readonly LayoutButton[];
}) {
  const member = () => props.member ?? "items";
  const held = () => props.item.panel[member()];
  return (
    <Entries
      legend={props.legend ?? "Buttons"}
      entries={(Array.isArray(held()) ? held() : props.unset ?? []) as Entry[]}
      inMenu={member() === "menu"}
      form={member() === "items" ? props.item.panel.form : undefined}
      write={(next) => props.change({ ...props.item.panel, [member()]: next })}
    />
  );
}

const actionOf = (button: Panel) => Array.isArray(button.menu) ? "menu:"
  : typeof button.note === "string" ? "note:"
  : typeof button.list === "string" ? `list:${button.list}`
  : typeof button.layout === "string" ? `layout:${button.layout}` : `command:${String(button.command)}`;

/** The entries with the one at `from` put at `to`. */
export const moved = <T,>(all: readonly T[], from: number, to: number): T[] => {
  const rest = all.filter((_, at) => at !== from);
  return [...rest.slice(0, to), all[from]!, ...rest.slice(to)];
};

function Entries(props: { legend: string; entries: readonly Entry[]; inMenu: boolean; form?: unknown; write: (next: readonly Panel[]) => void }) {
  let list!: HTMLDivElement;
  const items = () => props.entries;
  const noun = () => (props.inMenu ? "entry" : "button");
  const [opened, setOpened] = createSignal<number | null>(null);
  const put = (index: number, by: (button: Panel) => Panel) => props.write(items().map((each, at) => at === index ? by(each) : each));
  /** Sets a member that is left out of the file when it says nothing. */
  const set = (index: number, name: string, value: unknown) => put(index, ({ [name]: _before, ...rest }) => value ? { ...rest, [name]: value } : rest);
  /** A switch is for what can be on or off, by the word for that. */
  const turns = () => props.form === "switch" || props.form === "toggle";
  const fresh = (): Panel => turns() ? { command: "toggle-density" } : props.form === "link" ? { note: "" } : { command: "new-note" };
  const commands = createMemo(() => (turns()
    ? Object.entries(COMMAND_STATES).map(([id, { name }]) => ({ id, title: name }))
    : [...commandsForCurrentWorkspace()]).sort((left, right) => left.title.localeCompare(right.title)));
  const layouts = () => (state.layoutRegistry?.layouts ?? []).map(({ spec }) => ({ id: spec.id, title: spec.name ?? spec.id }));
  const titles = createMemo(() => new Map<string, string>([
    ...commands().map(({ id, title }) => [`command:${id}`, title] as const),
    ...layouts().map(({ id, title }) => [`layout:${id}`, title] as const),
    ...LISTS.map(({ list: id, label }) => [`list:${id}`, label] as const),
    ["menu:", "Open a menu"] as const,
    ["note:", "Open a note"] as const,
  ]));
  const nameOf = (button: Panel) => (typeof button.label === "string" && button.label) || (typeof button.note === "string" && button.note) || titles().get(actionOf(button)) || "Not available here";
  const act = (index: number, action: string) => put(index, ({ command: _command, layout: _layout, note: _note, list: _list, menu: _menu, ...rest }) => {
    const at = action.indexOf(":");
    return { ...rest, [action.slice(0, at)]: action === "menu:" ? [] : action.slice(at + 1) };
  });
  const move = (from: number, to: number) => {
    if (to < 0 || to >= items().length || to === from) return;
    setOpened((open) => open === from ? to : null);
    props.write(moved(items(), from, to));
    queueMicrotask(() => list.querySelectorAll<HTMLElement>(":scope > .arrange-entry > .arrange-fold > .arrange-fold-row > button")[to]?.focus());
  };

  const [drag, setDrag] = createSignal<{ from: number; to: number; by: number; height: number } | null>(null);
  let letGo: (() => void) | undefined;
  onCleanup(() => letGo?.());
  const startDrag = (event: PointerEvent, from: number) => {
    if (event.button !== 0) return;
    event.preventDefault();
    setOpened(null);
    const rows = [...list.querySelectorAll<HTMLElement>(":scope > .arrange-entry")].map((row) => row.getBoundingClientRect());
    const height = rows[from]?.height ?? 0;
    let held = { from, to: from, by: 0, height };
    const onMove = (next: PointerEvent) => {
      const by = next.clientY - event.clientY;
      const middle = (rows[from]?.top ?? 0) + height / 2 + by;
      const over = rows.findIndex((row) => middle < row.bottom);
      held = { from, by, height, to: over === -1 ? rows.length - 1 : over };
      setDrag(held);
    };
    const end = (drop: boolean) => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", cancel);
      letGo = undefined;
      setDrag(null);
      if (drop && held.to !== from) props.write(moved(items(), from, held.to));
    };
    const onUp = () => end(true);
    const cancel = () => end(false);
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", cancel);
    letGo = cancel;
  };
  /** How far a row stands from its place while another is dragged past it. */
  const shift = (index: number) => {
    const held = drag();
    if (!held) return undefined;
    if (index === held.from) return `translateY(${held.by}px)`;
    if (index > held.from && index <= held.to) return `translateY(${-held.height}px)`;
    return index < held.from && index >= held.to ? `translateY(${held.height}px)` : undefined;
  };

  const option = (value: string, title: string, button: Panel) => <option value={value} selected={actionOf(button) === value}>{title}</option>;
  const rows = () => (
    <div ref={list} class="arrange-buttons" role="group" aria-label={props.legend} data-sorting={drag() ? "" : undefined}>
      {/* By place, so that typing in one row does not make the row anew. */}
      <For each={items().map((_, index) => index)}>
        {(index) => {
          const button = (): Panel => items()[index] ?? {};
          const picture = () => LAYOUT_ICONS[String(button().icon)];
          return (
            <div class="arrange-entry" style={{ transform: shift(index) }} data-dragged={drag()?.from === index ? "" : undefined}>
              <Fold
                label={nameOf(button())}
                icon={picture()}
                open={opened() === index}
                toggle={() => setOpened(opened() === index ? null : index)}
                onKeyDown={(event) => {
                  if (!event.altKey || (event.key !== "ArrowUp" && event.key !== "ArrowDown")) return;
                  event.preventDefault();
                  move(index, index + (event.key === "ArrowUp" ? -1 : 1));
                }}
                before={<span class="arrange-grip" aria-hidden="true" onPointerDown={(event) => startDrag(event, index)}><GripVerticalIcon class="icon" /></span>}
              >
                <label class="arrange-field">
                  <span>What it does</span>
                  <select aria-label="What it does" onChange={(event) => act(index, event.currentTarget.value)}>
                    {!titles().has(actionOf(button())) && <option value={actionOf(button())} selected>Not available here</option>}
                    <Show when={!props.inMenu}>{option("menu:", "Open a menu", button())}</Show>
                    {option("note:", "Open a note", button())}
                    <Show when={props.inMenu}>
                      <optgroup label="List"><For each={LISTS}>{({ list: id, label }) => option(`list:${id}`, label, button())}</For></optgroup>
                    </Show>
                    <optgroup label="Run a command">
                      <For each={commands()}>{({ id, title }) => option(`command:${id}`, title, button())}</For>
                    </optgroup>
                    <optgroup label="Go to a layout">
                      <For each={layouts()}>{({ id, title }) => option(`layout:${id}`, title, button())}</For>
                    </optgroup>
                  </select>
                </label>
                <Show when={typeof button().note === "string"}>
                  <label class="arrange-field">
                    <span>Name of a note in this folder</span>
                    <input type="text" value={String(button().note)} onChange={(event) => put(index, (each) => ({ ...each, note: event.currentTarget.value.trim() }))} />
                  </label>
                </Show>
                <label class="arrange-field">
                  <span>Name</span>
                  <input
                    type="text"
                    aria-label="Label"
                    placeholder={titles().get(actionOf(button())) ?? ""}
                    value={typeof button().label === "string" ? String(button().label) : ""}
                    onChange={(event) => set(index, "label", event.currentTarget.value.trim())}
                  />
                </label>
                <Show
                  when={props.inMenu}
                  fallback={
                    <div class="arrange-icons" role="group" aria-label="Icon">
                      <IconButton label="No icon, show its name" icon={NoneIcon} pressed={!picture()} press={() => set(index, "icon", undefined)} />
                      <For each={Object.entries(LAYOUT_ICONS)}>
                        {([name, icon]) => <IconButton label={name[0]!.toUpperCase() + name.slice(1).replaceAll("-", " ")} icon={icon} pressed={button().icon === name} press={() => set(index, "icon", name)} />}
                      </For>
                    </div>
                  }
                >
                  <label class="arrange-check">
                    <input type="checkbox" checked={button().line === true} onChange={(event) => set(index, "line", event.currentTarget.checked)} />
                    <span>Line above</span>
                  </label>
                </Show>
                <Show when={Array.isArray(button().menu)}>
                  <Entries legend="In its menu" entries={button().menu as Entry[]} inMenu write={(menu) => put(index, (each) => ({ ...each, menu }))} />
                </Show>
                <div class="arrange-actions">
                  <IconButton label={`Move ${noun()} ${index + 1} up`} icon={ChevronUpIcon} disabled={index === 0} press={() => move(index, index - 1)} />
                  <IconButton label={`Move ${noun()} ${index + 1} down`} icon={ChevronDownIcon} disabled={index === items().length - 1} press={() => move(index, index + 1)} />
                  <IconButton label={`Take out ${noun()} ${index + 1}`} icon={TrashIcon} class="arrange-danger" press={() => { setOpened(null); props.write(items().filter((_, at) => at !== index)); }} />
                </div>
              </Fold>
            </div>
          );
        }}
      </For>
      <button type="button" class="arrange-row" onClick={() => { const at = items().length; props.write([...items(), fresh()]); setOpened(at); }}>
        <PlusIcon class="icon" aria-hidden="true" />{props.inMenu ? "Add entry" : "Add button"}
      </button>
    </div>
  );
  // A menu is folded at first: a long one would hide what else the piece has.
  return <Show when={props.inMenu} fallback={rows()}><Fold label={props.legend}>{rows()}</Fold></Show>;
}
