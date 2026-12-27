import { createUniqueId, For } from "solid-js";
import { CloseIcon } from "../icons";
import { IconButton } from "../icons/IconButton";

/** A list of names: each with a button that takes it out, and a field that adds one. */
export function NameList(props: {
  label: string;
  values: string[];
  options: string[];
  change: (values: string[]) => void;
}) {
  const id = createUniqueId();
  const add = (input: HTMLInputElement) => {
    const name = input.value.trim();
    input.value = "";
    if (name && !props.values.includes(name)) props.change([...props.values, name]);
  };
  return (
    <div class="relation-field">
      <label for={id}>{props.label}</label>
      <ul class="relation-names" aria-label={props.label}>
        <For each={props.values}>{(value) => (
          <li>
            <span>{value}</span>
            <IconButton
              label={`Remove ${value} from ${props.label}`}
              icon={CloseIcon}
              press={() => props.change(props.values.filter((other) => other !== value))}
            />
          </li>
        )}</For>
      </ul>
      <input
        id={id}
        list={`${id}-options`}
        autocomplete="off"
        placeholder="Add…"
        onKeyDown={(event) => {
          if (event.key !== "Enter") return;
          event.preventDefault();
          add(event.currentTarget);
        }}
        onChange={(event) => add(event.currentTarget)}
      />
      <datalist id={`${id}-options`}>
        <For each={props.options.filter((option) => !props.values.includes(option))}>{(option) => <option value={option} />}</For>
      </datalist>
    </div>
  );
}
