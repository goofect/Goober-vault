//! Export the Rust types that cross the Host API into the renderer.

use std::path::Path;

use notes_core::catalog::{
    AppPropertyRestore, AppPropertyState, AppPropertyWrite, CatalogDeviceState, CatalogSyncState,
    IdentityLink,
};
use notes_core::collab::{CollabState, CollabSync};
use notes_core::constructors::ConstructorSelection;
use notes_core::context::{ContextFormat, ContextPacket, ContextRequest};
use notes_core::formula::{FormulaDiagnostic, FormulaResult, FormulaSeverity, FormulaValue};
use notes_core::free_form::FreeFormCssLoad;
use notes_core::graph::{
    CanvasCardMove, CanvasEdge, CanvasNode, CanvasNodeKind, CanvasPosition, GraphCanvas,
};
use notes_core::index::{IdentityCandidate, IdentityMatch, IdentityReview};
use notes_core::keymap::{KeymapBinding, KeymapDiagnostic, KeymapFile};
use notes_core::layouts::{
    LayoutAnchor, LayoutArrangedDock, LayoutArrangedFloating, LayoutArrangedPanel,
    LayoutArrangement, LayoutButton, LayoutChild, LayoutCopyRequest, LayoutDeleteRequest,
    LayoutDeleteResult, LayoutDiagnostic, LayoutDirection, LayoutDocument, LayoutDraftEditRequest,
    LayoutDraftEditResult, LayoutEdit, LayoutFloating, LayoutFloatingPlace, LayoutLabelValue,
    LayoutLine, LayoutLineStyle, LayoutMakerEditRequest, LayoutMakerEditResult, LayoutMenuList,
    LayoutMotion, LayoutMotionChange, LayoutMotionEase, LayoutMotionMark, LayoutMotionMarkPlace,
    LayoutMotionOrder, LayoutMotionParts, LayoutMotionPath, LayoutMotionPathShape,
    LayoutMotionPlay, LayoutMotionStep, LayoutMotionSwap, LayoutMotionWhen, LayoutNode,
    LayoutOrnament, LayoutPanelEntry, LayoutPanelTarget, LayoutPathSegment, LayoutPictureFit,
    LayoutPieceForm, LayoutRegistry, LayoutRestoreTextRequest, LayoutSaveRequest,
    LayoutSaveTextRequest, LayoutSpec, LayoutStatus, LayoutStatusItem, LayoutStatusPart,
    LayoutStatusPlace, LayoutTextRead, LayoutTreeNodeKind, LayoutUndeleteRequest,
};
use notes_core::live::{LiveBlock, LivePage, LiveParse};
use notes_core::looks::{LookChange, LookTarget, LookValue, NoteLook, NoteLooks};
use notes_core::mapping::NoteName;
use notes_core::mapping::{Coverage, CoverageGroup, CoverageItem};
use notes_core::metadata::{
    DiagnosticSeverity, EffectiveProperty, InspectorField, MetadataDiagnostic, PropertyInspector,
    PropertyMoveOutcome, PropertyMoveRequest, PropertyOrigin, PropertyPatch, PropertyScope,
    PropertyStorage, PropertyTarget, PropertyType, SchemaDiagnostic, WorkspaceConflict,
    WorkspaceProblem,
};
use notes_core::migrate::{
    MigrationCatalogChange, MigrationFile, MigrationPatch, MigrationReport, MigrationSkip,
    MigrationSummary,
};
use notes_core::query::{
    QueryDelta, QueryFilter, QueryOperator, QueryPage, QueryRequest, QueryRow, QueryScope,
    QuerySubscription,
};
use notes_core::rules::{RuleEvaluation, RuleStyleDescriptor, RuleStyleTokens, RuleTarget};
use notes_core::source_offset::SourceEdit;
use notes_core::theme::{
    ThemeChoice, ThemeDiagnostic, ThemeDiagnosticKind, ThemeDiagnosticSeverity, ThemeDocument,
    ThemeList, ThemeLoad,
};
use notes_core::transfer::{
    BackupOptions, BackupReport, ImportReport, ManifestEntry, TransferItem,
};
use notes_core::view_block::{
    ViewBlockDiagnostic, ViewBlockRequest, ViewBlockResult, ViewBlockSaveRequest,
    ViewBlockSeverity, ViewBlockTarget,
};
use notes_core::views::{
    CanvasCardAdd, CanvasEditRequest, CanvasMoveRequest, CanvasTextEdit, LayoutPanelViewSaveRequest,
};
use notes_core::views::{
    IntrinsicFileField, LayoutPanelViewRequest, SavedViewConnect, SavedViewDiagnostic,
    SavedViewDocument, SavedViewDrop, SavedViewEdge, SavedViewField, SavedViewGroup, SavedViewKind,
    SavedViewOverrides, SavedViewRegistry, SavedViewRequest, SavedViewResult, SavedViewSaveRequest,
    SavedViewSelector, SavedViewSort, SavedViewSortDirection, SavedViewSource, SavedViewSpec,
    SavedViewTree, SavedViewValidation, SavedViewWriteBack, SavedViewWriteBackOutcome, ViewLens,
    ViewQualifierFilter,
};
use notes_core::{
    Backlink, BlockAnchor, BlockExtractPlanSummary, BlockMoveChangedNote, BlockMoveDestination,
    BlockMoveFinish, BlockMovePlanSummary, BlockMovePosition, BlockMoveReferrer, BlockMoveReport,
    BlockMoveState, BlockRef, CitingNote, ConceptCard, ConceptCheck, ConceptLabel, ConceptMapping,
    ConceptQuery, ConceptTerm, Diagnostic, DiagnosticKind, EntryKind, ExistingConcept,
    ExtractInheritedValue, ExtractLostPromotedEdge, HeadingAnchor, Hit, HitKind,
    IncompleteBlockMove, IndexedBlock, InferredEdges, LinkSuggestion, LinkTarget, NewConcept,
    NoteAnchors, NoteBadge, NoteBlocks, NoteIdentityReview, NoteOverlay, NoteSource, NoteState,
    OutgoingLink, PortableEdit, PropertyKey, RelationDefinition, RelationDraft, RelationRename,
    RelationSchema, RelationSchemas, RenameLine, RenameReport, RenderedNote, Revision, SaveOutcome,
    SchemaFile, SchemaOutcome, SchemaResolution, SchemaSeverity, SchemaState, SchemaStatus,
    SchemaStatusDiagnostic, SchemeOption, SkippedBlockReferrer, TagCount, TrashEntry, TreeEntry,
    TypeDraft, TypeField, TypeMatch, VaultEvent, VaultInfo,
};
use notes_core::{NoteFolders, PageOp};
use notes_library::citation::RefTarget;
use notes_library::context::{ContextMode, SuggestContext};
use notes_library::rank::{MatchReason, RankingWeights};
use notes_library::registry::{Mark, WorkInfo, WorkStatus};
use notes_library::search::{LibraryHit, SearchRequest, SearchResult, SnippetPart};
use notes_library::source::SourceFormat;
use notes_library::suggest::{SuggestRequest, SuggestionGroup, Suggestions};
use notes_library::{AddWorkRequest, ArticlePreview, ArticleView, LibraryEvent, SourceEstimate};
use ts_rs::{Config, TS};

use crate::commands::library::ReferenceSuggestRequest;
use crate::drafts::DraftRestoreOutcome;
use crate::extensions::{
    ExtensionCommandRun, ExtensionEntrypoint, ExtensionImportNote, ExtensionInfo, ExtensionPatch,
    ExtensionPatchOutcome,
};
use crate::shell_theme::AppliedWindowMaterial;
use crate::workspace_state::{PanelViewState, WindowGeometry, WorkspaceState, ZoomChange};
use crate::{
    CloseRequest, CloseRequestKind, EmbedLoad, HostError, Metrics, OpenedVault, VaultEnvelope,
    VaultSnapshot,
};

/// Writes all Host API declarations and a barrel file into `out_dir`.
pub fn export_host_bindings(out_dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
    std::fs::create_dir_all(out_dir)?;
    let config = Config::new().with_out_dir(out_dir);

    macro_rules! export_all {
        ($($type:ty),+ $(,)?) => {
            $(<$type as TS>::export_all(&config)?;)+
        };
    }

    export_all![
        AppPropertyRestore,
        AppPropertyState,
        AppPropertyWrite,
        CatalogDeviceState,
        CatalogSyncState,
        CollabState,
        CollabSync,
        Backlink,
        CitingNote,
        OutgoingLink,
        BlockAnchor,
        BlockMoveDestination,
        BlockExtractPlanSummary,
        ExtractInheritedValue,
        ExtractLostPromotedEdge,
        BlockMovePlanSummary,
        BlockMovePosition,
        BlockMoveReferrer,
        BlockMoveReport,
        BlockMoveChangedNote,
        BlockMoveFinish,
        BlockMoveState,
        BlockRef,
        InferredEdges,
        NoteBadge,
        NoteOverlay,
        RelationDefinition,
        RelationDraft,
        RelationSchema,
        RelationSchemas,
        RelationRename,
        RenameLine,
        TypeDraft,
        TypeField,
        TypeMatch,
        ConceptCard,
        Coverage,
        CoverageGroup,
        CoverageItem,
        ConceptLabel,
        ConceptMapping,
        ConceptTerm,
        ConceptCheck,
        ConceptQuery,
        ExistingConcept,
        NewConcept,
        SchemeOption,
        CanvasEdge,
        CanvasNode,
        CanvasNodeKind,
        CanvasPosition,
        GraphCanvas,
        CloseRequest,
        CloseRequestKind,
        FreeFormCssLoad,
        LookChange,
        LookTarget,
        LookValue,
        NoteLook,
        NoteLooks,
        NoteFolders,
        PageOp,
        NoteName,
        ConstructorSelection,
        ContextFormat,
        ContextPacket,
        ContextRequest,
        MigrationCatalogChange,
        MigrationFile,
        MigrationPatch,
        MigrationReport,
        MigrationSkip,
        MigrationSummary,
        ExtensionCommandRun,
        ExtensionEntrypoint,
        ExtensionImportNote,
        ExtensionInfo,
        ExtensionPatch,
        ExtensionPatchOutcome,
        Diagnostic,
        DiagnosticKind,
        DiagnosticSeverity,
        EmbedLoad,
        EffectiveProperty,
        InspectorField,
        EntryKind,
        FormulaDiagnostic,
        FormulaResult,
        FormulaSeverity,
        FormulaValue,
        HeadingAnchor,
        Hit,
        HitKind,
        IdentityCandidate,
        IdentityLink,
        IdentityMatch,
        IdentityReview,
        ImportReport,
        IncompleteBlockMove,
        IndexedBlock,
        TransferItem,
        BackupOptions,
        BackupReport,
        ManifestEntry,
        DraftRestoreOutcome,
        HostError,
        LinkSuggestion,
        LinkTarget,
        LayoutChild,
        LayoutDiagnostic,
        LayoutDirection,
        LayoutDocument,
        LayoutCopyRequest,
        LayoutDeleteRequest,
        LayoutDeleteResult,
        LayoutDraftEditRequest,
        LayoutMakerEditRequest,
        LayoutMakerEditResult,
        LayoutRestoreTextRequest,
        LayoutTextRead,
        LayoutUndeleteRequest,
        LayoutDraftEditResult,
        LayoutEdit,
        LayoutArrangement,
        LayoutArrangedPanel,
        LayoutAnchor,
        LayoutArrangedDock,
        LayoutArrangedFloating,
        LayoutFloating,
        LayoutFloatingPlace,
        LayoutOrnament,
        LayoutPieceForm,
        LayoutLabelValue,
        LayoutPictureFit,
        LayoutLine,
        LayoutLineStyle,
        LayoutMotion,
        LayoutMotionChange,
        LayoutMotionEase,
        LayoutMotionMark,
        LayoutMotionMarkPlace,
        LayoutMotionOrder,
        LayoutMotionParts,
        LayoutMotionPath,
        LayoutMotionPathShape,
        LayoutMotionPlay,
        LayoutMotionStep,
        LayoutMotionSwap,
        LayoutMotionWhen,
        LayoutPathSegment,
        LayoutTreeNodeKind,
        LayoutNode,
        LayoutButton,
        LayoutMenuList,
        LayoutStatus,
        LayoutStatusItem,
        LayoutStatusPart,
        LayoutStatusPlace,
        LayoutPanelEntry,
        LayoutPanelTarget,
        LayoutPanelViewRequest,
        LayoutPanelViewSaveRequest,
        LayoutRegistry,
        LayoutSaveRequest,
        LayoutSaveTextRequest,
        LayoutSpec,
        KeymapBinding,
        KeymapDiagnostic,
        KeymapFile,
        Metrics,
        NoteAnchors,
        NoteBlocks,
        OpenedVault,
        NoteSource,
        NoteIdentityReview,
        NoteState,
        PortableEdit,
        MetadataDiagnostic,
        RenderedNote,
        PropertyKey,
        PropertyOrigin,
        PropertyPatch,
        PropertyMoveOutcome,
        PropertyMoveRequest,
        PropertyStorage,
        PropertyInspector,
        PropertyScope,
        PropertyTarget,
        PropertyType,
        QueryDelta,
        QueryFilter,
        QueryOperator,
        QueryPage,
        QueryRequest,
        QueryRow,
        QueryScope,
        QuerySubscription,
        RenameReport,
        Revision,
        RuleEvaluation,
        RuleStyleDescriptor,
        RuleStyleTokens,
        RuleTarget,
        SaveOutcome,
        SavedViewConnect,
        SavedViewDiagnostic,
        SavedViewDocument,
        SavedViewDrop,
        SavedViewEdge,
        IntrinsicFileField,
        SavedViewGroup,
        SavedViewKind,
        SavedViewField,
        SavedViewRegistry,
        SavedViewOverrides,
        SavedViewRequest,
        SavedViewResult,
        SavedViewSaveRequest,
        SavedViewSelector,
        SavedViewSort,
        SavedViewSortDirection,
        SavedViewSource,
        SavedViewSpec,
        SavedViewTree,
        SavedViewValidation,
        SavedViewWriteBack,
        SavedViewWriteBackOutcome,
        ViewBlockDiagnostic,
        ViewBlockRequest,
        ViewBlockResult,
        ViewBlockSaveRequest,
        ViewBlockSeverity,
        ViewBlockTarget,
        ViewLens,
        ViewQualifierFilter,
        SchemaFile,
        SchemaOutcome,
        SchemaResolution,
        SchemaSeverity,
        SchemaState,
        SchemaStatus,
        SchemaStatusDiagnostic,
        SchemaDiagnostic,
        WorkspaceProblem,
        WorkspaceConflict,
        SourceEdit,
        LiveBlock,
        LiveParse,
        LivePage,
        SkippedBlockReferrer,
        TagCount,
        TrashEntry,
        ThemeDiagnostic,
        ThemeDiagnosticKind,
        ThemeDiagnosticSeverity,
        ThemeLoad,
        ThemeChoice,
        ThemeList,
        ThemeDocument,
        TreeEntry,
        VaultEnvelope,
        VaultEvent,
        VaultInfo,
        VaultSnapshot,
        PanelViewState,
        WindowGeometry,
        WorkspaceState,
        ZoomChange,
        AddWorkRequest,
        ArticlePreview,
        ArticleView,
        ContextMode,
        LibraryEvent,
        LibraryHit,
        Mark,
        MatchReason,
        RankingWeights,
        RefTarget,
        ReferenceSuggestRequest,
        SearchRequest,
        SearchResult,
        SnippetPart,
        SourceEstimate,
        SourceFormat,
        SuggestContext,
        SuggestRequest,
        SuggestionGroup,
        Suggestions,
        WorkInfo,
        WorkStatus,
        AppliedWindowMaterial,
        CanvasCardMove,
        CanvasMoveRequest,
        CanvasCardAdd,
        CanvasEditRequest,
        CanvasTextEdit,
    ];

    for entry in std::fs::read_dir(out_dir)? {
        let path = entry?.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("ts") {
            continue;
        }
        let contents = std::fs::read_to_string(&path)?;
        let normalized = contents
            .lines()
            .map(str::trim_end)
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(path, format!("{normalized}\n"))?;
    }

    let mut modules: Vec<String> = std::fs::read_dir(out_dir)?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            (path.file_name().and_then(|name| name.to_str()) != Some("index.ts")
                && path.extension().and_then(|ext| ext.to_str()) == Some("ts"))
            .then(|| path.file_stem()?.to_str().map(str::to_string))
            .flatten()
        })
        .collect();
    modules.sort();
    let barrel = modules
        .iter()
        .map(|module| format!("export type * from \"./{module}\";\n"))
        .collect::<String>();
    std::fs::write(out_dir.join("index.ts"), barrel)?;
    Ok(())
}
