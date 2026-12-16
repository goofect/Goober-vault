import { createEffect, createMemo, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { commandsForCurrentWorkspace, keyLabelsForCommand, type Command } from "../../commands";
import { registerPaletteOpener } from "./paletteState";

interface CommandPaletteProps {
  commands?: readonly Command[];
}

export function CommandPalette(props: CommandPaletteProps = {}) {
  let dialog!: HTMLDialogElement;
  let input!: HTMLInputElement;
  let opener: HTMLElement | null = null;
  const [query, setQuery] = createSignal("");
  const [activeIndex, setActiveIndex] = createSignal(0);
  const availableCommands = createMemo<readonly Command[]>(() => {
    if (props.commands) return props.commands;
    const registry = commandsForCurrentWorkspace();
    return registry.map((command) => ({
      ...command,
      keys: keyLabelsForCommand(command.id, registry).join(" · ") || undefined,
    }));
  });
  const visibleCommands = createMemo(() => {
    const term = query().trim().toLocaleLowerCase();
    return availableCommands().filter((command) => command.id !== "palette.open")
      .filter((command) => `${command.title} ${command.id}`.toLocaleLowerCase().includes(term));
  });

  // Arrow keys can move past the visible part of a long list: keep the active option in view.
  createEffect(() => {
    const id = visibleCommands().length > 0 ? `command-palette-option-${activeIndex()}` : null;
    if (id) document.getElementById(id)?.scrollIntoView?.({ block: "nearest" });
  });

  const open = () => {
    if (dialog.open) return;
    opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    setQuery("");
    setActiveIndex(0);
    dialog.showModal();
    input.focus();
  };

  const runActive = () => {
    const command = visibleCommands()[activeIndex()];
    if (!command) return;
    dialog.close();
    command.run();
  };

  const onKeyDown = (event: KeyboardEvent) => {
    const count = visibleCommands().length;
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      if (count === 0) return;
      event.preventDefault();
      const step = event.key === "ArrowDown" ? 1 : -1;
      setActiveIndex((index) => (index + step + count) % count);
    } else if (event.key === "Enter") {
      event.preventDefault();
      runActive();
    }
  };

  onMount(() => {
    const unregister = registerPaletteOpener(open);
    onCleanup(unregister);
  });

  return (
    <dialog
      class="command-palette"
      aria-labelledby="command-palette-title"
      onClose={() => {
        setQuery("");
        setActiveIndex(0);
        if (dialog.open) return;
        const activeElement = document.activeElement;
        const previous = opener;
        opener = null;
        if (previous?.isConnected && (activeElement === dialog || dialog.contains(activeElement))) {
          previous.focus();
        }
      }}
      ref={dialog}
    >
      <h2 id="command-palette-title">Command palette</h2>
      <label for="command-palette-query">Filter commands</label>
      <input
        id="command-palette-query"
        type="search"
        role="combobox"
        aria-autocomplete="list"
        aria-controls="command-palette-options"
        aria-expanded="true"
        aria-activedescendant={visibleCommands().length > 0 ? `command-palette-option-${activeIndex()}` : undefined}
        value={query()}
        onInput={(event) => {
          setQuery(event.currentTarget.value);
          setActiveIndex(0);
        }}
        onKeyDown={onKeyDown}
        ref={input}
      />
      <div id="command-palette-options" class="command-palette-options" role="listbox" aria-label="Commands">
        <Show when={visibleCommands().length > 0} fallback={<p class="command-palette-empty" role="status">No matching commands.</p>}>
          <For each={visibleCommands()}>
            {(command, index) => (
              <button
                id={`command-palette-option-${index()}`}
                class="command-palette-option"
                type="button"
                role="option"
                tabIndex={-1}
                aria-selected={activeIndex() === index()}
                onMouseEnter={() => setActiveIndex(index())}
                onClick={() => {
                  setActiveIndex(index());
                  runActive();
                }}
              >
                <span class="command-palette-title">{command.title}</span>
                <Show when={command.keys}><kbd>{command.keys}</kbd></Show>
              </button>
            )}
          </For>
        </Show>
      </div>
    </dialog>
  );
}
