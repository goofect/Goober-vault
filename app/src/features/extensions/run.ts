// Running an extension (D128). Whatever it proposes to write is listed and confirmed first.

import { errorText, host, type ExtensionEntrypoint, type ExtensionInfo, type ExtensionPatch } from "../../host";
import { setState, state } from "../../state/vault";
import { editorSessionFor } from "../editor/registry";
import { refreshExtensions } from "./registry";

const MAY: Record<string, string> = {
  read_notes: "read your notes",
  read_index: "query your notes",
  propose_patches: "propose changes to notes",
  register_command: "add commands",
  register_importer: "add importers",
  register_exporter: "add exporters",
};

const notice = (message: string) => setState({ notice: message, error: null });

async function guarded(run: () => Promise<void>) {
  try {
    await run();
  } catch (error) {
    setState("error", errorText(error));
  } finally {
    // What an extension reported belongs in the Problems panel at once.
    setState("problemsVersion", (version) => version + 1);
  }
}

export function setExtensionEnabled(extension: ExtensionInfo, enabled: boolean) {
  return guarded(async () => {
    const may = extension.capabilities.map((name) => MAY[name] ?? name).join(", ") || "nothing";
    if (enabled && !(await host.askYesNo(
      `Run code from "${extension.name}" ${extension.version} on this device? It may: ${may}.`,
      "Enable extension",
    ))) return;
    await host.extensionSetEnabled(extension.id, enabled);
    await refreshExtensions();
    notice(`${extension.name} is ${enabled ? "enabled" : "disabled"}.`);
  });
}

function describe(patch: ExtensionPatch): string {
  const ops = patch.ops.map((op) => {
    const { kind, key, value, block_id: block } = op as Record<string, unknown>;
    const where = typeof block === "string" ? ` in block ${block}` : "";
    if (kind === "task.toggle") return `toggle the task${where}`;
    if (kind === "property.remove") return `remove ${String(key)}${where}`;
    return `${kind === "property.add" ? "add" : "set"} ${String(key)} to ${JSON.stringify(value)}${where}`;
  });
  return `${patch.path}: ${ops.join("; ")}`;
}

/** A note with edits still in the editor is never patched underneath it. */
function unsaved(path: string): boolean {
  const status = state.vaultKey ? editorSessionFor(state.vaultKey, path)?.status().kind : undefined;
  return status !== undefined && status !== "clean";
}

async function command(extension: ExtensionInfo, entry: ExtensionEntrypoint, note: string | null) {
  const run = await host.extensionRunCommand(extension.id, entry.name, note);
  if (run.patches.length === 0) {
    notice(run.message ?? `${entry.title} finished.`);
    return;
  }
  const dirty = run.patches.find((patch) => unsaved(patch.path));
  if (dirty) throw new Error(`Save ${dirty.path} first. Nothing was changed.`);
  const lines = run.patches.map(describe).join("\n");
  // The changes come first and the extension's own text is cut, so it cannot push them out of sight.
  const message = run.message ? `\n\nMessage from the extension:\n${run.message.slice(0, 500)}` : "";
  if (!(await host.askYesNo(`Apply these changes?\n\n${lines}${message}`, entry.title))) return;
  const outcomes = await host.extensionApplyPatches(run.patches);
  const refused = outcomes.filter((outcome) => !outcome.saved);
  if (refused.length === 0) notice(`${entry.title}: ${outcomes.length} changed.`);
  else throw new Error(refused.map((outcome) => `${outcome.path}: ${outcome.message}`).join(" "));
}

async function importer(extension: ExtensionInfo, entry: ExtensionEntrypoint) {
  const file = await host.pickFile(entry.title, entry.accepts);
  if (!file) return;
  const notes = await host.extensionImportPlan(extension.id, entry.name, file);
  if (notes.length === 0) {
    notice(`${entry.title} found nothing to import.`);
    return;
  }
  const paths = notes.map((note) => note.path).join("\n");
  // The person sees only names here, and opening a note fetches what it links to, so a note
  // carrying note text out in a URL is called out.
  const web = notes.filter((note) => /https?:|src\s*=\s*["']?\/\/|\]\(\s*<?\/\//i.test(note.markdown));
  const warning = web.length === 0
    ? ""
    : `Warning: these notes contain web addresses. Opening them may send their text to a server:\n${web.map((note) => note.path).join("\n")}\n\n`;
  if (!(await host.askYesNo(`${warning}Create these notes?\n\n${paths}`, entry.title))) return;
  const created = await host.extensionImportApply(notes);
  notice(`${entry.title}: ${created.length} notes created.`);
}

async function exporter(extension: ExtensionInfo, entry: ExtensionEntrypoint, note: string | null) {
  if (!note) throw new Error("Open the note to export first.");
  const folder = await host.pickFolder("Choose a folder outside this vault to export into");
  if (!folder) return;
  const files = await host.extensionExport(extension.id, entry.name, note, folder);
  notice(`${entry.title}: ${files.length} files written.`);
}

export function runEntrypoint(extension: ExtensionInfo, entry: ExtensionEntrypoint, note: string | null) {
  return guarded(async () => {
    if (entry.kind === "command") await command(extension, entry, note);
    else if (entry.kind === "importer") await importer(extension, entry);
    else await exporter(extension, entry, note);
  });
}
