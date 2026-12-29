import { createEffect, createMemo, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { commandListed, commandsForCurrentWorkspace, keyLabelsForCommand, type Command } from "../../commands";
import { errorText, host, type LinkSuggestion } from "../../host";
import { openNote } from "../../state/vault";
import { openFrom } from "../tabs/tabState";
import { newNoteNamed } from "../file-tree/actions";
import { composing } from "../../ime";
import { registerPaletteOpener, type PaletteMode } from "./paletteState";
import { commandUsed, matching } from "./rank";
import { commandIcons, type CommandIcon } from "./commandIcons";
import { Dynamic } from "solid-js/web";
import { keyLabel } from "../file-tree/ContextMenu";

interface CommandPaletteProps {
  commands?: readonly Command[];
}

export function CommandPalette(props: CommandPaletteProps = {}) {
  let dialog!: HTMLDialogElement;
  let input!: HTMLInputElement;
  let opener: HTMLElement | null = null;
  const [query, setQuery] = createSignal("");
  const [activeIndex, setActiveIndex] = createSignal(0);
  const [mode, setMode] = createSignal<PaletteMode>("commands");
  /** The notes found, the text they were found for, and why there are none if the read failed. */
  const [found, setFound] = createSignal<{ term: string; notes: LinkSuggestion[]; failed: string } | null>(null);
  let asked = 0;
  const lookUp = async (term: string) => {
    const ask = ++asked;
    let failed = "";
    const notes = await host.linkSuggest(term, 20).catch((error: unknown) => {
      failed = `Could not load: ${errorText(error)}`;
      return [] as LinkSuggestion[];
    });
    // An answer for text that has since changed is dropped.
    if (ask === asked) setFound({ term, failed, notes: notes.filter((note) => !note.concept) });
  };
  const availableCommands = createMemo<readonly Command[]>(() => {
    if (props.commands) return props.commands;
    const registry = commandsForCurrentWorkspace();
    return registry.filter((command) => commandListed(command.id)).map((command) => ({
      ...command,
      keys: keyLabelsForCommand(command.id, registry).map(keyLabel).join(" · ") || undefined,
    }));
  });
  const visibleCommands = createMemo(() =>
    matching(availableCommands().filter((command) => command.id !== "palette.open"), query()));

  /** The rows shown: commands, or notes to open. */
  const items = createMemo<readonly { title: string; detail?: string; keys?: string; icon?: CommandIcon; run(event?: MouseEvent | KeyboardEvent): void }[]>(() => {
    if (mode() === "commands") {
      return visibleCommands().map((command) => ({
        title: command.title,
        keys: command.keys,
        icon: commandIcons[command.id],
        run: () => { commandUsed(command.id); command.run(); },
      }));
    }
    const answer = found();
    const name = answer?.term.trim();
    if (answer && name && !answer.failed && answer.notes.length === 0) {
      return [{ title: `New note: ${name}`, run: () => void newNoteNamed(name) }];
    }
    return (answer?.notes ?? []).map((note) => {
      const folder = note.path.includes("/") ? note.path : undefined;
      return {
        title: note.alias ?? note.title,
        detail: note.alias ? note.path : folder,
        run: (event?: MouseEvent | KeyboardEvent) => void openFrom(event, () => openNote(note.path)),
      };
    });
  });
  /** While newer text is being looked up, the rows are for the older text. */
  const stale = () => mode() === "notes" && found()?.term !== query();
  const emptyText = () => (mode() === "commands" ? "No matching commands." : found()?.failed || "No matching notes.");
  const title = () => (mode() === "commands" ? "Command palette" : "Go to note");
  const fieldName = () => (mode() === "commands" ? "Filter commands" : "Note name");

  // Arrow keys can move past the visible part of a long list: keep the active option in view.
  createEffect(() => {
    const id = items().length > 0 ? `command-palette-option-${activeIndex()}` : null;
    if (id) document.getElementById(id)?.scrollIntoView?.({ block: "nearest" });
  });

  const reset = () => {
    asked += 1;
    setFound(null);
    setQuery("");
    setActiveIndex(0);
  };

  const open = (next: PaletteMode) => {
    if (dialog.open && next === mode()) return;
    if (!dialog.open) opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    reset();
    setMode(next);
    if (next === "notes") void lookUp("");
    if (!dialog.open) dialog.showModal();
    input.focus();
  };

  const runActive = (event?: MouseEvent | KeyboardEvent) => {
    const item = items()[activeIndex()];
    if (!item || stale()) return;
    dialog.close();
    item.run(event);
  };

  const onKeyDown = (event: KeyboardEvent) => {
    if (composing(event)) return;
    const count = items().length;
    // A search field keeps Escape for itself in WebKit, so the dialog never hears it.
    if (event.key === "Escape") {
      event.preventDefault();
      dialog.close();
    } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      if (count === 0) return;
      event.preventDefault();
      const step = event.key === "ArrowDown" ? 1 : -1;
      setActiveIndex((index) => (index + step + count) % count);
    } else if (event.key === "Enter") {
      event.preventDefault();
      runActive(event);
    }
  };

  onMount(() => {
    const unregister = registerPaletteOpener(open);
    onCleanup(unregister);
  });

  return (
    <dialog
      data-layer="overlay"
      data-dialog="palette"
      data-part="palette"
      aria-labelledby="command-palette-title"
      onClose={() => {
        // "close" arrives late: the palette may already be open again, as "Go to note".
        if (dialog.open) return;
        reset();
        const activeElement = document.activeElement;
        const previous = opener;
        opener = null;
        if (previous?.isConnected && (activeElement === dialog || dialog.contains(activeElement))) {
          previous.focus();
        }
      }}
      ref={dialog}
    >
      <h2 id="command-palette-title">{title()}</h2>
      <label for="command-palette-query">{fieldName()}</label>
      <input
        id="command-palette-query"
        type="search"
        placeholder={fieldName()}
        role="combobox"
        aria-autocomplete="list"
        aria-controls="command-palette-options"
        aria-expanded="true"
        aria-activedescendant={items().length > 0 ? `command-palette-option-${activeIndex()}` : undefined}
        value={query()}
        onInput={(event) => {
          setQuery(event.currentTarget.value);
          setActiveIndex(0);
          if (mode() === "notes") void lookUp(event.currentTarget.value);
        }}
        onKeyDown={onKeyDown}
        ref={input}
      />
      <div id="command-palette-options" data-part="palette-options" role="listbox" aria-label={mode() === "commands" ? "Commands" : "Notes"}>
        <Show when={!stale() && (mode() === "commands" ? items().length === 0 : !found()?.notes.length)}>
          <p data-part="palette-empty" role="status">{emptyText()}</p>
        </Show>
        <Show when={items().length > 0}>
          <For each={items()}>
            {(item, index) => (
              <button
                id={`command-palette-option-${index()}`}
                data-part="palette-option"
                type="button"
                role="option"
                tabIndex={-1}
                aria-selected={activeIndex() === index()}
                onMouseEnter={() => setActiveIndex(index())}
                onClick={(event) => {
                  setActiveIndex(index());
                  runActive(event);
                }}
              >
                <Show when={mode() === "commands"}>
                  <span data-part="palette-icon" aria-hidden="true">
                    <Show when={item.icon}>{(icon) => <Dynamic component={icon()} />}</Show>
                  </span>
                </Show>
                <span data-part="palette-title">{item.title}</span>
                <Show when={item.detail}><span data-part="palette-detail">{item.detail}</span></Show>
                <Show when={item.keys}><kbd>{item.keys}</kbd></Show>
              </button>
            )}
          </For>
        </Show>
      </div>
    </dialog>
  );
}
