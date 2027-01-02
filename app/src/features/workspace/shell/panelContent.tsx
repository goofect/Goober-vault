import { createEffect, createSignal, For, lazy, Show, Suspense } from "solid-js";
import { render } from "solid-js/web";
import { host } from "../../../host";
import type { LayoutButton, LayoutLabelValue, LayoutMotion, LayoutPieceForm, NotePropertiesPlace, PanelViewState, SavedViewTree } from "../../../host";
import { state } from "../../../state/vault";
import { CanvasPanel } from "../../canvas/CanvasPanel";
import { FillIcon, FoldIcon, GripVerticalIcon, StyleIcon, UnfillIcon } from "../../icons";
import { styleSpace } from "../../looks/looks";
import { NoteView } from "../../note-view/NoteView";
import { ProblemsPanel } from "../../problems/ProblemsPanel";
import { RecordPanel } from "../../record/RecordPanel";
import { Sidebar } from "../../sidebar/Sidebar";
import { LinksPanel, OutlinePanel, SearchPanel, TagsPanel } from "../../sidebar/StandalonePanels";
import { SavedViewPanel } from "../../views/SavedViewPanel";
import { BoardPanel } from "../BoardPanel";
import { ButtonsPanel } from "../ButtonsPanel";
import { filledSpace, toggleFill, toggleFold } from "../filledSpace";
import { layoutMoveTargets } from "../layoutMovement";
import { drawPiece } from "../Pieces";
import { LabelPiece, PathPiece, PropertyPiece, SearchBoxPiece } from "../SmallPieces";
import { PROBLEMS_PANEL } from "../problemsDock";
import { setPanelDragPayload } from "../workspaceDnd";
import { FILE_TREE_COMPONENT, NOTE_COMPONENT, RECORD_COMPONENT } from "./constants";

const RelationsPanel = lazy(() => import("../../relations/RelationsPanel"));
const TrashPanel = lazy(() => import("../../trash/TrashPanel"));

export type PanelPreferences = Pick<PanelViewState, "fields" | "sort">;
export type PanelPreferenceReader = (params: Record<string, unknown> | undefined) => PanelViewState | null;
export type PanelPreferenceWriter = (params: Record<string, unknown> | undefined, value: PanelPreferences | null) => void;

function followsFocusedNote(params: Record<string, unknown> | undefined): boolean {
  if (!params || !Object.hasOwn(params, "followFocus")) return true;
  return params.followFocus === true;
}

function targetNoteId(target: unknown): string | null {
  return target !== null && typeof target === "object" && !Array.isArray(target)
    && typeof (target as Record<string, unknown>).note === "string"
    ? (target as Record<string, string>).note
    : null;
}

/** A note or record panel pinned to one note: the catalog ID is resolved to its current
 *  path. Focus-following panels render NoteView and RecordPanel directly, which follow
 *  the focused note themselves. */
function PinnedNotePanel(props: { target: unknown; kind: "note" | "record"; properties?: NotePropertiesPlace; menu?: readonly LayoutButton[] }) {
  const [reference, setReference] = createSignal<{ path: string | null; reason: "pinned" | "invalid" }>({
    path: null,
    reason: "invalid",
  });
  let sequence = 0;

  createEffect(() => {
    const target = props.target;
    const vaultKey = state.vaultKey;
    const identityVersion = state.noteIdentityVersion;
    const current = ++sequence;
    const noteId = targetNoteId(target);
    if (!noteId) {
      setReference({ path: null, reason: "invalid" });
      return;
    }
    setReference({ path: null, reason: "pinned" });
    void host.noteIdentityPath(noteId).then((path) => {
      if (
        current === sequence
        && state.vaultKey === vaultKey
        && state.noteIdentityVersion === identityVersion
      ) setReference({ path, reason: "pinned" });
    }).catch(() => {
      if (
        current === sequence
        && state.vaultKey === vaultKey
        && state.noteIdentityVersion === identityVersion
      ) setReference({ path: null, reason: "pinned" });
    });
  });

  return (
    <Show when={reference().path} fallback={
      <p role="status">
        {reference().reason === "pinned"
          ? "Pinned note unavailable. Relink this panel in the layout."
          : "This panel scope is invalid."}
      </p>
    }>
      {(path) => props.kind === "note"
        ? <NoteView path={path()} properties={props.properties} menu={props.menu} />
      : <RecordPanel path={path()} target={recordTarget(props.target)} />}
    </Show>
  );
}

function recordTarget(target: unknown) {
  if (target === null || typeof target !== "object" || Array.isArray(target)) return undefined;
  const scope = (target as Record<string, unknown>).scope;
  return typeof scope === "string" && scope.trim()
    ? { scope: "block" as const, block_id: scope }
    : { scope: "file" as const };
}

export function panelContent(
  panelId: string,
  name: string,
  readPanelPreferences: PanelPreferenceReader,
  writePanelPreferences: PanelPreferenceWriter,
  sourceAreaId: string,
  onMovePanel: (panelId: string, targetGroupId: string, targetAreaId: string, sourceAreaId: string) => void,
) {
  const element = document.createElement("div");
  element.dataset.part = "pane";
  // The keymap's `panel` variable is the declared kind (D31), not the component name.
  if (name !== "layout-placeholder") {
    element.dataset.panelKind = name === FILE_TREE_COMPONENT ? "file_tree" : name === NOTE_COMPONENT ? "editor" : name;
  }
  let dispose: (() => void) | undefined;
  return {
    element,
    init(options?: { params?: Record<string, unknown> }) {
      const params = options?.params;
      const panelName = typeof params?.panelName === "string" ? params.panelName : name;
      const moveTargets = () => {
        const layoutId = state.activeLayoutId;
        const document = state.layoutRegistry?.layouts.find((layout) => layout.spec.id === layoutId);
        return document && !document.read_only && panelId !== PROBLEMS_PANEL ? layoutMoveTargets(document, panelId) : [];
      };
      const content = () => {
        if (name === FILE_TREE_COMPONENT) return <Sidebar buttons={params?.items as LayoutButton[] | undefined} menu={params?.menu as LayoutButton[] | undefined} />;
        if (name === NOTE_COMPONENT) {
          const properties = params?.properties as NotePropertiesPlace | undefined;
          const menu = params?.menu as LayoutButton[] | undefined;
          return !followsFocusedNote(params) && targetNoteId(params?.target)
            ? <PinnedNotePanel target={params?.target} kind="note" properties={properties} menu={menu} />
            : <NoteView properties={properties} menu={menu} />;
        }
        if (name === RECORD_COMPONENT) {
          if (followsFocusedNote(params)) return <RecordPanel />;
          return targetNoteId(params?.target)
            ? <PinnedNotePanel target={params?.target} kind="record" />
            : <RecordPanel />;
        }
        if (name === "diagnostics") return <ProblemsPanel />;
        if (name === "search") return params?.form === "field" ? <SearchBoxPiece /> : <SearchPanel />;
        if (name === "tags") return <TagsPanel />;
        if (name === "outline") return <OutlinePanel />;
        if (name === "links") return <LinksPanel />;
        if (name === "relations") return <RelationsPanel />;
        if (name === "trash") return <TrashPanel />;
        if (name === "buttons") return <ButtonsPanel items={params?.items as LayoutButton[] | undefined ?? []} form={params?.form as LayoutPieceForm | undefined} />;
        if (name === "label") return <LabelPiece text={String(params?.text ?? "")} value={params?.value as LayoutLabelValue | undefined} property={params?.property as string | undefined} badge={params?.form === "badge"} motion={params?.motion as LayoutMotion | undefined} />;
        if (name === "property") return <PropertyPiece property={String(params?.property ?? "")} form={params?.form as LayoutPieceForm | undefined} options={params?.options as string[] | undefined} />;
        if (name === "path") return <PathPiece />;
        if (name === "surface") return <div data-part="surface" />;
        const piece = drawPiece(name, params ?? {});
        if (piece) return piece;
        if (name === "layout-placeholder") {
          const message = typeof params?.message === "string"
            ? params.message
            : "This layout entry cannot be displayed.";
          return (
            <section data-part="placeholder" aria-label="Unavailable panel">
              <h2>Unavailable panel</h2>
              <p role="status">{message}</p>
            </section>
          );
        }
        if (name === "board") {
          const panel = params && typeof params === "object"
            ? params as { layoutId?: unknown; panelId?: unknown; followFocus?: unknown; panelName?: unknown }
            : {};
          return (
            <BoardPanel
              layoutId={typeof panel.layoutId === "string" ? panel.layoutId : ""}
              panelId={typeof panel.panelId === "string" ? panel.panelId : panelId}
              followFocus={panel.followFocus === true}
              name={typeof panel.panelName === "string" ? panel.panelName : name}
            />
          );
        }
        if (name === "list" || name === "table" || name === "tree") {
          const panel = params && typeof params === "object"
            ? params as { layoutId?: unknown; panelId?: unknown; source?: unknown; followFocus?: unknown; panelName?: unknown; target?: unknown; tree?: SavedViewTree }
            : {};
          return (
            <SavedViewPanel
              layoutId={typeof panel.layoutId === "string" ? panel.layoutId : ""}
              panelId={typeof panel.panelId === "string" ? panel.panelId : panelId}
              source={panel.source}
              followFocus={panel.followFocus === true}
              kind={name}
              name={typeof panel.panelName === "string" ? panel.panelName : name}
              target={panel.target}
              tree={panel.tree}
              getPanelPreferences={() => {
                const preferences = readPanelPreferences(params);
                return preferences ? { fields: preferences.fields, sort: preferences.sort } : null;
              }}
              onPanelPreferencesChange={(value) => writePanelPreferences(params, value)}
            />
          );
        }
        if (name === "canvas") {
          const panel = params && typeof params === "object"
            ? params as { view?: unknown }
            : {};
          return (
            <CanvasPanel
              viewId={typeof panel.view === "string" ? panel.view : ""}
              vaultKey={state.vaultKey ?? ""}
              vaultRoot={state.info?.root ?? ""}
            />
          );
        }
        return <p role="status">This panel is unavailable.</p>;
      };
      dispose = render(() => (
        <div data-part="pane-shell" data-panel-name={panelName}>
          <div data-part="pane-tools" data-shown={filledSpace() !== null ? "" : undefined}>
            <button
              type="button"
              data-part="pane-drag"
              draggable={true}
              aria-label={`Drag ${panelName} to another area`}
              title={`Drag ${panelName} to another area`}
              onDragStart={(event) => {
                const ghost = setPanelDragPayload(event, panelId, panelName);
                ghost?.addEventListener("dragend", () => ghost.remove(), { once: true });
              }}
              onDragEnd={() => document.querySelectorAll("[data-part=drag-ghost]").forEach((ghost) => ghost.remove())}
            ><GripVerticalIcon class="icon" aria-hidden="true" /></button>
            <Show when={!state.readOnly}>
              <button
                type="button"
                data-part="pane-style"
                aria-label={`Style the space with ${panelName}`}
                title={`Style the space with ${panelName}`}
                onClick={() => styleSpace(element.closest<HTMLElement>("[data-part='space']")?.dataset.spaceId)}
              ><StyleIcon class="icon" aria-hidden="true" /></button>
            </Show>
            <button
              type="button"
              data-part="pane-fold"
              aria-label={`Fold ${panelName} to a strip`}
              title={`Fold ${panelName} to a strip`}
              onClick={() => toggleFold(panelId)}
            ><FoldIcon class="icon" aria-hidden="true" /></button>
            <button
              type="button"
              data-part="pane-fill"
              aria-label={filledSpace() ? "Show all spaces" : `Fill the window with ${panelName}`}
              title={filledSpace() ? "Show all spaces" : `Fill the window with ${panelName}`}
              onClick={() => toggleFill(panelId)}
            >
              <Show when={filledSpace()} fallback={<FillIcon class="icon" aria-hidden="true" />}><UnfillIcon class="icon" aria-hidden="true" /></Show>
            </button>
            <Show when={moveTargets().length > 0}>
              <details data-part="pane-move">
                <summary>Move to</summary>
                <div role="group" aria-label={`Move ${panelName} to`}>
                  <For each={moveTargets()}>{(target) => (
                    <button type="button" onClick={() => onMovePanel(panelId, target.groupId, target.areaId, sourceAreaId)}>{target.label}</button>
                  )}</For>
                </div>
              </details>
            </Show>
          </div>
          {/* Its own boundary: a panel that waits for a reply must not blank the workspace. */}
          <div data-part="pane-body"><Suspense>{content()}</Suspense></div>
        </div>
      ), element);
    },
    dispose() {
      dispose?.();
    },
  };
}
