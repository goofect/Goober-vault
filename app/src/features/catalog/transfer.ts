// Import, Obsidian export and workspace backup. Each is one action that asks for a
// folder, runs in the core and leaves a report; none asks for a name or a save.

import { errorText, host } from "../../host";
import { openFolder, setState, state } from "../../state/vault";
import { showTransfer, type TransferResult } from "./catalog";

const stamp = () => new Date().toISOString().slice(0, 19).replace(/[:T]/g, "-");
const join = (folder: string, name: string) => `${folder.replace(/[\\/]+$/, "")}/${name}`;

function summary(r: TransferResult): string {
  const parts = [`${r.copied.length} copied`];
  if (r.renamed.length) parts.push(`${r.renamed.length} renamed`);
  if (r.skipped.length) parts.push(`${r.skipped.length} skipped`);
  return `${r.title} finished: ${parts.join(", ")}.`;
}

/** Shows the report, and says plainly when a copy did not match its source. */
function finish(result: TransferResult) {
  showTransfer(result);
  if (result.mismatched.length > 0) {
    setState("error", `${result.title}: ${result.mismatched.length} files did not match their source and were not kept.`);
  } else {
    setState({ error: null, notice: summary(result) });
  }
}

async function guarded(run: () => Promise<TransferResult | null>) {
  try {
    const result = await run();
    if (result) finish(result);
    return result;
  } catch (e) {
    setState("error", errorText(e));
    return null;
  }
}

/** Copies another vault into a folder. The source is only read, never changed. */
export async function importVault() {
  const result = await guarded(async () => {
    const source = await host.pickFolder("Choose the vault to import (it is only read)");
    if (!source) return null;
    const destination = await host.pickFolder("Choose an empty folder to import into");
    if (!destination) return null;
    const r = await host.vaultImport(source, destination);
    return { title: "Import", destination, copied: r.copied, skipped: r.skipped, renamed: r.renamed, mismatched: r.mismatched };
  });
  if (result && result.mismatched.length === 0) await openFolder(result.destination);
}

/** Markdown notes only, as they are written, without the app's own data. */
export async function exportObsidian() {
  if (!state.info) return;
  await guarded(async () => {
    const destination = await host.pickFolder("Choose a folder outside this vault to export into");
    if (!destination) return null;
    const r = await host.vaultExportObsidian(destination);
    return { title: "Export", destination, copied: r.copied, skipped: r.skipped, renamed: r.renamed, mismatched: r.mismatched };
  });
}

/** The app's own data with a checked manifest. Unsaved drafts are an opt-in item (D61). */
export async function backupWorkspace(withDrafts = false) {
  if (!state.info) return;
  await guarded(async () => {
    const parent = await host.pickFolder("Choose where to keep the backup");
    if (!parent) return null;
    const destination = join(parent, `Workspace backup ${stamp()}`);
    const r = await host.vaultBackupWorkspace(destination, {
      data_model: true,
      catalog: true,
      themes_and_rules: true,
      views: true,
      layouts_and_keymap: true,
      migrations_and_contexts: true,
      yrs_logs: true,
      drafts: withDrafts,
    });
    return {
      title: "Backup",
      destination,
      copied: r.files.map((f) => f.path),
      skipped: [],
      renamed: [],
      mismatched: [],
    };
  });
}

/** Restores unsaved drafts from a backup of this same vault, after asking. Drafts already
 * on this device are kept; the backup only fills in missing ones. */
export async function restoreDrafts() {
  if (!state.info) return;
  try {
    const backup = await host.pickFolder("Choose a workspace backup of this vault");
    if (!backup) return;
    const preview = await host.vaultRestoreDrafts(backup, false);
    if (preview.status !== "confirmation_required") return;
    if (preview.drafts === 0) {
      setState({ error: null, notice: "That backup holds no unsaved drafts." });
      return;
    }
    const yes = await host.askYesNo(
      `Restore ${preview.drafts} unsaved drafts from this backup? Drafts already on this device are kept.`,
      "Restore unsaved drafts",
    );
    if (!yes) return;
    const done = await host.vaultRestoreDrafts(backup, true);
    if (done.status !== "restored") return;
    const kept = done.kept.length ? `, ${done.kept.length} kept as they were` : "";
    setState({ error: null, notice: `Restored ${done.restored.length} unsaved drafts${kept}.` });
  } catch (e) {
    setState("error", errorText(e));
  }
}
