import { createSignal } from "solid-js";

const [cursorPosition, setCursorPosition] = createSignal<{ line: number; column: number } | null>(null);

export { cursorPosition, setCursorPosition };
