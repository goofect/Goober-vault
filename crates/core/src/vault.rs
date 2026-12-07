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

/// Checks platform metadata without opening the file, which could start a provider download.
pub(crate) fn content_availability(metadata: &std::fs::Metadata) -> ContentAvailability {
    #[cfg(target_os = "macos")]
    {
        use std::os::darwin::fs::MetadataExt;
        // SF_DATALESS in <sys/stat.h>. APFS keeps metadata while evicting file contents.
        if crate::note::macos_content_unavailable(metadata.st_flags()) {
            return ContentAvailability::Unavailable;
        }
    }

    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if crate::note::windows_content_unavailable(metadata.file_attributes()) {
            return ContentAvailability::Unavailable;
        }
    }

    ContentAvailability::Available
}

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
    /// The provider reports metadata but has evicted this file's contents.
    FileUnavailable,
    /// The app is fetching an evicted file's contents.
    Downloading,
    /// Hydration did not finish within the configured limit.
    HydrationTimeout,
    /// A filename looks like a sync-provider conflict copy; it remains an ordinary file.
    ConflictCopy,
    /// Two vault paths differ only by case.
    CaseCollision,
    /// The vault appears to use a cloud provider and a second sync engine.
    LayeredSync,
}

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
    /// Lower-cased note name without `.md` -> note ids, for resolving `[[links]]`.
    by_stem: HashMap<String, Vec<u32>>,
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

fn record_path_diagnostics(
    entries: &[TreeEntry],
    by_path: &HashMap<String, u32>,
    issues: &mut Issues,
) {
    let mut paths_by_folded = HashMap::<String, Vec<String>>::new();
    for entry in entries {
        paths_by_folded
            .entry(entry.path.to_lowercase())
            .or_default()
            .push(entry.path.clone());

        let lower_name = entry.name.to_lowercase();
        let marker_copy =
            lower_name.contains("conflicted copy") || lower_name.contains(".sync-conflict-");
        let numbered_copy = numbered_duplicate_original(entry).is_some_and(|original| {
            by_path
                .get(&original)
                .and_then(|id| entries.get(*id as usize))
                .is_some_and(|candidate| candidate.kind == EntryKind::Note)
        });
        if marker_copy || numbered_copy {
            issues.push(Diagnostic {
                path: entry.path.clone(),
                kind: DiagnosticKind::ConflictCopy,
                message: "This file may be a sync-provider conflict copy. It remains an ordinary file and was not changed.".into(),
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
}

fn numbered_duplicate_original(entry: &TreeEntry) -> Option<String> {
    if entry.kind != EntryKind::Note {
        return None;
    }
    let path = Path::new(&entry.path);
    let stem = path.file_stem()?.to_str()?;
    let (base, number) = stem.rsplit_once(" (")?;
    let number = number.strip_suffix(')')?;
    if base.is_empty() || number.parse::<u32>().ok().filter(|n| *n > 0).is_none() {
        return None;
    }
    let extension = path.extension()?.to_str()?;
    let parent = path.parent().filter(|parent| *parent != Path::new("."));
    Some(match parent {
        Some(parent) => parent
            .join(format!("{base}.{extension}"))
            .to_string_lossy()
            .replace('\\', "/"),
        None => format!("{base}.{extension}"),
    })
}

impl Vault {
    /// Walks `root` once, reading metadata only. Symlinks are not followed.
    pub fn open(root: impl AsRef<Path>) -> Result<Vault> {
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
                Ok(m) => FileMeta {
                    size: if ft.is_file() { m.len() } else { 0 },
                    mtime_ms: mtime_ms(&m),
                    availability: if ft.is_file() {
                        content_availability(&m)
                    } else {
                        ContentAvailability::Available
                    },
                },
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
                    .map(|s| s.to_string_lossy().to_lowercase())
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

        record_path_diagnostics(&entries, &by_path, &mut issues);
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

    /// An old index path is removed only when metadata confirms that the prior file is gone.
    pub(crate) fn confirms_note_gone(&self, rel: &str) -> bool {
        match std::fs::symlink_metadata(self.root.join(rel)) {
            Err(error) => error.kind() == std::io::ErrorKind::NotFound,
            Ok(metadata) => !metadata.is_file(),
        }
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
        let stem = Path::new(&with_ext)
            .file_stem()?
            .to_string_lossy()
            .to_lowercase();
        let wanted = with_ext.to_lowercase();
        let has_folder = with_ext.contains('/');
        let note = self
            .by_stem
            .get(&stem)
            .into_iter()
            .flatten()
            .filter_map(|id| self.entry(*id))
            .filter(|entry| {
                let path = entry.path.to_lowercase();
                !has_folder || path == wanted || path.ends_with(&format!("/{wanted}"))
            })
            .min_by_key(|entry| (entry.path.len(), entry.path.clone()));
        if note.is_some() {
            return note;
        }

        let filename = Path::new(name).file_name()?.to_str()?.to_lowercase();
        let wanted = name.to_lowercase();
        let has_folder = name.contains('/');
        self.entries
            .iter()
            .filter(|entry| entry.kind == EntryKind::Attachment)
            .filter(|entry| entry.name.to_lowercase() == filename)
            .filter(|entry| {
                let path = entry.path.to_lowercase();
                !has_folder || path == wanted || path.ends_with(&format!("/{wanted}"))
            })
            .min_by_key(|entry| (entry.path.len(), entry.path.clone()))
    }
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
        fs::create_dir_all(p.join("Projects/Archive")).unwrap();
        fs::create_dir_all(p.join(".obsidian")).unwrap();
        fs::write(p.join(".obsidian/app.json"), "{}").unwrap();
        fs::write(p.join("b note.md"), "# B\nsee [[Plan]]").unwrap();
        fs::write(p.join("A note.md"), "# A").unwrap();
        fs::write(p.join("Projects/Plan.md"), "plan text").unwrap();
        fs::write(p.join("Projects/Archive/Plan.md"), "old plan").unwrap();
        fs::write(p.join("Projects/diagram.png"), [0u8, 1, 2]).unwrap();
        dir
    }

    #[test]
    fn conflict_copies_and_case_only_collisions_are_flagged_without_renaming() {
        let entries = [
            ("Notes.md", EntryKind::Note),
            ("notes.md", EntryKind::Note),
            ("Report.md", EntryKind::Note),
            ("Report (2).md", EntryKind::Note),
            ("Conflicted copy of Notes.md", EntryKind::Note),
            ("Notes.sync-conflict-device.md", EntryKind::Note),
        ]
        .into_iter()
        .enumerate()
        .map(|(id, (path, kind))| TreeEntry {
            id: id as u32,
            path: path.into(),
            name: path.into(),
            depth: 0,
            kind,
            parent: None,
        })
        .collect::<Vec<_>>();
        let by_path = entries
            .iter()
            .map(|entry| (entry.path.clone(), entry.id))
            .collect::<HashMap<_, _>>();
        let mut issues = Issues::default();
        record_path_diagnostics(&entries, &by_path, &mut issues);

        let kinds = issues
            .list
            .iter()
            .map(|issue| (issue.path.as_str(), issue.kind))
            .collect::<HashSet<_>>();
        assert!(kinds.contains(&("Notes.md", DiagnosticKind::CaseCollision)));
        assert!(kinds.contains(&("notes.md", DiagnosticKind::CaseCollision)));
        assert!(kinds.contains(&("Report (2).md", DiagnosticKind::ConflictCopy)));
        assert!(kinds.contains(&("Conflicted copy of Notes.md", DiagnosticKind::ConflictCopy)));
        assert!(kinds.contains(&(
            "Notes.sync-conflict-device.md",
            DiagnosticKind::ConflictCopy
        )));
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
                "Projects",
                "Projects/Archive",
                "Projects/Archive/Plan.md",
                "Projects/diagram.png",
                "Projects/Plan.md",
                "A note.md",
                "b note.md",
            ]
        );
        let info = v.info();
        assert_eq!(
            (info.folder_count, info.note_count, info.attachment_count),
            (2, 4, 1)
        );
        assert_eq!(info.note_bytes, (16 + 3 + 9 + 8) as u64);
        assert_eq!(info.diagnostic_count, 0);
        let plan = v.lookup("Projects/Archive/Plan.md").unwrap();
        assert_eq!(plan.depth, 2);
        assert_eq!(
            v.entry(plan.parent.unwrap()).unwrap().path,
            "Projects/Archive"
        );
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
        assert_eq!(v.resolve_link("Plan").unwrap().path, "Projects/Plan.md");
        assert_eq!(
            v.resolve_link("plan#Heading").unwrap().path,
            "Projects/Plan.md"
        );
        assert_eq!(
            v.resolve_link("Archive/Plan").unwrap().path,
            "Projects/Archive/Plan.md"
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
