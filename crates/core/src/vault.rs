//! Opening a folder as a vault: one read-only walk that records the tree and each file's
//! metadata. Note bodies are NOT kept in memory; they are read from disk when needed
//! (see `note.rs`), so memory grows with the number of files, not their size.
//!
//! Nothing found during the walk is dropped silently: anything skipped or unreadable is
//! recorded as a `Diagnostic` that the UI can show.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::{Instant, UNIX_EPOCH};
use unicode_normalization::UnicodeNormalization;

use serde::Serialize;
use ts_rs::TS;
use walkdir::{DirEntry, WalkDir};

use crate::{Error, Result};

type DiagnosticNotifier = std::sync::Arc<dyn Fn(String, bool) + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Folder,
    Note,
    Attachment,
}

/// One row of the tree. The list is in display order (pre-order), so a UI can draw it
/// directly and skip the children of collapsed folders by depth.
#[derive(Debug, Clone, Serialize, TS)]
pub struct TreeEntry {
    pub id: u32,
    /// Path relative to the vault root, with `/` separators on every OS.
    pub path: String,
    pub name: String,
    pub depth: u16,
    pub kind: EntryKind,
    pub parent: Option<u32>,
}

/// Size and modification time from the walk. Used for totals and as a cheap first check
/// for external changes; the content hash in `Revision` is what decides.
#[derive(Debug, Clone, Copy, Default)]
pub struct FileMeta {
    pub size: u64,
    pub mtime_ms: Option<u64>,
    pub(crate) availability: ContentAvailability,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ContentAvailability {
    #[default]
    Available,
    Unavailable,
}

/// Whether the OS reports that a file's contents are evicted, so reading it would download it.
pub fn content_evicted(metadata: &std::fs::Metadata) -> bool {
    content_availability(metadata) == ContentAvailability::Unavailable
}

/// Checks platform metadata without opening the file, which could start a provider download.
pub(crate) fn content_availability(metadata: &std::fs::Metadata) -> ContentAvailability {
    #[cfg(target_os = "macos")]
    {
        use std::os::darwin::fs::MetadataExt;
        // SF_DATALESS in <sys/stat.h>. APFS keeps metadata while evicting file contents.
        if crate::platform::macos_content_unavailable(metadata.st_flags()) {
            return ContentAvailability::Unavailable;
        }
    }

    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if crate::platform::windows_content_unavailable(metadata.file_attributes()) {
            return ContentAvailability::Unavailable;
        }
    }

    // Linux has no placeholder flag in metadata; providers there use FUSE (D47).
    let _ = metadata;
    ContentAvailability::Available
}

pub use crate::diagnostic::DiagnosticKind;

#[derive(Debug, Clone, Serialize, TS)]
pub struct Diagnostic {
    pub path: String,
    pub kind: DiagnosticKind,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct VaultInfo {
    pub root: String,
    pub name: String,
    pub folder_count: u32,
    pub note_count: u32,
    pub attachment_count: u32,
    #[ts(type = "number")]
    pub note_bytes: u64,
    /// Problems found by the walk. More can be found later, when a note is read.
    pub diagnostic_count: u32,
    pub scan_ms: f64,
}

pub struct Vault {
    root: PathBuf,
    entries: Vec<TreeEntry>,
    meta: Vec<FileMeta>,
    by_path: HashMap<String, u32>,
    /// Folded note name without `.md` -> note ids, for resolving `[[links]]`.
    by_stem: HashMap<String, Vec<u32>>,
    /// Same-size probable conflict copies; the index hashes decide (D51).
    conflict_candidates: Vec<ConflictCandidate>,
    /// The root is on a network or FUSE filesystem, which has no placeholder flag: reads
    /// take the conservative path and a failed read means unavailable, not broken (D51).
    possibly_remote: bool,
    diagnostics: Mutex<Issues>,
    active_downloads: Mutex<HashSet<String>>,
    diagnostic_notifier: Mutex<Option<DiagnosticNotifier>>,
    info: VaultInfo,
}

impl std::fmt::Debug for Vault {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Vault")
            .field("root", &self.root)
            .field("entry_count", &self.entries.len())
            .field("note_count", &self.info.note_count)
            .finish_non_exhaustive()
    }
}

/// Issues in the order found, without repeats of the same path and kind.
#[derive(Debug, Default)]
struct Issues {
    list: Vec<Diagnostic>,
    seen: HashSet<(String, DiagnosticKind)>,
}

impl Issues {
    fn push(&mut self, issue: Diagnostic) {
        if self.seen.insert((issue.path.clone(), issue.kind)) {
            self.list.push(issue);
        }
    }
}

/// Hidden names (`.obsidian`, `.trash`, `.git`, dotfiles) are not part of the vault's
/// content. Skipping them is a rule, not a problem, so it is not reported.
fn is_hidden(entry: &DirEntry) -> bool {
    entry.depth() > 0 && entry.file_name().to_string_lossy().starts_with('.')
}

pub(crate) fn is_note(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("md"))
}

pub(crate) fn mtime_ms(meta: &std::fs::Metadata) -> Option<u64> {
    meta.modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_millis() as u64)
}

pub use crate::storage::{ConflictPattern, default_conflict_patterns};

/// A probable conflict copy whose original has the same size: only the indexed content
/// hashes can tell whether they differ.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConflictCandidate {
    pub copy: String,
    pub original: String,
    pub provider: String,
}

/// The original a conflict-copy name points at, if that file exists beside it with the
/// same kind. The longest matching original wins.
fn conflict_original<'a>(
    entry: &TreeEntry,
    entries: &[TreeEntry],
    by_path: &HashMap<String, u32>,
    patterns: &'a [ConflictPattern],
) -> Option<(String, &'a str)> {
    if entry.kind == EntryKind::Folder {
        return None;
    }
    let (folder, name) = match entry.path.rsplit_once('/') {
        Some((folder, name)) => (Some(folder), name),
        None => (None, entry.path.as_str()),
    };
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, Some(extension)),
        _ => (name, None),
    };
    for pattern in patterns {
        for (split, character) in stem.char_indices().rev() {
            if split == 0 || !matches!(character, ' ' | '.' | '-') {
                continue;
            }
            if !pattern.suffix.is_match(&stem[split..]) {
                continue;
            }
            let base = &stem[..split];
            let file = match extension {
                Some(extension) => format!("{base}.{extension}"),
                None => base.to_string(),
            };
            let original = match folder {
                Some(folder) => format!("{folder}/{file}"),
                None => file,
            };
            if by_path
                .get(&original)
                .and_then(|id| entries.get(*id as usize))
                .is_some_and(|candidate| candidate.kind == entry.kind)
            {
                return Some((original, pattern.provider.as_str()));
            }
        }
    }
    None
}

fn conflict_copy_diagnostic(copy: &str, original: &str, provider: &str) -> Diagnostic {
    Diagnostic {
        path: copy.to_string(),
        kind: DiagnosticKind::ConflictCopy,
        message: format!(
            "This file may be a {provider} conflict copy of {original}. It remains an ordinary file and was not changed."
        ),
    }
}

/// The app's own files hold state that belongs together, so a Syncthing conflict copy among
/// them means two devices edited it apart and the set may now disagree (REQ-STO-23). The walk
/// does not list `.notes-app`, so it is read here.
fn metadata_conflict_diagnostic(root: &Path) -> Option<Diagnostic> {
    let mut copies = WalkDir::new(root.join(".notes-app"))
        .follow_links(false)
        .into_iter()
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_type().is_file())
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .contains(".sync-conflict-")
        })
        .filter_map(|entry| {
            let relative = entry.path().strip_prefix(root).ok()?;
            Some(relative.to_string_lossy().replace('\\', "/"))
        })
        .collect::<Vec<_>>();
    copies.sort();
    let first = copies.first()?.clone();
    Some(Diagnostic {
        message: format!(
            "Syncthing kept two versions of {} of this vault's app files, so edits made while devices were offline may no longer agree with each other. Compare each copy with its original: {}.",
            copies.len(),
            copies.join(", ")
        ),
        path: first,
        kind: DiagnosticKind::MetadataConflict,
    })
}

/// Records case collisions, and conflict copies whose original exists beside them with
/// different content (D51). A name match alone never decides. Sizes come from the walk;
/// same-size notes are returned so the indexed hashes can decide.
fn record_path_diagnostics(
    entries: &[TreeEntry],
    meta: &[FileMeta],
    by_path: &HashMap<String, u32>,
    patterns: &[ConflictPattern],
    issues: &mut Issues,
) -> Vec<ConflictCandidate> {
    let mut paths_by_folded = HashMap::<String, Vec<String>>::new();
    let mut same_size = Vec::new();
    for entry in entries {
        paths_by_folded
            .entry(entry.path.to_lowercase())
            .or_default()
            .push(entry.path.clone());

        let Some((original, provider)) = conflict_original(entry, entries, by_path, patterns)
        else {
            continue;
        };
        let size = |path: &str| {
            by_path
                .get(path)
                .and_then(|id| meta.get(*id as usize))
                .map(|meta| meta.size)
        };
        if size(&entry.path) != size(&original) {
            issues.push(conflict_copy_diagnostic(&entry.path, &original, provider));
        } else if entry.kind == EntryKind::Note {
            same_size.push(ConflictCandidate {
                copy: entry.path.clone(),
                original,
                provider: provider.to_string(),
            });
        }
    }

    for paths in paths_by_folded.values_mut().filter(|paths| paths.len() > 1) {
        paths.sort();
        for path in paths.iter() {
            issues.push(Diagnostic {
                path: path.clone(),
                kind: DiagnosticKind::CaseCollision,
                message: format!(
                    "This path differs only by letter case from {}.",
                    paths.iter().find(|other| *other != path).unwrap()
                ),
            });
        }
    }
    same_size
}

impl Vault {
    /// Walks `root` once, reading metadata only. Symlinks are not followed. Conflict copies
    /// are recognized by the shipped patterns.
    pub fn open(root: impl AsRef<Path>) -> Result<Vault> {
        Self::open_with_conflict_patterns(root, &default_conflict_patterns())
    }

    /// `open` with the conflict-copy patterns from the device-local `sync.json` (D61).
    pub fn open_with_conflict_patterns(
        root: impl AsRef<Path>,
        conflict_patterns: &[ConflictPattern],
    ) -> Result<Vault> {
        let started = Instant::now();
        let given = root.as_ref();
        let root = given.canonicalize().map_err(|source| Error::Io {
            path: given.to_path_buf(),
            source,
        })?;
        if !root.is_dir() {
            return Err(Error::NotAFolder(root));
        }

        let mut walker = WalkDir::new(&root)
            .follow_links(false)
            .sort_by(|a, b| {
                let (a_dir, b_dir) = (a.file_type().is_dir(), b.file_type().is_dir());
                b_dir.cmp(&a_dir).then_with(|| {
                    a.file_name()
                        .to_string_lossy()
                        .to_lowercase()
                        .cmp(&b.file_name().to_string_lossy().to_lowercase())
                })
            })
            .into_iter()
            .filter_entry(|e| !is_hidden(e));

        let mut entries = Vec::new();
        let mut meta = Vec::new();
        let mut by_path = HashMap::new();
        let mut by_stem: HashMap<String, Vec<u32>> = HashMap::new();
        let mut issues = Issues::default();
        // Set when a folder in the walk carries cloud-files attributes (D65).
        let mut possibly_remote = false;
        let mut folder_at_depth: Vec<u32> = Vec::new(); // latest folder id at each depth
        let (mut folders, mut notes, mut attachments, mut note_bytes) = (0u32, 0u32, 0u32, 0u64);

        while let Some(item) = walker.next() {
            let entry = match item {
                Ok(e) => e,
                Err(err) => {
                    let path = err.path().map(|p| lossy_rel(&root, p)).unwrap_or_default();
                    issues.push(Diagnostic {
                        path,
                        kind: DiagnosticKind::UnreadableFolder,
                        message: err.to_string(),
                    });
                    continue;
                }
            };
            if entry.depth() == 0 {
                continue;
            }
            let ft = entry.file_type();
            let Some(rel) = utf8_rel(&root, entry.path()) else {
                issues.push(Diagnostic {
                    path: lossy_rel(&root, entry.path()),
                    kind: DiagnosticKind::NameNotUtf8,
                    message: "The name is not valid UTF-8, so it is left out.".into(),
                });
                if ft.is_dir() {
                    walker.skip_current_dir();
                }
                continue;
            };
            if ft.is_symlink() {
                issues.push(Diagnostic {
                    path: rel,
                    kind: DiagnosticKind::Symlink,
                    message: "Symbolic links are not followed.".into(),
                });
                continue;
            }
            if !ft.is_dir() && !ft.is_file() {
                issues.push(Diagnostic {
                    path: rel,
                    kind: DiagnosticKind::SpecialFile,
                    message: "Not a regular file or folder.".into(),
                });
                continue;
            }
            let file_meta = match entry.metadata() {
                Ok(m) => {
                    if ft.is_dir() && crate::storage::has_cloud_attributes(&m) {
                        possibly_remote = true;
                    }
                    FileMeta {
                        size: if ft.is_file() { m.len() } else { 0 },
                        mtime_ms: mtime_ms(&m),
                        availability: if ft.is_file() {
                            content_availability(&m)
                        } else {
                            ContentAvailability::Available
                        },
                    }
                }
                Err(err) => {
                    issues.push(Diagnostic {
                        path: rel,
                        kind: if ft.is_dir() {
                            DiagnosticKind::UnreadableFolder
                        } else {
                            DiagnosticKind::UnreadableFile
                        },
                        message: err.to_string(),
                    });
                    if ft.is_dir() {
                        walker.skip_current_dir();
                    }
                    continue;
                }
            };

            let depth = (entry.depth() - 1) as u16;
            folder_at_depth.truncate(depth as usize);
            let parent = folder_at_depth.last().copied();
            let id = entries.len() as u32;
            let kind = if ft.is_dir() {
                folders += 1;
                folder_at_depth.push(id);
                EntryKind::Folder
            } else if is_note(entry.path()) {
                notes += 1;
                note_bytes += file_meta.size;
                let stem = Path::new(&rel)
                    .file_stem()
                    .map(|s| name_fold(&s.to_string_lossy()))
                    .unwrap_or_default();
                by_stem.entry(stem).or_default().push(id);
                EntryKind::Note
            } else {
                attachments += 1;
                EntryKind::Attachment
            };
            by_path.insert(rel.clone(), id);
            entries.push(TreeEntry {
                id,
                name: rel.rsplit('/').next().unwrap_or(&rel).to_string(),
                path: rel,
                depth,
                kind,
                parent,
            });
            meta.push(file_meta);
        }

        let conflict_candidates =
            record_path_diagnostics(&entries, &meta, &by_path, conflict_patterns, &mut issues);
        issues.list.extend(metadata_conflict_diagnostic(&root));
        let possibly_remote = possibly_remote
            || crate::storage::filesystem_kind(&root).possibly_remote()
            || crate::storage::has_cloud_attributes_above(&root);
        if possibly_remote {
            issues.push(Diagnostic {
                path: String::new(),
                kind: DiagnosticKind::PossiblyRemote,
                message: "This vault is on a network drive or remote filesystem. It opens in a cautious mode: slow or failed reads mark a note unavailable, never deleted.".into(),
            });
        }
        let info = VaultInfo {
            name: root
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| root.to_string_lossy().into_owned()),
            root: root.to_string_lossy().into_owned(),
            folder_count: folders,
            note_count: notes,
            attachment_count: attachments,
            note_bytes,
            diagnostic_count: issues.list.len() as u32,
            scan_ms: started.elapsed().as_secs_f64() * 1000.0,
        };
        Ok(Vault {
            root,
            entries,
            meta,
            by_path,
            by_stem,
            conflict_candidates,
            possibly_remote,
            diagnostics: Mutex::new(issues),
            active_downloads: Mutex::new(HashSet::new()),
            diagnostic_notifier: Mutex::new(None),
            info,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn info(&self) -> &VaultInfo {
        &self.info
    }

    pub fn entries(&self) -> &[TreeEntry] {
        &self.entries
    }

    pub fn entry(&self, id: u32) -> Option<&TreeEntry> {
        self.entries.get(id as usize)
    }

    pub fn meta(&self, id: u32) -> Option<FileMeta> {
        self.meta.get(id as usize).copied()
    }

    /// Every problem found so far: by the walk, and by later reads.
    /// True when the vault is on a network or FUSE filesystem (D51).
    pub fn possibly_remote(&self) -> bool {
        self.possibly_remote
    }

    /// Probable conflict copies whose original has the same size. A caller with indexed
    /// hashes reports the ones whose content differs.
    pub(crate) fn conflict_candidates(&self) -> &[ConflictCandidate] {
        &self.conflict_candidates
    }

    pub(crate) fn conflict_copy_diagnostic(candidate: &ConflictCandidate) -> Diagnostic {
        conflict_copy_diagnostic(&candidate.copy, &candidate.original, &candidate.provider)
    }

    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        let mut diagnostics = self.diagnostics.lock().unwrap().list.clone();
        diagnostics.extend(
            self.active_downloads
                .lock()
                .unwrap()
                .iter()
                .map(|path| Diagnostic {
                    path: path.clone(),
                    kind: DiagnosticKind::Downloading,
                    message: "Downloading this note from its sync provider.".into(),
                }),
        );
        diagnostics
    }

    pub fn diagnostic_count(&self) -> usize {
        self.diagnostics.lock().unwrap().list.len()
    }

    pub(crate) fn record_diagnostic(
        &self,
        path: &str,
        kind: DiagnosticKind,
        message: impl Into<String>,
    ) {
        self.diagnostics.lock().unwrap().push(Diagnostic {
            path: path.to_string(),
            kind,
            message: message.into(),
        });
    }

    pub(crate) fn clear_diagnostics(&self, path: &str, kinds: &[DiagnosticKind]) {
        let mut issues = self.diagnostics.lock().unwrap();
        issues
            .list
            .retain(|issue| issue.path != path || !kinds.contains(&issue.kind));
        for kind in kinds {
            issues.seen.remove(&(path.to_string(), *kind));
        }
    }

    pub(crate) fn needs_hydration(&self, rel: &str) -> bool {
        let Some(entry) = self.lookup(rel).ok() else {
            return false;
        };
        let cached = self
            .meta
            .get(entry.id as usize)
            .is_some_and(|meta| meta.availability == ContentAvailability::Unavailable);
        std::fs::metadata(self.abs_path(entry))
            .map(|metadata| content_availability(&metadata) == ContentAvailability::Unavailable)
            .unwrap_or(cached)
    }

    /// Notes the walk found only in the cloud.
    pub(crate) fn cloud_only_notes(&self) -> impl Iterator<Item = &str> {
        self.notes()
            .filter(|note| {
                self.meta
                    .get(note.id as usize)
                    .is_some_and(|meta| meta.availability == ContentAvailability::Unavailable)
            })
            .map(|note| note.path.as_str())
    }

    /// Notes that were only in the cloud at the walk and are local now. Looks at file
    /// metadata alone, which downloads nothing.
    pub(crate) fn downloaded_since_walk(&self) -> Vec<String> {
        self.cloud_only_notes()
            .filter(|path| !self.needs_hydration(path))
            .map(str::to_string)
            .collect()
    }

    /// An old index path is removed only when metadata confirms that the prior file is gone.
    pub(crate) fn confirms_note_gone(&self, rel: &str) -> bool {
        match std::fs::symlink_metadata(self.root.join(rel)) {
            Err(error) => error.kind() == std::io::ErrorKind::NotFound,
            Ok(metadata) => !metadata.is_file() || self.respelled(rel),
        }
    }

    /// Whether `rel` only finds a file because the file system ignores how a name is spelled:
    /// the walk lists that file under another letter case or Unicode form. A rename that
    /// changes only those leaves the old spelling openable on macOS and Windows.
    fn respelled(&self, rel: &str) -> bool {
        if self.by_path.contains_key(rel) {
            return false;
        }
        let wanted = name_fold(rel);
        self.notes().any(|note| {
            name_fold(&note.path) == wanted
                && same_entry(&self.root.join(rel), &self.root.join(&note.path))
        })
    }

    pub(crate) fn begin_download(&self, rel: &str) -> bool {
        let inserted = self
            .active_downloads
            .lock()
            .unwrap()
            .insert(rel.to_string());
        if inserted {
            self.notify_diagnostics_changed(rel, true);
        }
        inserted
    }

    pub(crate) fn end_download(&self, rel: &str) {
        if self.active_downloads.lock().unwrap().remove(rel) {
            self.notify_diagnostics_changed(rel, false);
        }
    }

    pub(crate) fn set_diagnostic_notifier(&self, notifier: DiagnosticNotifier) {
        *self.diagnostic_notifier.lock().unwrap() = Some(notifier);
    }

    fn notify_diagnostics_changed(&self, path: &str, active: bool) {
        if let Some(notifier) = self.diagnostic_notifier.lock().unwrap().clone() {
            notifier(path.to_string(), active);
        }
    }

    #[cfg(test)]
    pub(crate) fn mark_unavailable_for_test(&mut self, rel: &str) {
        if let Some(entry) = self.by_path.get(rel)
            && let Some(meta) = self.meta.get_mut(*entry as usize)
        {
            meta.availability = ContentAvailability::Unavailable;
        }
    }

    /// Absolute path of an entry found by the walk.
    pub(crate) fn abs_path(&self, entry: &TreeEntry) -> PathBuf {
        self.root.join(&entry.path)
    }

    /// Looks a relative path up in the walk's results. Anything not found by the walk
    /// (including `..` tricks and absolute paths) is refused, so callers can never reach
    /// a file outside the vault.
    pub fn lookup(&self, rel: &str) -> Result<&TreeEntry> {
        let clean = Path::new(rel)
            .components()
            .all(|c| matches!(c, Component::Normal(_)));
        if !clean {
            return Err(Error::NotInVault(rel.to_string()));
        }
        self.by_path
            .get(rel)
            .and_then(|id| self.entry(*id))
            .ok_or_else(|| Error::NotInVault(rel.to_string()))
    }

    /// Notes in display order.
    pub fn notes(&self) -> impl Iterator<Item = &TreeEntry> {
        self.entries.iter().filter(|e| e.kind == EntryKind::Note)
    }

    /// Resolves a `[[link]]` target the way Obsidian does for the common cases: an exact
    /// relative path first, then a note or attachment name anywhere in the vault,
    /// preferring the shortest path. Headings (`#`) and aliases (`|`) are ignored here.
    pub fn resolve_link(&self, target: &str) -> Option<&TreeEntry> {
        let name = target.split(['#', '|']).next().unwrap_or("").trim();
        if name.is_empty() {
            return None;
        }

        if let Ok(entry) = self.lookup(name)
            && entry.kind == EntryKind::Attachment
        {
            return Some(entry);
        }

        let with_ext = if is_note(Path::new(name)) {
            name.to_string()
        } else {
            format!("{name}.md")
        };
        if let Ok(entry) = self.lookup(&with_ext) {
            return Some(entry);
        }
        let stem = name_fold(&Path::new(&with_ext).file_stem()?.to_string_lossy());
        let wanted = name_fold(&with_ext);
        let has_folder = with_ext.contains('/');
        let note = self
            .by_stem
            .get(&stem)
            .into_iter()
            .flatten()
            .filter_map(|id| self.entry(*id))
            .filter(|entry| {
                let path = name_fold(&entry.path);
                !has_folder || path == wanted || path.ends_with(&format!("/{wanted}"))
            })
            .min_by_key(|entry| (entry.path.len(), entry.path.clone()));
        if note.is_some() {
            return note;
        }

        let filename = name_fold(Path::new(name).file_name()?.to_str()?);
        let wanted = name_fold(name);
        let has_folder = name.contains('/');
        self.entries
            .iter()
            .filter(|entry| entry.kind == EntryKind::Attachment)
            .filter(|entry| name_fold(&entry.name) == filename)
            .filter(|entry| {
                let path = name_fold(&entry.path);
                !has_folder || path == wanted || path.ends_with(&format!("/{wanted}"))
            })
            .min_by_key(|entry| (entry.path.len(), entry.path.clone()))
    }
}

/// Whether two paths are one entry on disk.
#[cfg(unix)]
pub(crate) fn same_entry(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let id = |p| {
        std::fs::symlink_metadata(p)
            .map(|m| (m.dev(), m.ino()))
            .ok()
    };
    id(a).is_some() && id(a) == id(b)
}

#[cfg(not(unix))]
pub(crate) fn same_entry(a: &Path, b: &Path) -> bool {
    matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

/// How names are compared when a link looks for a file: letter case and the Unicode form of
/// an accented letter do not count. An exact path is always tried first.
pub(crate) fn name_fold(name: &str) -> String {
    name.nfc().collect::<String>().to_lowercase()
}

fn utf8_rel(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let parts: Option<Vec<&str>> = rel.components().map(|c| c.as_os_str().to_str()).collect();
    Some(parts?.join("/"))
}

fn lossy_rel(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fs;

    pub(crate) fn sample() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        fs::create_dir_all(p.join("Group/Archive")).unwrap();
        fs::create_dir_all(p.join(".obsidian")).unwrap();
        fs::write(p.join(".obsidian/app.json"), "{}").unwrap();
        fs::write(p.join("b note.md"), "# B\nsee [[Entry]]").unwrap();
        fs::write(p.join("A note.md"), "# A").unwrap();
        fs::write(p.join("Group/Entry.md"), "entry text").unwrap();
        fs::write(p.join("Group/Archive/Entry.md"), "old entry").unwrap();
        fs::write(p.join("Group/diagram.png"), [0u8, 1, 2]).unwrap();
        dir
    }

    #[test]
    fn conflict_copies_need_an_original_beside_them_and_case_collisions_are_flagged() {
        let files = [
            ("Notes.md", EntryKind::Note, 10),
            ("notes.md", EntryKind::Note, 10),
            ("Report.md", EntryKind::Note, 10),
            ("Report (2).md", EntryKind::Note, 12),
            ("Report 2.md", EntryKind::Note, 11),
            (
                "Notes (Alex's conflicted copy 2026-12-07).md",
                EntryKind::Note,
                9,
            ),
            (
                "Notes.sync-conflict-20261207-101500-ABCDEF7.md",
                EntryKind::Note,
                9,
            ),
            ("Notes-DESKTOP-AB12.md", EntryKind::Note, 10),
            ("Orphan (2).md", EntryKind::Note, 4),
            (
                "Orphan.sync-conflict-20261207-101500-ABCDEF7.md",
                EntryKind::Note,
                4,
            ),
            ("Report-draft.md", EntryKind::Note, 10),
            ("img.png", EntryKind::Attachment, 3),
            ("img 2.png", EntryKind::Attachment, 3),
        ];
        let entries = files
            .iter()
            .enumerate()
            .map(|(id, (path, kind, _))| TreeEntry {
                id: id as u32,
                path: (*path).into(),
                name: (*path).into(),
                depth: 0,
                kind: *kind,
                parent: None,
            })
            .collect::<Vec<_>>();
        let meta = files
            .iter()
            .map(|(_, _, size)| FileMeta {
                size: *size,
                ..FileMeta::default()
            })
            .collect::<Vec<_>>();
        let by_path = entries
            .iter()
            .map(|entry| (entry.path.clone(), entry.id))
            .collect::<HashMap<_, _>>();
        let mut issues = Issues::default();
        let same_size = record_path_diagnostics(
            &entries,
            &meta,
            &by_path,
            &default_conflict_patterns(),
            &mut issues,
        );

        let kinds = issues
            .list
            .iter()
            .map(|issue| (issue.path.as_str(), issue.kind))
            .collect::<HashSet<_>>();
        assert!(kinds.contains(&("Notes.md", DiagnosticKind::CaseCollision)));
        assert!(kinds.contains(&("notes.md", DiagnosticKind::CaseCollision)));
        for copy in [
            "Report (2).md",
            "Report 2.md",
            "Notes (Alex's conflicted copy 2026-12-07).md",
            "Notes.sync-conflict-20261207-101500-ABCDEF7.md",
        ] {
            assert!(
                kinds.contains(&(copy, DiagnosticKind::ConflictCopy)),
                "{copy}"
            );
        }
        // No original beside it: a name match alone never decides.
        assert!(!kinds.contains(&("Orphan (2).md", DiagnosticKind::ConflictCopy)));
        assert!(!kinds.contains(&(
            "Orphan.sync-conflict-20261207-101500-ABCDEF7.md",
            DiagnosticKind::ConflictCopy
        )));
        // Same size: the indexed hashes decide; an attachment of the same size is left alone.
        assert!(!kinds.contains(&("Notes-DESKTOP-AB12.md", DiagnosticKind::ConflictCopy)));
        assert!(!kinds.contains(&("img 2.png", DiagnosticKind::ConflictCopy)));
        assert_eq!(
            same_size,
            [
                ConflictCandidate {
                    copy: "Notes-DESKTOP-AB12.md".into(),
                    original: "Notes.md".into(),
                    provider: "OneDrive".into(),
                },
                ConflictCandidate {
                    copy: "Report-draft.md".into(),
                    original: "Report.md".into(),
                    provider: "OneDrive".into(),
                },
            ]
        );
        assert_eq!(entries[3].path, "Report (2).md");
    }

    #[test]
    fn active_download_is_visible_as_a_diagnostic() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Note.md"), "text").unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        assert!(vault.begin_download("Note.md"));
        assert!(vault.diagnostics().iter().any(|diagnostic| {
            diagnostic.path == "Note.md" && diagnostic.kind == DiagnosticKind::Downloading
        }));
        vault.end_download("Note.md");
        assert!(!vault.diagnostics().iter().any(|diagnostic| {
            diagnostic.path == "Note.md" && diagnostic.kind == DiagnosticKind::Downloading
        }));
    }

    #[test]
    fn walk_orders_folders_first_and_skips_hidden() {
        let dir = sample();
        let v = Vault::open(dir.path()).unwrap();
        let paths: Vec<_> = v.entries().iter().map(|e| e.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "Group",
                "Group/Archive",
                "Group/Archive/Entry.md",
                "Group/diagram.png",
                "Group/Entry.md",
                "A note.md",
                "b note.md",
            ]
        );
        let info = v.info();
        assert_eq!(
            (info.folder_count, info.note_count, info.attachment_count),
            (2, 4, 1)
        );
        assert_eq!(info.note_bytes, (17 + 3 + 10 + 9) as u64);
        assert_eq!(info.diagnostic_count, 0);
        let plan = v.lookup("Group/Archive/Entry.md").unwrap();
        assert_eq!(plan.depth, 2);
        assert_eq!(v.entry(plan.parent.unwrap()).unwrap().path, "Group/Archive");
    }

    #[test]
    fn lookup_refuses_paths_outside_the_vault() {
        let dir = sample();
        let v = Vault::open(dir.path()).unwrap();
        assert!(v.lookup("../etc/passwd").is_err());
        assert!(v.lookup("/etc/passwd").is_err());
        assert!(v.lookup(".obsidian/app.json").is_err());
    }

    #[test]
    fn links_resolve_to_the_shortest_path() {
        let dir = sample();
        let v = Vault::open(dir.path()).unwrap();
        assert_eq!(v.resolve_link("Entry").unwrap().path, "Group/Entry.md");
        assert_eq!(
            v.resolve_link("Entry#Heading").unwrap().path,
            "Group/Entry.md"
        );
        assert_eq!(
            v.resolve_link("Archive/Entry").unwrap().path,
            "Group/Archive/Entry.md"
        );
        assert!(v.resolve_link("Missing").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn skipped_things_are_reported_not_dropped() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = sample();
        let p = dir.path();
        symlink(p.join("A note.md"), p.join("alias.md")).unwrap();
        fs::create_dir(p.join("Locked")).unwrap();
        fs::write(p.join("Locked/secret.md"), "x").unwrap();
        fs::set_permissions(p.join("Locked"), fs::Permissions::from_mode(0o000)).unwrap();

        let v = Vault::open(p).unwrap();
        // Root can read anything; only check the folder when the lock actually held.
        let lock_held = fs::read_dir(p.join("Locked")).is_err();
        fs::set_permissions(p.join("Locked"), fs::Permissions::from_mode(0o755)).unwrap();

        let kinds: Vec<_> = v
            .diagnostics()
            .iter()
            .map(|i| (i.path.clone(), i.kind))
            .collect();
        assert!(
            kinds.contains(&("alias.md".into(), DiagnosticKind::Symlink)),
            "{kinds:?}"
        );
        if lock_held {
            assert!(
                kinds.contains(&("Locked".into(), DiagnosticKind::UnreadableFolder)),
                "{kinds:?}"
            );
        }
        assert_eq!(v.info().diagnostic_count as usize, v.diagnostic_count());
    }
}

#[cfg(all(test, unix))]
mod respelling_tests {
    use super::*;

    #[test]
    fn a_note_respelled_only_in_letter_case_is_gone_from_its_old_spelling() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("target.md"), "").unwrap();
        std::fs::write(dir.path().join("other.md"), "").unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        // Where letter case is ignored, the old spelling still opens the renamed file.
        // A disk that ignores case has that name already, and no second file can be made.
        if dir.path().join("Target.md").exists() {
            std::fs::rename(dir.path().join("target.md"), dir.path().join("Target.md")).unwrap();
            let vault = Vault::open(dir.path()).unwrap();
            assert!(vault.confirms_note_gone("target.md"));
            return;
        }
        std::fs::hard_link(dir.path().join("target.md"), dir.path().join("Target.md")).unwrap();
        // A file of its own that the walk has not seen yet is not the listed one.
        std::fs::write(dir.path().join("Other.md"), "x").unwrap();
        assert!(vault.confirms_note_gone("Target.md"));
        assert!(!vault.confirms_note_gone("target.md"));
        assert!(!vault.confirms_note_gone("Other.md"));
    }

    #[test]
    fn syncthing_conflict_copies_among_app_files_are_warned_about() {
        let dir = tempfile::tempdir().unwrap();
        let themes = dir.path().join(".notes-app/themes");
        std::fs::create_dir_all(&themes).unwrap();
        std::fs::write(themes.join("a.json"), "{}").unwrap();
        let warned = |root: &Path| {
            Vault::open(root)
                .unwrap()
                .diagnostics()
                .into_iter()
                .filter(|issue| issue.kind == DiagnosticKind::MetadataConflict)
                .map(|issue| issue.path)
                .collect::<Vec<_>>()
        };
        assert!(warned(dir.path()).is_empty());

        std::fs::write(
            themes.join("a.sync-conflict-20261207-101500-ABCDEF7.json"),
            "{}",
        )
        .unwrap();
        assert_eq!(
            warned(dir.path()),
            [".notes-app/themes/a.sync-conflict-20261207-101500-ABCDEF7.json"]
        );
    }
}

#[cfg(test)]
mod cloud_tests {
    use super::*;

    #[test]
    fn a_note_that_has_been_downloaded_since_the_walk_is_noticed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Alpha.md"), "").unwrap();
        let mut vault = Vault::open(dir.path()).unwrap();
        assert!(vault.downloaded_since_walk().is_empty());
        // The file is local now; the walk saw it in the cloud.
        vault.mark_unavailable_for_test("Alpha.md");
        assert_eq!(vault.downloaded_since_walk(), ["Alpha.md"]);
    }
}
