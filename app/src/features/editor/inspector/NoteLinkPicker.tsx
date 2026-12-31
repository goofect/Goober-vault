import { createEffect, createResource, createSignal, For, on, Show } from "solid-js";
import { host, type LinkSuggestion } from "../../../host";
import { propertyValue } from "../AddPropertyForm";
import { plainLinks } from "../properties";
import { composing } from "../../../ime";

export interface NoteLinkPickerProps {
  path: string;
  field: string;
  value: string;
  label: string;
  inputId: string;
  disabled: boolean;
  openOnEmpty?: boolean;
  suggestionLimit?: number;
  onChoose: (value: string) => unknown;
  /** Says why text typed into the box was not saved. */
  onUnsaved: (why: string) => void;
}

export function NoteLinkPicker(props: NoteLinkPickerProps) {
  const [query, setQuery] = createSignal<string | null>(null);
  const [selected, setSelected] = createSignal<string | null>(null);
  const [choosing, setChoosing] = createSignal(false);
  const [suggestions] = createResource(
    () => [props.path, props.field, query()?.trim() ?? "", props.openOnEmpty === true && query() !== null] as const,
    ([path, field, search, open]) => search || open
      ? (props.openOnEmpty
        ? host.linkSuggestForProperty(path, field, search, props.suggestionLimit ?? 12)
        : host.linkSuggestForNote(path, field, search, props.suggestionLimit ?? 12)).catch(() => [] as LinkSuggestion[])
      : Promise.resolve([] as LinkSuggestion[]),
    { initialValue: [] as LinkSuggestion[] },
  );
  // `.latest` never suspends; reading the resource itself would take the workspace off the page.
  const matches = () => suggestions.latest;
  createEffect(on(() => props.value, () => setSelected(null), { defer: true }));
  const listId = `property-link-options-${props.inputId}`;
  let picker!: HTMLDivElement;

  function wikilink(suggestion: LinkSuggestion, matches: LinkSuggestion[]): string {
    if (suggestion.concept) return `[[${suggestion.concept}|${suggestion.alias ?? suggestion.title}]]`;
    const sameTitle = matches.filter((match) => match.title.toLocaleLowerCase() === suggestion.title.toLocaleLowerCase()).length;
    const name = props.openOnEmpty || sameTitle > 1 ? suggestion.path.replace(/\.md$/i, "") : suggestion.title;
    return `[[${name}${suggestion.alias ? `|${suggestion.alias}` : ""}]]`;
  }

  const choose = (suggestion: LinkSuggestion) => save(wikilink(suggestion, matches()));

  /** Enter with no note to pick links to the name as typed, as the add form does. */
  function linkTyped() {
    const typed = query()?.trim();
    if (!typed) return;
    if (typed === plainLinks(props.value)) return void setQuery(null);
    const read = propertyValue("link", typed);
    if (read.ok) void save(read.value as string);
    else props.onUnsaved(read.message);
  }

  /** Text that was typed and not picked is no value: a saved link shows again, and the person
   *  is told. An empty box for a new link keeps the text, to be picked from. */
  function leave(event: FocusEvent & { currentTarget: HTMLElement }) {
    const typed = query()?.trim();
    if (typed === undefined || choosing()) return;
    // The focus is on a suggestion, or only the window lost it.
    if (picker.contains(event.relatedTarget as Node | null) || document.activeElement === event.currentTarget) return;
    if (props.value === "" && typed === "") return;
    if (props.value !== "") setQuery(null);
    if (typed === plainLinks(props.value)) return;
    props.onUnsaved(typed === ""
      ? "an emptied box does not remove a link. Use Edit YAML."
      : `no note was picked for “${typed}”. Pick one from the list, or press Enter if none matches.`);
  }

  async function save(link: string) {
    if (props.disabled || choosing()) return;
    setChoosing(true);
    // A suggestion may have the focus, and the list goes.
    if (picker.contains(document.activeElement)) document.getElementById(props.inputId)?.focus();
    setSelected(link);
    setQuery(null);
    try {
      if (await props.onChoose(link) === false) setSelected(null);
    } finally {
      setChoosing(false);
    }
  }

  return (
    <div ref={picker} class="property-inspector-link-picker">
      <input
        id={props.inputId}
        class="property-inspector-control"
        type="text"
        role="combobox"
        aria-label={props.label}
        aria-autocomplete="list"
        aria-expanded={matches().length > 0}
        aria-controls={listId}
        data-empty-slot={props.openOnEmpty ? "true" : undefined}
        value={query() ?? plainLinks(selected() ?? props.value)}
        title={plainLinks(props.value) === props.value ? undefined : props.value}
        disabled={props.disabled}
        onFocus={() => {
          if (props.openOnEmpty && query() === null && props.value === "") setQuery("");
        }}
        onInput={(event) => {
          setSelected(null);
          setQuery(event.currentTarget.value);
        }}
        onBlur={leave}
        onKeyDown={(event) => {
          if (composing(event)) return;
          if (event.key === "ArrowDown") {
            event.preventDefault();
            document.getElementById(listId)?.querySelector<HTMLButtonElement>("button")?.focus();
          } else if (event.key === "Enter" && !suggestions.loading) {
            event.preventDefault();
            if (matches()[0]) void choose(matches()[0]);
            else linkTyped();
          } else if (event.key === "Escape") {
            setQuery(null);
          }
        }}
      />
      <Show when={matches().length > 0}>
        <ul class="property-inspector-link-options" id={listId} role="listbox" aria-label={`${props.label} suggestions`}>
          <For each={matches()}>{(suggestion) => (
            <li>
              <button
                type="button"
                role="option"
                tabIndex={-1}
                disabled={props.disabled}
                aria-selected="false"
                onMouseDown={(event) => event.preventDefault()}
                onBlur={leave}
                onKeyDown={(event) => {
                  if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
                  event.preventDefault();
                  const options = [...(document.getElementById(listId)?.querySelectorAll<HTMLButtonElement>('[role="option"]') ?? [])];
                  const index = options.indexOf(event.currentTarget);
                  if (event.key === "ArrowUp" && index === 0) {
                    document.getElementById(props.inputId)?.focus();
                    return;
                  }
                  options[Math.max(0, Math.min(index + (event.key === "ArrowDown" ? 1 : -1), options.length - 1))]?.focus();
                }}
                onClick={() => choose(suggestion)}
              >
                <span>{suggestion.concept ? suggestion.alias ?? suggestion.title : suggestion.label ?? suggestion.alias ?? suggestion.title}</span>
                {suggestion.concept
                  ? <span class="property-inspector-muted">{suggestion.label}</span>
                  : props.openOnEmpty
                  ? suggestion.alias
                    ? <span class="property-inspector-muted">{suggestion.label ? suggestion.path : suggestion.title}</span>
                    : suggestion.path.includes("/")
                      ? <span class="property-inspector-muted">{suggestion.path.slice(0, suggestion.path.lastIndexOf("/"))}</span>
                      : null
                  : <span class="property-inspector-muted">{suggestion.path}</span>}
              </button>
            </li>
          )}</For>
        </ul>
      </Show>
    </div>
  );
}
