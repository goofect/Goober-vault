//! The kinds of vault diagnostic. A plain type at the bottom of the crate, so the parser
//! and the vault walk can both report diagnostics without depending on each other.

use serde::Serialize;
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticKind {
    /// A folder the walk could not list (permissions, I/O error). Its contents are missing.
    UnreadableFolder,
    /// A file whose metadata or content could not be read.
    UnreadableFile,
    /// A name that is not valid UTF-8; the Host API addresses files by UTF-8 paths.
    NameNotUtf8,
    /// A note that is not valid UTF-8: shown with replacement characters, never editable.
    NotUtf8,
    /// A symbolic link. Not followed, so the vault cannot reach outside its folder.
    Symlink,
    /// A socket, device or other special file.
    SpecialFile,
    /// Front matter that is not valid YAML. The raw text is kept; the parsed value is not.
    InvalidFrontmatter,
    /// An authored block ID used more than once in one note. Links go to the first.
    DuplicateBlockId,
    /// The rebuildable SQLite index is inside a folder detected as sync-managed.
    IndexInSyncRoot,
    /// A note that held text was emptied from outside the app.
    NoteEmptied,
    /// The provider reports metadata but has evicted this file's contents.
    FileUnavailable,
    /// The app is fetching an evicted file's contents.
    Downloading,
    /// Hydration did not finish within the configured limit.
    HydrationTimeout,
    /// A filename looks like a sync-provider conflict copy; it remains an ordinary file.
    ConflictCopy,
    /// Files under `.notes-app` have Syncthing conflict copies.
    MetadataConflict,
    /// Two vault paths differ only by case.
    CaseCollision,
    /// The vault appears to use a cloud provider and a second sync engine.
    LayeredSync,
    /// The vault is on a network drive, UNC path, or FUSE filesystem. It opens in the
    /// conservative mode: a failed or slow read means unavailable, never deleted (D65).
    PossiblyRemote,
    /// The device-local `sync.json` could not be read or is malformed; it is ignored and
    /// the defaults apply (D61, D68).
    InvalidSyncSettings,
    /// `.notes-app/vault.json` could not be read or created (D67).
    InvalidVaultIdentity,
    /// The vault is open read-only: no local folder can hold its index and drafts (D66).
    ReadOnlyVault,
    /// `.notes-app/tasks.json` could not be read or did not match its declared shape.
    InvalidTaskStatuses,
    /// A task uses a status character not declared in `.notes-app/tasks.json`.
    UndeclaredTaskStatus,
    /// A declaration of the proposed second inheritance axis was loaded and ignored.
    DeferredInheritanceAxis,
    /// A declared derivation rule could not compile or is disabled by a dependency cycle.
    RuleCompileError,
    /// App-only values belong to a note identity whose path is no longer present.
    OrphanedNoteProperties,
    /// A journal records a value move whose destination or source step is unfinished.
    PropertyMoveInterrupted,
    /// A file under `.notes-app/schemes/` or `.notes-app/concepts/` could not be read or did
    /// not match its declared shape, or a concept redirect could not be applied.
    InvalidConceptDeclaration,
    /// A `sub_property_of` or `propagate_qualifiers` declaration in
    /// `.notes-app/predicates.json`, or a `[[derive_edge]]` rule, that could not be applied.
    InvalidInferenceRule,
    /// `.notes-app/mapping.json` could not be read or did not match its declared shape.
    InvalidMappingDeclaration,
}
