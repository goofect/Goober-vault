import { createSignal } from "solid-js";

const [cursorPosition, setCursorPosition] = createSignal<{ path: string; line: number; column: number } | null>(null);

export { cursorPosition, setCursorPosition };
