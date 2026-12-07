//! Export the Rust types that cross the Host API into the renderer.

use std::path::Path;

use notes_core::catalog::{AppPropertyState, CatalogDeviceState, CatalogSyncState};
use notes_core::index::{IdentityCandidate, IdentityMatch, IdentityReview};
use notes_core::metadata::{
    EffectiveProperty, MetadataDiagnostic, PropertyOrigin, PropertyPatch, PropertyTarget,
    PropertyType,
};
use notes_core::transfer::{
    BackupOptions, BackupReport, ImportReport, ManifestEntry, TransferItem,
};
use notes_core::{
    Backlink, BlockAnchor, Diagnostic, DiagnosticKind, EntryKind, HeadingAnchor, Hit, HitKind,
    LinkSuggestion, LinkTarget, NoteAnchors, NoteSource, NoteState, PropertyKey, RenameReport,
    RenderedNote, Revision, SaveOutcome, TagCount, TreeEntry, VaultEvent, VaultInfo,
};
use ts_rs::{Config, TS};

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
        AppPropertyState,
        CatalogDeviceState,
        CatalogSyncState,
        Backlink,
        BlockAnchor,
        CloseRequest,
        CloseRequestKind,
        Diagnostic,
        DiagnosticKind,
        EmbedLoad,
        EffectiveProperty,
        EntryKind,
        HeadingAnchor,
        Hit,
        HitKind,
        IdentityCandidate,
        IdentityMatch,
        IdentityReview,
        ImportReport,
        TransferItem,
        BackupOptions,
        BackupReport,
        ManifestEntry,
        HostError,
        LinkSuggestion,
        LinkTarget,
        Metrics,
        NoteAnchors,
        OpenedVault,
        NoteSource,
        NoteState,
        MetadataDiagnostic,
        RenderedNote,
        PropertyKey,
        PropertyOrigin,
        PropertyPatch,
        PropertyTarget,
        PropertyType,
        RenameReport,
        Revision,
        SaveOutcome,
        TagCount,
        TreeEntry,
        VaultEnvelope,
        VaultEvent,
        VaultInfo,
        VaultSnapshot,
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
