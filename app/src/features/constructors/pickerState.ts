// Kept apart from the picker so the component and its styles load on demand.
import { createSignal } from "solid-js";

interface OpenConstructorPickerOptions {
  schemaHints?: string[];
  onChoose?: (schemaId: string) => void;
}

interface PickerRequest {
  schemaHints: string[];
  onChoose?: (schemaId: string) => void;
}

export const [request, setRequest] = createSignal<PickerRequest | null>(null);

export function openConstructorPicker(options: OpenConstructorPickerOptions = {}) {
  setRequest({ schemaHints: [...(options.schemaHints ?? [])], onChoose: options.onChoose });
}
