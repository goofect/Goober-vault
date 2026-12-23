import { createEffect, createResource, createSignal, For, on, Show } from "solid-js";
import { host, type LinkSuggestion } from "../../../host";
import { plainLinks } from "../properties";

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

  function wikilink(suggestion: LinkSuggestion, matches: LinkSuggestion[]): string {
    if (suggestion.concept) return `[[${suggestion.concept}|${suggestion.alias ?? suggestion.title}]]`;
    const sameTitle = matches.filter((match) => match.title.toLocaleLowerCase() === suggestion.title.toLocaleLowerCase()).length;
    const name = props.openOnEmpty || sameTitle > 1 ? suggestion.path.replace(/\.md$/i, "") : suggestion.title;
    return `[[${name}${suggestion.alias ? `|${suggestion.alias}` : ""}]]`;
  }

  async function choose(suggestion: LinkSuggestion) {
    if (props.disabled || choosing()) return;
    const link = wikilink(suggestion, matches());
    setSelected(link);
    setQuery(null);
    setChoosing(true);
    try {
      if (await props.onChoose(link) === false) setSelected(null);
    } finally {
      setChoosing(false);
    }
  }

  return (
    <div class="property-inspector-link-picker">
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
        disabled={props.disabled || choosing()}
        onFocus={() => {
          if (props.openOnEmpty && query() === null && props.value === "") setQuery("");
        }}
        onInput={(event) => {
          setSelected(null);
          setQuery(event.currentTarget.value);
        }}
        onKeyDown={(event) => {
          if (event.key === "ArrowDown") {
            event.preventDefault();
            document.getElementById(listId)?.querySelector<HTMLButtonElement>("button")?.focus();
          } else if (event.key === "Enter" && !suggestions.loading && matches()[0]) {
            event.preventDefault();
            choose(matches()[0]);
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
                disabled={props.disabled || choosing()}
                aria-selected="false"
                onMouseDown={(event) => event.preventDefault()}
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
