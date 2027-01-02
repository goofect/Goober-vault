import type { Setter } from "solid-js";
import type { LayoutPieceForm, PropertyInspector as PropertyInspectorData, PropertyMoveOutcome, PropertyMoveRequest, PropertyPatch, PropertyTarget } from "../../../host";
import type { PaneDiagnostic } from "../paneDiagnostics";
import type { AppPart } from "../session";

export interface Props {
  path: string;
  line: number | null;
  target?: PropertyTarget;
  indexVersion: number;
  /** The values cannot be changed. A save under way does not count: a control keeps the focus through it. */
  disabled: () => boolean;
  /** The note is being written: an edit made now waits for it. */
  saving?: () => boolean;
  /** The note was written and these rows still show it as it was at `shown`: an edit waits for the new ones. */
  behind?: (shown: PropertyInspectorData["revision"]) => boolean;
  onDiagnostics?: (diagnostics: PaneDiagnostic[]) => void;
  onEditInSource?: () => void;
  /** The keys in the order the note holds them. Rows that no type declares follow it. */
  keyOrder?: () => string[];
  /** One property and nothing else. Where no type declares it, `form` says which box it has. */
  only?: { key: string; form?: LayoutPieceForm; options: readonly string[] };
  /** In a note: what comes from elsewhere starts folded. */
  compact?: boolean;
  /** Each part scrolls by itself, so one that holds only words is a stop for the Tab key. */
  scrolls?: boolean;
  /** Opens "Define a relation"; absent where definitions cannot be written. */
  onDefineRelation?: (name: string) => void;
  applyMarkdownPatch: (
    target: PropertyTarget,
    key: string,
    patch: PropertyPatch,
    expectedRevision: PropertyInspectorData["revision"],
  ) => Promise<boolean>;
  /** Puts an app-value write into the open note's undo history as one step (D98). */
  recordAppStep?: (part: AppPart) => void;
  /** Runs a promote or demote through the open note's session, as one undo step (D98). */
  moveProperty?: (request: PropertyMoveRequest) => Promise<PropertyMoveOutcome>;
}

/** What every part of the inspector reads and writes. Each member is stable for the life of the panel. */
export interface Inspector {
  props: Props;
  data: () => PropertyInspectorData | null | undefined;
  busy: () => boolean;
  setBusy: Setter<boolean>;
  setMessage: Setter<string>;
}
