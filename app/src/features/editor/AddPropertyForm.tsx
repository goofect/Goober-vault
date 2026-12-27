import { createSignal, For, Show } from "solid-js";

export type NewPropertyType = "text" | "number" | "boolean" | "date" | "link" | "list";
export type PropertyValueResult = { ok: true; value: unknown } | { ok: false; message: string };

const TYPE_LABELS: ReadonlyArray<readonly [NewPropertyType, string]> = [
  ["text", "Text"],
  ["number", "Number"],
  ["boolean", "Yes or no"],
  ["date", "Date"],
  ["link", "Link"],
  ["list", "List"],
];

const TRUE_WORDS = new Set(["yes", "true", "on", "1"]);
const FALSE_WORDS = new Set(["no", "false", "off", "0"]);

export function isCalendarDate(text: string): boolean {
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(text);
  if (!match) return false;
  const [year, month, day] = [Number(match[1]), Number(match[2]), Number(match[3])];
  const date = new Date(Date.UTC(year, month - 1, day));
  return date.getUTCFullYear() === year && date.getUTCMonth() === month - 1 && date.getUTCDate() === day;
}

/** Turns what the person typed into a value of the chosen type, or says why it does not fit. */
export function propertyValue(type: NewPropertyType, text: string): PropertyValueResult {
  const trimmed = text.trim();
  switch (type) {
    case "text":
      return { ok: true, value: trimmed };
    case "number": {
      const number = trimmed === "" ? Number.NaN : Number(trimmed);
      return Number.isFinite(number) ? { ok: true, value: number } : { ok: false, message: "Enter a number, such as 3 or 2.5." };
    }
    case "boolean": {
      const word = trimmed.toLowerCase();
      if (TRUE_WORDS.has(word)) return { ok: true, value: true };
      if (FALSE_WORDS.has(word)) return { ok: true, value: false };
      return { ok: false, message: "Choose yes or no." };
    }
    case "date":
      return isCalendarDate(trimmed) ? { ok: true, value: trimmed } : { ok: false, message: "Enter a date as year-month-day, such as 2026-12-21." };
    case "link": {
      const wrapped = /^\[\[([^[\]]+)\]\]$/.exec(trimmed);
      const target = wrapped ? wrapped[1].trim() : trimmed;
      if (target === "" || /[[\]\n\r]/.test(target)) return { ok: false, message: "Enter the name of one note." };
      return { ok: true, value: `[[${target}]]` };
    }
    case "list":
      return { ok: true, value: trimmed.split(",").map((item) => item.trim()).filter((item) => item !== "") };
  }
}

/** Why a property name cannot be used, or undefined when it can. */
export function propertyNameProblem(name: string, existing: readonly string[]): string | undefined {
  if (name === "") return "Enter a name for the property.";
  if (/[:[\]\n\r]/.test(name)) return "A name cannot contain a colon, square brackets, or a line break.";
  const lower = name.toLowerCase();
  if (existing.some((key) => key.toLowerCase() === lower)) return "This note already has a property with that name.";
  return undefined;
}

interface Props {
  /** Names the note already has, in any letter case. */
  existing: readonly string[];
  disabled: boolean;
  onAdd(key: string, value: unknown): Promise<boolean>;
}

/** Adds a property of any name to the open note. The person chooses the type; the app never guesses it. */
export function AddPropertyForm(props: Props) {
  const [name, setName] = createSignal("");
  const [type, setType] = createSignal<NewPropertyType>("text");
  const [text, setText] = createSignal("");
  const [problem, setProblem] = createSignal("");
  const [pending, setPending] = createSignal(false);

  async function submit(event: Event) {
    event.preventDefault();
    if (props.disabled || pending()) return;
    const key = name().trim();
    const nameError = propertyNameProblem(key, props.existing);
    if (nameError) return setProblem(nameError);
    const value = propertyValue(type(), text());
    if (!value.ok) return setProblem(value.message);
    setProblem("");
    setPending(true);
    try {
      if (await props.onAdd(key, value.value)) {
        setName("");
        setText("");
      }
    } finally {
      setPending(false);
    }
  }

  const disabled = () => props.disabled || pending();
  return (
    <form class="property-inspector-add-form" aria-label="Add any property" onSubmit={(event) => void submit(event)}>
      <input
        type="text"
        aria-label="Property name"
        placeholder="Name"
        value={name()}
        disabled={disabled()}
        onInput={(event) => setName(event.currentTarget.value)}
      />
      <select
        aria-label="Property type"
        value={type()}
        disabled={disabled()}
        onChange={(event) => {
          const next = event.currentTarget.value as NewPropertyType;
          setType(next);
          setText(next === "boolean" ? "yes" : "");
          setProblem("");
        }}
      >
        <For each={TYPE_LABELS}>{([value, label]) => <option value={value}>{label}</option>}</For>
      </select>
      <Show
        when={type() === "boolean"}
        fallback={
          <input
            type="text"
            aria-label="Property value"
            placeholder={type() === "list" ? "One, two, three" : type() === "link" ? "Note name" : "Value"}
            value={text()}
            disabled={disabled()}
            onInput={(event) => setText(event.currentTarget.value)}
          />
        }
      >
        <select
          aria-label="Property value"
          value={text()}
          disabled={disabled()}
          onChange={(event) => setText(event.currentTarget.value)}
        >
          <option value="yes">Yes</option>
          <option value="no">No</option>
        </select>
      </Show>
      <button type="submit" disabled={disabled()}>Add</button>
      <Show when={problem()}><span role="alert" class="property-inspector-message">{problem()}</span></Show>
    </form>
  );
}
