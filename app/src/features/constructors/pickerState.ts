// Kept apart from the picker so the component and its styles load on demand.
import { createSignal } from "solid-js";

interface OpenConstructorPickerOptions {
  schemaHints?: string[];
  schemaId?: string;
  title?: string;
  onCreate?: (schemaId: string, title: string) => Promise<void> | void;
  onCreatePlainNote?: () => Promise<void> | void;
}

interface PickerRequest {
  schemaHints: string[];
  schemaId?: string;
  title: string;
  onCreate?: (schemaId: string, title: string) => Promise<void> | void;
  onCreatePlainNote?: () => Promise<void> | void;
}

export const [request, setRequest] = createSignal<PickerRequest | null>(null);

export function openConstructorPicker(options: OpenConstructorPickerOptions = {}) {
  setRequest({
    schemaHints: [...(options.schemaHints ?? [])],
    schemaId: options.schemaId,
    title: options.title ?? "",
    onCreate: options.onCreate,
    onCreatePlainNote: options.onCreatePlainNote,
  });
}
