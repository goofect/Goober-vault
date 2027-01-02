// Every action is a named command with an optional key. The palette lists this registry.

import { lastRename, newFolder, newNote, lastTrashed, selected, setRenaming, trash, undoRename, undoTrash } from "./features/file-tree/actions";
import { backupWorkspace, exportObsidian, importVault, restoreDrafts } from "./features/catalog";
import { setSidebarHidden, toggleSidebar } from "./features/sidebar/sidebarState";
import { openCommandPalette } from "./features/commands/paletteState";
import { openLibrary, toggleLibrary } from "./features/library/state";
import { openConstructorCreation } from "./features/constructors/actions";
import { openDefineRelation, openDefineType, setCoverageRequest } from "./features/definitions/dialogState";
import { setInsertViewOpen } from "./features/views/insertViewState";
import { refreshViews, viewList } from "./features/views/viewList";
import { setShownCanvas } from "./features/canvas/shownCanvas";
import { extensionCommandIds, extensionCommands, refreshExtensions } from "./features/extensions/registry";
import { editorSessionFor } from "./features/editor/registry";
import { liveBlockEnd } from "./features/rules/noteRuleStyles";
import { createAndOpenFolder, pickAndOpenFolder, setState, state } from "./state/vault";
import { toggleDensity, toggleLightDark } from "./state/appearance";
import { toggleGuard, type Guard } from "./state/guards";
import { togglePaused } from "./features/theme/backdropMotion";
import { toggleIconNames } from "./state/iconNames";
import { statusMenu } from "./features/metrics/StatusBar";
import { errorText, host, type KeymapDiagnostic, type ZoomChange } from "./host";
import { viewAt } from "./features/editor/viewAt";
import { openMenu } from "./features/file-tree/ContextMenu";
import { focusNextPart } from "./features/commands/regions";
import type { BlockMenuRequest } from "./features/editor/extensions";
import type { CellMenuRequest } from "./features/editor/tableWidget";
import { openTrash } from "./features/trash/openTrash";
import { bringPanelForward, panelsClosed, reopenPanels } from "./features/workspace/panelsOnScreen";
import { toggleFill, toggleFold, toggleSide } from "./features/workspace/filledSpace";
import { arrangeOpen, editLayoutJson, LAYOUT_EDITOR, toggleArrange } from "./features/arrange/arrangeState";
import { openSettings } from "./features/settings/settingsState";
import { openLookPanel, styleSpace } from "./features/looks/looks";
import { chooseFoldersFor } from "./features/folders/noteFolders";
import type { PageCommand } from "./features/pages/notePages";
import { goBack, goForward } from "./features/history/noteHistory";
import { toggleNoteBar } from "./features/workspace/layoutSetting";
import { drawnTheme } from "./features/theme/apply";
import { chooseTheme, themeList } from "./features/theme/themeChoice";
import { openThemeEditor } from "./features/theme/editorOpen";
import { placeStatus, resetStatus, toggleStatusPart } from "./features/metrics/statusSetting";
import { canReopenTab, closeTab, openTabs, reopenTab, shiftTab, stepTab } from "./features/tabs/tabState";
import { keymapSpecificity, matchesKeymapWhen, type KeymapFocusContext } from "./keymapWhen";
import { composing } from "./ime";

export interface Command {
  id: string;
  title: string;
  /** "Mod" is Cmd on macOS and Ctrl elsewhere. */
  keys?: string;
  /** Only moves the focus, so its key works while typing in a field too. */
  anywhere?: boolean;
  run: () => void;
}

const isMac = navigator.platform.toLowerCase().includes("mac");

function focus(selector: string) {
  document.querySelector<HTMLElement>(selector)?.focus();
}

function showSearch() {
  bringPanelForward("search");
  focus(".search-field");
}

/** One command for the left side: a declared layout folds its left dock, and the plain window
 *  hides its sidebar. */
function toggleLeftSide() {
  if (state.layoutRegistry?.layouts.some((layout) => layout.spec.id === state.activeLayoutId)) toggleSide("left");
  else toggleSidebar();
}

/** The status bar's own menu, for the keyboard and for a hidden bar. */
function openStatusMenu() {
  if (!state.vaultKey) return;
  // Beside the bar, wherever it is; at the bottom when it is hidden.
  const bar = document.querySelector('[data-part="statusbar"]')?.getBoundingClientRect();
  const y = bar?.height ? (bar.top < window.innerHeight / 2 ? bar.bottom : bar.top) : window.innerHeight - 16;
  openMenu(16, y, statusMenu(-1));
}

/** The list's own panel when the layout has one, or else its tab in the sidebar. */
function showSidebarView(sidebarView: "tags" | "outline") {
  if (bringPanelForward(sidebarView)) {
    focus(`[data-side-panel="${sidebarView}"] :is([aria-current], button)`);
    return;
  }
  setState({ sidebarView, query: "", hits: [] });
  setSidebarHidden(false);
  // A declared layout folds its docks on its own flag, not on the sidebar's.
  document.querySelector(".sidebar")?.closest("[data-folded]")
    ?.querySelector<HTMLElement>("[data-part=dock-fold]")?.click();
  focus('.sidebar-view[aria-selected="true"]');
}

/** Switches the vault's own stylesheet; with no answer given, to what it is not now. */
function switchFreeFormCss(wanted?: boolean) {
  if (!state.info) return;
  import("./features/theme/freeFormCss").then(async (css) => {
    const enabled = wanted ?? !css.freeFormCssOn();
    const loaded = await css.setFreeFormCssEnabled(enabled);
    setState("notice", loaded.safe_start
      ? "Free-form CSS applies after a normal start. This is a safe start."
      : enabled
        ? `Free-form CSS is on for this device. It comes from .notes-app/themes/free-form.css. ${isMac ? "Cmd" : "Ctrl"}, Alt, Shift and Backspace turn it off.`
        : "Free-form CSS is off for this device.");
  }).catch((error: unknown) => setState("error", `Free-form CSS could not be switched: ${errorText(error)}`));
}

function switchGuard(guard: Guard) {
  const on = toggleGuard(guard);
  const what = guard === "focus" ? "The focus outline is" : "Reduced motion is";
  setState("notice", on ? `${what} kept, whatever your own CSS says.` : `${what} left to your own CSS on this device.`);
}

function zoom(change: ZoomChange) {
  host.windowZoom(change).catch((error: unknown) => {
    setState("error", `Zoom could not be saved: ${errorText(error)}`);
  });
}

function focusedNotePath(element: Element | null): string | null {
  // A pane that shows one note marks it; anywhere else the focused note is the open one.
  return element?.closest<HTMLElement>("[data-note-path]")?.dataset.notePath ?? state.current;
}

function styleNote() {
  if (state.readOnly) return;
  const note = focusedNotePath(document.activeElement);
  if (note) openLookPanel(note);
  else setState("notice", "Open a note first.");
}

/** Asks the editor that has the note to add a page. */
function askForPage(action: PageCommand["action"]) {
  if (state.readOnly) return;
  const path = focusedNotePath(document.activeElement);
  if (path) window.dispatchEvent(new CustomEvent<PageCommand>("note:page", { detail: { path, action } }));
  else setState("notice", "Open a note first.");
}

function chooseFolders() {
  if (state.readOnly) return;
  const note = focusedNotePath(document.activeElement);
  if (note) chooseFoldersFor(note);
  else setState("notice", "Open a note first.");
}

/** Shows or hides the card with the note's properties. A note with a panel beside it has no card. */
function toggleProperties() {
  const note = focusedNotePath(document.activeElement);
  if (note) window.dispatchEvent(new CustomEvent("note:properties", { detail: note }));
  else setState("notice", "Open a note first.");
}

function styleThisSpace() {
  if (state.readOnly) return;
  const spaces = [...document.querySelectorAll<HTMLElement>("[data-part='space']")];
  const used = document.activeElement?.closest<HTMLElement>("[data-part='space']")
    ?? spaces.find((space) => space.classList.contains("dv-active-group"));
  styleSpace((used ?? spaces[0])?.dataset.spaceId);
}

function fillProperties() {
  const note = focusedNotePath(document.activeElement);
  const fill = [...document.querySelectorAll<HTMLElement>(".record-panel .property-inspector-fill")]
    .find((button) => button.closest<HTMLElement>("[data-note-path]")?.dataset.notePath === note);
  if (fill) fill.click();
  else setState("notice", "No empty properties to fill in for this note.");
}

function makeTypeFromNote() {
  if (state.readOnly) return;
  const note = focusedNotePath(document.activeElement);
  if (note) openDefineType(note);
  else setState("notice", "Open a note first.");
}

/** The saved, indexed block under the cursor of the focused editor, or null after a notice says why. */
async function blockAtCursor() {
  const notice = (message: string) => { setState("notice", message); return null; };
  const view = viewAt(document.activeElement);
  // Embedded notes have their own views; only the pane's own text names this note's lines.
  const path = view?.dom.parentElement?.classList.contains("editor-surface")
    ? view.dom.closest<HTMLElement>("[data-note-path]")?.dataset.notePath
    : undefined;
  const session = path && state.vaultKey ? editorSessionFor(state.vaultKey, path) : undefined;
  if (!view || !path || !session) return notice("Put the cursor in a note's text first.");
  const line = view.state.doc.lineAt(view.state.selection.main.head).number;

  await session.save();
  if (session.dirty || session.status().kind !== "clean") return notice("The note must be saved first.");
  const { revision, blocks } = await host.noteBlocks(path);
  if (revision.hash !== session.baseRevision?.hash) return notice("The note is still being indexed. Try again.");
  const parse = session.live?.parse() ?? null;
  const block = blocks.filter((candidate) => candidate.line <= line).reverse().find((candidate) =>
    candidate.line === line || (liveBlockEnd(parse, view.state.doc, candidate.line, candidate.kind) ?? 0) >= line);
  if (!block) return notice("Put the cursor on the first line of a block.");
  return { view, path, session, revision, block };
}

/** Writes a portable anchor for the block under the cursor of the focused editor. */
async function makeBlockPortable() {
  const found = await blockAtCursor();
  if (!found) return;
  const { path, session, revision, block } = found;
  if (!block.can_make_portable) return setState("notice", "This block already has an anchor or cannot take one.");
  const result = await host.blockMakePortable(path, revision, block.block.block_id);
  if (result.outcome !== "saved") return setState("notice", "The file changed on disk. Nothing was written.");
  if (!session.dirty && session.status().kind === "clean") await session.reloadFromDisk();
}

/** D80: turns the block under the cursor into a note of its own and leaves an embed behind. */
async function extractBlockToNote() {
  const found = await blockAtCursor();
  if (!found) return;
  const { view, session, revision, block } = found;
  // Loaded on demand, so the dialog and its text stay out of the entry bundle.
  const { openExtractDialog, suggestedTitle } = await import("./features/extract/extractState");
  openExtractDialog({
    source: block.block,
    expectedSource: revision,
    title: suggestedTitle(view.state.doc.line(block.line).text),
    onExtracted: async () => {
      if (!session.dirty && session.status().kind === "clean") await session.reloadFromDisk();
    },
  });
}

/** What had focus when the palette opened; extension `when` clauses are about it. */
let paletteFocus: Element | null = null;

function openPalette(mode: "commands" | "notes" = "commands") {
  paletteFocus = document.activeElement;
  // Extensions and saved views added or removed since the last look show up here.
  void refreshExtensions();
  void refreshViews();
  openCommandPalette(mode);
}

export const commands: Command[] = [
  { id: "palette.open", title: "Open command palette", keys: "Mod+P", run: () => openPalette() },
  { id: "note.open", title: "Go to note", keys: "Mod+K", run: () => { if (state.info) openPalette("notes"); } },
  { id: "note.back", title: "Go back", keys: "Mod+Alt+ArrowLeft", run: goBack },
  { id: "note.forward", title: "Go forward", keys: "Mod+Alt+ArrowRight", run: goForward },
  { id: "tab.close", title: "Close this note", keys: "Mod+W", run: () => closeTab() },
  { id: "tab.reopen", title: "Reopen the last closed note", keys: "Mod+Shift+T", run: reopenTab },
  { id: "tab.next", title: "Next tab", keys: isMac ? "Mod+Shift+]" : "Mod+PageDown", run: () => stepTab(1) },
  { id: "tab.previous", title: "Previous tab", keys: isMac ? "Mod+Shift+[" : "Mod+PageUp", run: () => stepTab(-1) },
  { id: "tab.move_right", title: "Move this tab right", keys: "Mod+Shift+PageDown", run: () => shiftTab(1) },
  { id: "tab.move_left", title: "Move this tab left", keys: "Mod+Shift+PageUp", run: () => shiftTab(-1) },
  { id: "open-folder", title: "Open folder", keys: "Mod+O", run: () => void pickAndOpenFolder() },
  { id: "create-folder", title: "Create folder and open it", run: () => void createAndOpenFolder() },
  { id: "search", title: "Search the folder", keys: "Mod+Shift+F", run: showSearch },
  { id: "focus-files", title: "Go to files", keys: "Mod+Shift+E", run: () => focus(".tree") },
  { id: "focus-note", title: "Focus the open note", keys: "Mod+Shift+N", run: () => focus(".cm-content") },
  { id: "focus-next-part", title: "Go to the next part of the window", keys: "F6", anywhere: true, run: () => focusNextPart(1) },
  { id: "focus-previous-part", title: "Go to the previous part of the window", keys: "Shift+F6", anywhere: true, run: () => focusNextPart(-1) },
  { id: "toggle-sidebar", title: "Show or hide the left side", keys: "Mod+\\", run: toggleLeftSide },
  { id: "panel.reopen", title: "Reopen closed panels", run: reopenPanels },
  { id: "show-tags", title: "Show tags", run: () => showSidebarView("tags") },
  { id: "show-outline", title: "Show outline", run: () => showSidebarView("outline") },
  { id: "settings.open", title: "Settings", keys: "Mod+,", run: () => openSettings() },
  { id: "toggle-theme", title: "Switch light and dark", keys: "Mod+Shift+H", run: toggleLightDark },
  // Not under `theme.`, which is where the themes to choose from are listed.
  { id: "edit-theme", title: "Edit theme", run: openThemeEditor },
  { id: "toggle-density", title: "Toggle compact density", run: toggleDensity },
  { id: "css.free_form.toggle", title: "Free-form CSS: on or off", run: () => switchFreeFormCss() },
  { id: "css.free_form.enable", title: "Turn on free-form CSS", run: () => switchFreeFormCss(true) },
  { id: "css.free_form.disable", title: "Turn off free-form CSS", run: () => switchFreeFormCss(false) },
  { id: "guard.focus.toggle", title: "Keep the focus outline over your own CSS: on or off", run: () => switchGuard("focus") },
  { id: "guard.motion.toggle", title: "Keep reduced motion over your own CSS: on or off", run: () => switchGuard("motion") },
  {
    id: "view.background.toggle",
    title: "Pause or play the live background",
    run: () => setState("notice", togglePaused() ? "Live backgrounds are paused on this device." : "Live backgrounds play on this device."),
  },
  {
    id: "view.icon_names.toggle",
    title: "Show icon names: on or off",
    run: () => setState("notice", toggleIconNames() ? "Icon names are shown." : "Icon names are hidden."),
  },
  { id: "zoom-in", title: "Zoom in", keys: "Mod+=", run: () => zoom("in") },
  { id: "zoom-out", title: "Zoom out", keys: "Mod+-", run: () => zoom("out") },
  { id: "zoom-reset", title: "Reset zoom", keys: "Mod+0", run: () => zoom("reset") },
  { id: "new-note", title: "New note", keys: "Mod+N", run: () => { if (state.info) void newNote(); } },
  { id: "new-folder", title: "New folder", keys: "Mod+Shift+D", run: () => { if (state.info) void newFolder(); } },
  {
    id: "rename",
    title: "Rename or move",
    keys: "F2",
    run: () => {
      const e = selected();
      if (!e) return;
      setState("cursor", e.path);
      setRenaming(e.path);
    },
  },
  {
    id: "trash",
    title: "Move to trash",
    run: () => {
      const e = selected();
      if (e) void trash(e.path);
    },
  },
  { id: "show-trash", title: "Show trash", run: () => { if (state.info) openTrash(); } },
  { id: "note.properties", title: "Go to this note's properties", run: toggleProperties },
  { id: "note.page.add", title: "Add a page to this note", run: () => askForPage("add") },
  { id: "note.page.break", title: "Start a new page here", run: () => askForPage("split") },
  { id: "note.folders", title: "Show this note in other folders", run: chooseFolders },
  { id: "style.maker.open", title: "Style this note", run: styleNote },
  { id: "layout.style", title: "Style this space", run: styleThisSpace },
  { id: "layout.fill", title: "Fill the window with this space, or show all", run: () => toggleFill() },
  { id: "layout.fold", title: "Fold this space to a strip, or open it", run: () => toggleFold() },
  { id: "status.menu", title: "Status bar…", run: openStatusMenu },
  { id: "status.top", title: "Status bar: move to the top", run: () => void placeStatus("top") },
  { id: "status.bottom", title: "Status bar: move to the bottom", run: () => void placeStatus("bottom") },
  { id: "status.hide", title: "Status bar: hide", run: () => void placeStatus("hidden") },
  { id: "status.reset", title: "Status bar: reset", run: () => void resetStatus() },
  { id: "status.toggle.notes", title: "Status bar: show or hide the note count", run: () => void toggleStatusPart("notes") },
  { id: "status.toggle.layout", title: "Status bar: show or hide the layout list", run: () => void toggleStatusPart("layout") },
  { id: "status.toggle.arrange", title: `Status bar: show or hide the ${LAYOUT_EDITOR}`, run: () => void toggleStatusPart("arrange") },
  { id: "status.toggle.position", title: "Status bar: show or hide line and column", run: () => void toggleStatusPart("position") },
  { id: "layout.note_bar", title: "Show or hide the bar over notes", run: () => void toggleNoteBar() },
  { id: "side.left", title: "Show or hide the left side", run: toggleLeftSide },
  { id: "side.right", title: "Show or hide the right side", keys: "Mod+Alt+\\", run: () => toggleSide("right") },
  { id: "side.bottom", title: "Show or hide the bottom", keys: "Mod+J", run: () => toggleSide("bottom") },
  { id: "layout.arrange", title: LAYOUT_EDITOR, run: toggleArrange },
  { id: "layout.edit_json", title: "Edit the layout file as JSON", run: () => editLayoutJson() },
  { id: "import-vault", title: "Import a vault into a new folder", run: () => void importVault() },
  { id: "canvas.import", title: "Import an Obsidian canvas", run: () => void import("./features/canvas/transfer").then((m) => m.importObsidianCanvas()) },
  { id: "library.search", title: "Search encyclopedias", run: () => openLibrary("search") },
  { id: "library.reference", title: "Show or hide the reference panel", run: () => toggleLibrary("reference") },
  { id: "library.reader", title: "Show the article reader", run: () => openLibrary("reader") },
  { id: "library.manage", title: "Manage the encyclopedia library", run: () => openLibrary("library") },
  { id: "export-obsidian", title: "Export notes for Obsidian", run: () => void exportObsidian() },
  { id: "backup-workspace", title: "Back up this vault's app data", run: () => void backupWorkspace() },
  {
    id: "backup-workspace-drafts",
    title: "Back up this vault's app data with unsaved drafts",
    run: () => void backupWorkspace(true),
  },
  { id: "restore-drafts", title: "Restore unsaved drafts from a backup", run: () => void restoreDrafts() },
  { id: "inspector.fill_properties", title: "Fill in properties", run: fillProperties },
  { id: "constructor.choose", title: "Create note with constructor", run: () => openConstructorCreation() },
  { id: "view.insert", title: "Insert a view (table, list, board, tree or graph)", run: () => { if (state.current && !state.readOnly) setInsertViewOpen(true); } },
  { id: "relation.define", title: "Define a relation", run: () => { if (!state.readOnly) openDefineRelation(); } },
  { id: "mapping.coverage", title: "RDF coverage", run: () => {
    if (!state.info) return;
    void host.mappingCoverage().then(setCoverageRequest)
      .catch((error: unknown) => setState("error", `RDF coverage could not be read: ${errorText(error)}`));
  } },
  { id: "show-relations", title: "Show relations", run: () => { if (state.info) window.dispatchEvent(new Event("relations:open")); } },
  { id: "show-schemas", title: "Show schemas", run: () => { if (state.info) openSettings("Schemas"); } },
  { id: "type.define", title: "Make a type from this note", run: makeTypeFromNote },
  { id: "note.copy_id", title: "Copy note ID", run: () => void import("./features/commands/noteName").then((m) => m.copyNoteName("id")) },
  { id: "note.copy_uri", title: "Copy note URI", run: () => void import("./features/commands/noteName").then((m) => m.copyNoteName("iri")) },
  // The workspace chunk opens the sheet on this event, so the entry bundle stays at budget.
  { id: "migration.run", title: "Run a migration", run: () => { if (state.info) window.dispatchEvent(new Event("migrations:open")); } },
  { id: "show-problems", title: "Show problems", run: () => window.dispatchEvent(new Event("problems:show")) },
  {
    id: "block.make_portable",
    title: "Add a block anchor",
    run: () => void makeBlockPortable().catch((error: unknown) => {
      setState("error", `The block could not be given an anchor: ${errorText(error)}`);
    }),
  },
  {
    id: "block.extract_to_note",
    title: "Extract block to note",
    run: () => void extractBlockToNote().catch((error: unknown) => {
      setState("error", `The block could not be extracted: ${errorText(error)}`);
    }),
  },
  { id: "undo-rename", title: "Undo rename or move", run: () => { if (lastRename()) void undoRename(); } },
  { id: "undo-trash", title: "Undo move to trash", run: () => void undoTrash() },
];

/** Commands that only write a declaration; a read-only vault does not offer them. */
const WRITING_COMMANDS = new Set(["relation.define", "type.define", "new-note", "new-folder", "rename", "trash"]);

/** Commands the palette leaves out, since another listed one does the same. Keys and vaults'
 *  keymaps can still name them. */
const UNLISTED = /^(side\.left|css\.free_form\.(enable|disable)|status\.(top|bottom|hide|reset|toggle\..*))$/;
const NEEDS_VAULT = new Set(["note.open", "search", "new-note", "new-folder", "constructor.choose", "relation.define", "mapping.coverage", "show-relations", "show-schemas", "show-trash", "migration.run", "status.menu", "css.free_form.toggle"]);
const NEEDS_NOTE = new Set(["tab.close", "focus-note", "note.properties", "note.page.add", "note.page.break", "note.folders", "style.maker.open",
  "type.define", "note.copy_id", "note.copy_uri", "view.insert", "inspector.fill_properties", "block.make_portable", "block.extract_to_note"]);
const NEEDS_TABS = new Set(["tab.next", "tab.previous", "tab.move_right", "tab.move_left"]);
const CHANGES_NOTE = new Set(["note.page.add", "note.page.break", "view.insert", "inspector.fill_properties", "block.make_portable", "block.extract_to_note"]);

/** Whether the palette offers a command now: one that could do nothing is left out. */
export function commandListed(id: string): boolean {
  if (UNLISTED.test(id)) return false;
  if (NEEDS_VAULT.has(id) && !state.info) return false;
  if (NEEDS_NOTE.has(id) && !state.current) return false;
  if (NEEDS_TABS.has(id) && openTabs().length < 2) return false;
  if (CHANGES_NOTE.has(id) && state.readOnly) return false;
  if (id === "rename" || id === "trash") return !!selected();
  if (id === "undo-rename") return !!lastRename();
  if (id === "undo-trash") return !!lastTrashed();
  if (id === "tab.reopen") return canReopenTab();
  if (id === "panel.reopen") return panelsClosed();
  return true;
}

export function commandsForCurrentWorkspace(target?: Element | null): Command[] {
  const layoutId = state.activeLayoutId;
  const document = state.layoutRegistry?.layouts.find((layout) => layout.spec.id === layoutId);
  const baseCommands = state.readOnly ? commands.filter((command) => !WRITING_COMMANDS.has(command.id)) : commands;
  const dockCommands: Command[] = (layoutId ? document?.spec.docks ?? [] : []).map((dock) => ({
    id: `dock.toggle.${dock.id}`,
    title: `Toggle dock: ${dock.id}`,
    run: () => window.dispatchEvent(new CustomEvent("workspace:toggle-dock", {
      detail: { layoutId, dockId: dock.id },
    })),
  }));
  const focused = () => {
    const element = target ?? globalThis.document.activeElement;
    return element?.closest("[data-dialog]") ? paletteFocus : element;
  };
  const extensions = extensionCommands(
    () => focusContextFor(focused()),
    () => focusedNotePath(globalThis.document.activeElement),
  );
  return [...baseCommands, ...dockCommands, ...themeCommands(), ...viewCommands(), ...layoutCommands(), ...folderCommands(), ...extensions];
}

/** One command for each theme there is, and the way back once this device has chosen. */
function themeCommands(): Command[] {
  const { themes, chosen } = themeList();
  const offered = themes.map(({ id, name }) => ({ id: `theme.use.${id}`, title: `Use theme: ${name}`, run: () => void chooseTheme(id) }));
  if (chosen) offered.push({ id: "theme.use_vault", title: "Use the vault's own theme", run: () => void chooseTheme(null) });
  return offered;
}

/** One command for each saved view. It is shown over the window, so no layout has to hold it. */
const viewCommands = (): Command[] => viewList().map(({ id, name, kind }) => (
  { id: `view.open.${id}`, title: `Open view: ${name}`, run: () => setShownCanvas({ viewId: id, name, kind }) }));

/** One command for each layout, and the way back while one is in use. Arrange has its own list. */
function layoutCommands(): Command[] {
  if (arrangeOpen()) return [];
  const offered = (state.layoutRegistry?.layouts ?? []).map(({ spec: { id, name } }) => (
    { id: `layout.use.${id}`, title: `Use layout: ${name || id}`, run: () => setState("activeLayoutId", id) }));
  if (state.activeLayoutId !== null) offered.push({ id: "layout.use_builtin", title: "Use the built-in layout", run: () => setState("activeLayoutId", null) });
  return offered;
}

/** Names the layout or theme in use as this folder's own (REQ-WRK-58). */
function folderCommands(): Command[] {
  const layout = state.activeLayoutId;
  const theme = drawnTheme().id;
  const name = (write: Promise<void>, done: string) => void write.then(
    () => setState("notice", done),
    (error: unknown) => setState("error", errorText(error)),
  );
  const offered: Command[] = [];
  if (state.readOnly) return offered;
  if (layout !== null) offered.push({ id: "layout.folder_default", title: "Open this folder in this layout",
    run: () => name(host.folderLayoutSet(layout), "A device that has not chosen a layout now opens this folder in this one.") });
  if (theme !== null) offered.push({ id: "theme.folder_default", title: "Use this theme for this folder",
    run: () => name(host.folderThemeSet(theme), "A device that has not chosen a theme now draws this folder with this one.") });
  return offered;
}

/** Keymap entries that name a command no registry holds; only the UI knows the IDs. */
export function unknownCommandDiagnostics(): KeymapDiagnostic[] {
  const known = new Set([...commands.map((command) => command.id), ...[...themeCommands(), ...viewCommands()].map((command) => command.id), "theme.use_vault", "layout.use_builtin", "layout.folder_default", "theme.folder_default", ...extensionCommandIds()]);
  for (const layout of state.layoutRegistry?.layouts ?? []) {
    known.add(`layout.use.${layout.spec.id}`);
    for (const dock of layout.spec.docks) known.add(`dock.toggle.${dock.id}`);
  }
  return (state.keymapFile?.bindings ?? []).flatMap(({ chord, command }) => {
    const id = command?.replace(/^-/, "");
    return id === undefined || known.has(id) ? [] : [{
      path: ".notes-app/keymap.json",
      code: "keymap_command_unknown",
      message: `'${id}' (${chord}) is not a known command.`,
    }];
  });
}

type ResolvedKeyBinding = {
  chord: string;
  command: Command;
  when: string | null;
  layer: "default" | "vault";
  order: number;
};

function normalizeChord(chord: string): string {
  const parts = chord.split("+").map((part) => part.trim().toLowerCase());
  const key = parts.pop() ?? "";
  const modifiers = new Set(parts);
  return [...["mod", "shift", "alt"].filter((modifier) => modifiers.has(modifier)), key].join("+");
}

/** `applies` says whether an unbinding with that `when` removes built-in defaults here. */
function resolvedKeyBindings(
  registry: readonly Command[],
  applies: (when: string | null) => boolean = (when) => when === null,
): ResolvedKeyBinding[] {
  const byId = new Map(registry.map((command) => [command.id, command]));
  const bindings = new Map<string, ResolvedKeyBinding>();
  let order = 0;
  for (const command of registry) {
    if (!command.keys) continue;
    const chord = normalizeChord(command.keys);
    bindings.set(JSON.stringify([chord, null]), { chord, command, when: null, layer: "default", order: order++ });
  }
  for (const binding of state.keymapFile?.bindings ?? []) {
    if (binding.command === null || binding.command.startsWith("-")) {
      const chord = normalizeChord(binding.chord);
      const id = binding.command?.slice(1);
      if (!applies(binding.when)) continue;
      for (const [key, bound] of bindings) {
        if (bound.layer === "default" && bound.chord === chord && (id === undefined || bound.command.id === id)) {
          bindings.delete(key);
        }
      }
      continue;
    }
    const command = byId.get(binding.command);
    if (!command) continue;
    const chord = normalizeChord(binding.chord);
    bindings.set(JSON.stringify([chord, binding.when]), { chord, command, when: binding.when, layer: "vault", order: order++ });
  }
  return [...bindings.values()];
}

function displayChord(chord: string): string {
  return chord.split("+").map((part) => {
    if (part === "mod") return "Mod";
    if (part === "shift") return "Shift";
    if (part === "alt") return "Alt";
    return part.length === 1 ? part.toUpperCase() : `${part[0]?.toUpperCase()}${part.slice(1)}`;
  }).join("+");
}

export function keyLabelsForCommand(commandId: string, registry: readonly Command[] = commandsForCurrentWorkspace()): string[] {
  return [...new Set(resolvedKeyBindings(registry)
    .filter((binding) => binding.command.id === commandId)
    .map((binding) => `${displayChord(binding.chord)}${binding.when ? ` (${binding.when})` : ""}`))];
}

/** Keys also matched by where they are: with Shift held, a web view reports "[" or "{". */
const KEY_CODES: Record<string, string> = { "[": "BracketLeft", "]": "BracketRight" };

function matches(chord: string, e: KeyboardEvent): boolean {
  const parts = chord.split("+");
  const key = parts.pop();
  if (!key) return false;
  const want = new Set(parts);
  const mod = isMac ? e.metaKey : e.ctrlKey;
  return (
    (e.key.toLowerCase() === key || (key in KEY_CODES && e.code === KEY_CODES[key])) &&
    mod === want.has("mod") &&
    e.shiftKey === want.has("shift") &&
    e.altKey === want.has("alt")
  );
}

function focusContextFor(target: Element | null): KeymapFocusContext {
  const element = target instanceof HTMLElement ? target : null;
  const note = focusedNotePath(element);
  const status = note && state.vaultKey ? editorSessionFor(state.vaultKey, note)?.status().kind : undefined;
  const context: KeymapFocusContext = {
    dirty: ["dirty", "saving", "conflict", "error"].includes(status ?? ""),
    clean: status === "clean",
  };
  const schemaPane = [...document.querySelectorAll<HTMLElement>("[data-schema-ids], [data-schema-id]")]
    .find((pane) => pane.dataset.notePath === note);
  if (schemaPane?.dataset.schemaIds) {
    const schemas: unknown = JSON.parse(schemaPane.dataset.schemaIds);
    if (Array.isArray(schemas) && schemas.every((schema) => typeof schema === "string")) {
      context.schemas = schemas;
    }
  } else if (schemaPane?.dataset.schemaId) {
    context.schemas = [schemaPane.dataset.schemaId];
  }
  if (!element) return context;

  const editor = viewAt(element);
  const panel = element.closest<HTMLElement>("[data-view-kind]")?.dataset.viewKind
    ?? element.closest<HTMLElement>("[data-panel-kind]")?.dataset.panelKind
    ?? (editor ? "editor" : undefined);
  if (panel) context.panel = panel;
  if (editor) {
    context.selection = !editor.state.selection.main.empty;
  }
  return context;
}

function compareBindings(
  left: ResolvedKeyBinding & { specificity: number },
  right: ResolvedKeyBinding & { specificity: number },
): number {
  return (left.layer === right.layer ? 0 : left.layer === "vault" ? 1 : -1)
    || left.specificity - right.specificity
    || left.order - right.order;
}

/** A modal dialog owns the keys: a shortcut must not act on what is behind it. */
function behindModal(id: string): boolean {
  const modal = document.querySelector("dialog[open]");
  // Zoom only rescales the window; the palette switches between its own two lists.
  return !!modal && !id.startsWith("zoom-")
    && !((id === "palette.open" || id === "note.open") && modal.matches("[aria-labelledby=command-palette-title]"));
}

async function pasteInto(view: BlockMenuRequest["view"]) {
  try {
    const text = await navigator.clipboard.readText();
    // An image alone reads as nothing, which would only delete the selection.
    if (!text) return void setState("notice", "There is no text to paste.");
    view.dispatch(view.state.replaceSelection(text), { userEvent: "input.paste", scrollIntoView: true });
  } catch {
    setState("notice", `The clipboard could not be read. Press ${isMac ? "Cmd" : "Ctrl"}+V to paste.`);
  }
}

/** The menu beside a note's lines, where the system's menu does not come up: the everyday
 *  text actions, then the same extract command as the palette's. */
function openBlockMenu(request: BlockMenuRequest) {
  if (state.readOnly) return;
  const extract = commands.find((command) => command.id === "block.extract_to_note");
  if (!extract) return;
  const { view } = request;
  openMenu(request.x, request.y, [
    { label: "Paste", run: () => void pasteInto(view) },
    { label: "Select all", run: () => view.dispatch({ selection: { anchor: 0, head: view.state.doc.length } }) },
    { label: "Extract block to note", run: extract.run, separated: true },
  ], view.contentDOM);
}

/** Keys with a name, rather than a character, that still type or edit text. The last three are
 * what an input method or a dead key reports. */
const EDITING_KEYS = new Set(["Enter", "Tab", "Backspace", "Delete", "Dead", "Process", "Unidentified"]);

/** Whether a key without Mod belongs to what has the focus. An input or textarea takes them all;
 * a note's text takes those that type or edit, and leaves the rest and Alt chords. */
function keyIsText(e: KeyboardEvent): boolean {
  if (e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement) return true;
  const editable = e.target instanceof Element ? e.target.closest("[contenteditable]") : null;
  return !!editable && editable.getAttribute("contenteditable") !== "false"
    && !e.altKey && ([...e.key].length === 1 || EDITING_KEYS.has(e.key));
}

/** Runs a command chosen away from the keyboard, under the same rules as its shortcut. */
export function runCommand(id: string) {
  const command = commandsForCurrentWorkspace(document.activeElement).find((each) => each.id === id);
  if (command && !behindModal(id)) command.run();
}

export function installKeys() {
  const onBlockMenu = (event: Event) => openBlockMenu((event as CustomEvent<BlockMenuRequest>).detail);
  window.addEventListener("editor:block-menu", onBlockMenu);
  const onCellMenu = (event: Event) => {
    const { x, y, items, returnTo } = (event as CustomEvent<CellMenuRequest>).detail;
    openMenu(x, y, items, returnTo);
  };
  window.addEventListener("editor:cell-menu", onCellMenu);
  const onKeyDown = (e: KeyboardEvent) => {
    if (composing(e)) return;
    const typing = keyIsText(e);
    const target = e.target instanceof Element ? e.target : document.activeElement;
    const context = focusContextFor(target);
    const candidates = resolvedKeyBindings(commandsForCurrentWorkspace(target), (when) => matchesKeymapWhen(when, context))
      .filter((binding) => matches(binding.chord, e))
      .map((binding) => ({ ...binding, specificity: keymapSpecificity(binding.when) }))
      .filter((binding): binding is ResolvedKeyBinding & { specificity: number } =>
        binding.specificity !== null && matchesKeymapWhen(binding.when, context))
      // Plain keys belong to the text field; Mod chords do not type, so they still apply.
      .filter((binding) => !typing || binding.when !== null || binding.chord.startsWith("mod+") || binding.command.anywhere)
      .sort(compareBindings);
    const cmd = candidates.at(-1)?.command;
    if (!cmd) return;
    const free = !behindModal(cmd.id);
    // A blocked Mod chord is still claimed, so the webview does not print or open over the dialog.
    if (free || e.ctrlKey || e.metaKey) e.preventDefault();
    if (free) cmd.run();
  };
  window.addEventListener("keydown", onKeyDown);
  const onSideButton = (e: MouseEvent) => {
    const direction = e.button === 3 ? "note.back" : e.button === 4 ? "note.forward" : null;
    if (!direction) return;
    // Otherwise the web view takes it for its own page history.
    e.preventDefault();
    if (e.type === "mouseup" && !behindModal(direction)) commands.find((command) => command.id === direction)?.run();
  };
  window.addEventListener("mousedown", onSideButton);
  window.addEventListener("mouseup", onSideButton);
  return () => {
    window.removeEventListener("mousedown", onSideButton);
    window.removeEventListener("mouseup", onSideButton);
    window.removeEventListener("keydown", onKeyDown);
    window.removeEventListener("editor:block-menu", onBlockMenu);
    window.removeEventListener("editor:cell-menu", onCellMenu);
  };
}
