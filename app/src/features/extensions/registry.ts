// The palette entries extensions add. What running one does loads on demand (`run.ts`).

import { createSignal } from "solid-js";
import { host, type ExtensionInfo } from "../../host";
import { matchesKeymapWhen, type KeymapFocusContext } from "../../keymapWhen";

const [installed, setInstalled] = createSignal<ExtensionInfo[]>([]);
export { installed };

/** Reads what the open vault holds. A folder switch or a failure leaves the list empty. */
export async function refreshExtensions() {
  try {
    setInstalled((await host.extensionsList()) ?? []);
  } catch {
    setInstalled([]);
  }
}

export function clearExtensions() {
  setInstalled([]);
}

const load = () => import("./run");

/** Every palette ID an installed extension can add, for keymap diagnostics. */
export function extensionCommandIds(): string[] {
  return installed().flatMap((extension) => [
    `extension.enable.${extension.id}`,
    `extension.disable.${extension.id}`,
    ...extension.entrypoints.map((entry) => `ext.${extension.id}.${entry.name}`),
  ]);
}

/** `note` is read when a command runs, so it names what has focus then. */
export function extensionCommands(context: () => KeymapFocusContext, note: () => string | null) {
  return installed().flatMap((extension) => {
    const toggle = {
      id: `extension.${extension.enabled ? "disable" : "enable"}.${extension.id}`,
      title: `${extension.enabled ? "Disable" : "Enable"} extension: ${extension.name}`,
      run: () => void load().then((run) => run.setExtensionEnabled(extension, !extension.enabled)),
    };
    if (!extension.enabled) return [toggle];
    return [toggle, ...extension.entrypoints
      .filter((entry) => entry.when === null || matchesKeymapWhen(entry.when, context()))
      .map((entry) => ({
        id: `ext.${extension.id}.${entry.name}`,
        title: entry.category ? `${entry.category}: ${entry.title}` : entry.title,
        run: () => {
          const focused = note();
          void load().then((run) => run.runEntrypoint(extension, entry, focused));
        },
      }))];
  });
}
