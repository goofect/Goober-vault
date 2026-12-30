//! File operations: create, rename or move (rewriting the links that point at what moved),
//! delete to the vault's `.trash` folder, and bring back from it.
//!
//! A rename touches several files, so it is planned in full first: which notes link to
//! what moves, and each one's text before and after. The plan is written to a journal
//! OUTSIDE the vault before anything changes. Then the move happens, then each linking
//! note is rewritten through the same revision-checked atomic write as a save. If the app
//! stops part way, `recover` finishes the journal the next time the vault opens: a note
//! still at its planned starting revision is rewritten, one already rewritten is left, and
//! one changed by someone else is left alone and reported. The last finished journal is
//! kept so the rename can be undone the same way.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::ops::Range;
use std::path::{Component, Path};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::index::IndexReader;
use crate::link_source::{link_parts, note_property_links, property_links};
use crate::markdown::{LinkKind, link_name, link_spans};
use crate::note::write_atomic;
use crate::vault::{EntryKind, TreeEntry, Vault, is_note, name_fold, same_entry};
use crate::{Error, Result};

/// What a rename did. Paths are vault-relative, after the move.
#[derive(Debug, Clone, Default, PartialEq, Serialize, TS)]
pub struct RenameReport {
    /// Every file and folder that moved, as (from, to).
    pub moved: Vec<(String, String)>,
    /// Notes whose links were rewritten to follow the move.
    pub rewritten: Vec<String>,
    /// Notes that link to what moved but changed after the rename was planned, so their
    /// links were left as they were.
    pub skipped: Vec<String>,
    /// Cloud-only notes the index has never read, so their links were not looked at.
    pub unchecked: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct NoteEdit {
    /// Where the note is before the move and after it (different when it moved too).
    before_path: String,
    after_path: String,
    before_hash: String,
    after_hash: String,
    before: String,
    after: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Journal {
    version: u32,
    from: String,
    to: String,
    moved: Vec<(String, String)>,
    notes: Vec<NoteEdit>,
    /// Notes with a link to follow that could not be read as text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    unreadable: Vec<String>,
    /// An undo: finishing it leaves nothing further to undo.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    undo: bool,
}

const JOURNAL_VERSION: u32 = 1;
const PENDING: &str = "rename.json";
const LAST: &str = "last-rename.json";

/// Characters Obsidian does not allow in file names, plus the path separator on Windows.
const FORBIDDEN: &[char] = &['*', '"', '\\', '<', '>', ':', '|', '?'];

/// Characters that cut a link short or end it, which Obsidian does not allow in names
/// either. Vaults may already hold such names, so only new ones are refused.
const UNLINKABLE: &[char] = &['#', '^', '[', ']'];

fn invalid(path: &str, why: &str) -> Error {
    Error::InvalidPath(format!("{path}: {why}"))
}

/// A vault-relative path the app may create: plain names joined by `/`, none hidden, none
/// with characters Obsidian refuses.
fn check_new_path(path: &str) -> Result<()> {
    if path.is_empty() || path.starts_with('/') || path.ends_with('/') {
        return Err(invalid(path, "not a path inside the vault"));
    }
    for c in Path::new(path).components() {
        let Component::Normal(name) = c else {
            return Err(invalid(path, "not a path inside the vault"));
        };
        let name = name.to_string_lossy();
        if name.starts_with('.') {
            return Err(invalid(path, "names starting with '.' are hidden"));
        }
        if name.trim() != name || name.is_empty() {
            return Err(invalid(path, "names cannot start or end with a space"));
        }
        if name
            .chars()
            .any(|ch| FORBIDDEN.contains(&ch) || ch.is_control())
        {
            return Err(invalid(path, "names cannot contain * \" \\ < > : | ?"));
        }
    }
    Ok(())
}

/// Refuses a path that would give something a name links cannot spell. Folders that already
/// exist keep theirs, and so does an entry moving under its own name (`kept`).
fn check_linkable(root: &Path, path: &str, kept: Option<&str>) -> Result<()> {
    let mut at = root.to_path_buf();
    let mut names = path.split('/').peekable();
    while let Some(name) = names.next() {
        at.push(name);
        let moving = names.peek().is_none() && kept == Some(name);
        if name.contains(UNLINKABLE) && !moving && !exists(&at) {
            return Err(invalid(path, "new names cannot contain # ^ [ ]"));
        }
    }
    Ok(())
}

/// The vault scan skips links, so nothing is created, moved or rewritten through a linked
/// folder.
fn check_no_linked_folder(root: &Path, path: &str) -> Result<()> {
    let mut folder = root.to_path_buf();
    for name in Path::new(path).components() {
        folder.push(name);
        if fs::symlink_metadata(&folder).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Err(invalid(path, "links are not part of the vault"));
        }
    }
    Ok(())
}

fn io_err(path: &Path) -> impl FnOnce(io::Error) -> Error + '_ {
    move |source| Error::Io {
        path: path.to_path_buf(),
        source,
    }
}

fn exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// Whether the folder lists `path` under exactly this spelling.
fn listed(path: &Path) -> bool {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return false;
    };
    fs::read_dir(dir).is_ok_and(|entries| entries.flatten().any(|e| e.file_name() == name))
}

/// Whether moving `from` to `to` would replace something. A case-only rename on a
/// case-insensitive disk finds `from` itself at `to`; anywhere else it is another entry.
fn occupied(root: &Path, from: &str, to: &str) -> bool {
    let (a, b) = (root.join(from), root.join(to));
    exists(&b) && !(from.to_lowercase() == to.to_lowercase() && same_entry(&a, &b))
}

/// Renames without replacing: a file that appeared at `to` after the earlier check is kept.
fn rename_no_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(any(target_os = "macos", all(target_os = "linux", target_env = "gnu")))]
    {
        use std::os::unix::ffi::OsStrExt;
        let c = |path: &Path| std::ffi::CString::new(path.as_os_str().as_bytes());
        let (a, b) = (c(from)?, c(to)?);
        // SAFETY: both are NUL-terminated strings that outlive the call.
        #[cfg(target_os = "macos")]
        let code = unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_EXCL) };
        #[cfg(target_os = "linux")]
        // SAFETY: as above.
        let code = unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                a.as_ptr(),
                libc::AT_FDCWD,
                b.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        if code == 0 {
            return Ok(());
        }
        let error = std::io::Error::last_os_error();
        if !matches!(
            error.raw_os_error(),
            Some(libc::ENOTSUP | libc::EINVAL | libc::ENOSYS)
        ) {
            return Err(error);
        }
    }
    // shortcut: check then rename where the filesystem or platform has no atomic form.
    if exists(to) {
        return Err(std::io::ErrorKind::AlreadyExists.into());
    }
    fs::rename(from, to)
}

#[cfg(unix)]
pub(crate) fn sync_dir(dir: &Path) {
    if let Ok(f) = File::open(dir) {
        let _ = f.sync_all();
    }
}

#[cfg(not(unix))]
pub(crate) fn sync_dir(_dir: &Path) {}

fn nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

/// Writes a new file without ever replacing one: through a temporary file that is then
/// linked into place, which fails if the name is taken. Where links are not supported,
/// it falls back to creating the file directly.
fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("no parent folder"))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    let tmp = dir.join(crate::note::temp_name(&name, nanos()));
    let result = (|| {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        match fs::hard_link(&tmp, path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(e),
            Err(_) => {
                let mut f = OpenOptions::new().write(true).create_new(true).open(path)?;
                f.write_all(bytes)?;
                f.sync_all()
            }
        }
    })();
    let _ = fs::remove_file(&tmp);
    if result.is_ok() {
        sync_dir(dir);
    }
    result
}

/// Creates a note. `.md` is added when the path has no extension; the note must not exist.
/// Returns the path created.
pub fn create_note(root: &Path, path: &str, text: &str) -> Result<String> {
    let path = if Path::new(path).extension().is_some() {
        path.to_string()
    } else {
        format!("{path}.md")
    };
    check_new_path(&path)?;
    if !is_note(Path::new(&path)) {
        return Err(invalid(&path, "a note must end in .md"));
    }
    check_linkable(root, &path, None)?;
    check_no_linked_folder(root, &path)?;
    let abs = root.join(&path);
    if let Some(dir) = abs.parent() {
        fs::create_dir_all(dir).map_err(io_err(dir))?;
    }
    write_new(&abs, text.as_bytes()).map_err(|source| {
        if source.kind() == io::ErrorKind::AlreadyExists {
            Error::AlreadyExists(path.clone())
        } else {
            Error::Io {
                path: abs.clone(),
                source,
            }
        }
    })?;
    Ok(path)
}

/// Creates a file at `name` (a path in the vault whose folder exists), or under a free variant
/// of it (" 2", " 3"… before the extension). Never replaces a file. Returns the path created.
pub fn create_free_file(root: &Path, name: &str, bytes: &[u8]) -> Result<String> {
    create_unclaimed_file(root, name, |_| false, bytes)
}

/// `create_free_file` that also skips any bare file name `claimed` elsewhere.
pub(crate) fn create_unclaimed_file(
    root: &Path,
    name: &str,
    claimed: impl Fn(&str) -> bool,
    bytes: &[u8],
) -> Result<String> {
    check_new_path(name)?;
    let (folder, file) = match name.rsplit_once('/') {
        Some((folder, file)) => (Some(folder), file),
        None => (None, name),
    };
    let dir = folder.map_or_else(|| root.to_path_buf(), |folder| root.join(folder));
    loop {
        let free = free_name(&dir, file, &claimed);
        let path = folder.map_or_else(|| free.clone(), |folder| format!("{folder}/{free}"));
        check_no_linked_folder(root, &path)?;
        let abs = root.join(&path);
        match write_new(&abs, bytes) {
            Ok(()) => return Ok(path),
            // Another writer took the name between the check and the write: try the next.
            Err(source) if source.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(source) => return Err(Error::Io { path: abs, source }),
        }
    }
}

/// Creates a folder (and any missing folders above it).
pub fn create_folder(root: &Path, path: &str) -> Result<()> {
    check_new_path(path)?;
    check_linkable(root, path, None)?;
    check_no_linked_folder(root, path)?;
    let abs = root.join(path);
    if exists(&abs) {
        return Err(Error::AlreadyExists(path.to_string()));
    }
    fs::create_dir_all(&abs).map_err(io_err(&abs))
}

/// A free name in `dir` for `name`: itself, or with " 2", " 3"… before the extension.
fn free_name(dir: &Path, name: &str, claimed: impl Fn(&str) -> bool) -> String {
    let free = |name: &str| !exists(&dir.join(name)) && !claimed(name);
    if free(name) {
        return name.to_string();
    }
    let p = Path::new(name);
    let stem = p
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = p
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    (2..)
        .map(|n| format!("{stem} {n}{ext}"))
        .find(|candidate| free(candidate))
        .unwrap()
}

/// Moves a note, attachment or folder into the vault's `.trash` folder, as Obsidian's
/// "move to Obsidian trash" does. Links to it are left as they are. Returns its path in
/// the trash, relative to the vault. A trash path `claimed` by the catalog is not reused.
pub fn trash(vault: &Vault, path: &str, claimed: impl Fn(&str) -> bool) -> Result<String> {
    let entry = vault.lookup(path)?;
    let root = vault.root();
    let bin = root.join(".trash");
    // A linked `.trash` would take what is deleted out of the vault while reporting
    // `.trash/name`.
    if fs::symlink_metadata(&bin).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(invalid(
            path,
            ".trash is a link to another folder, so nothing was deleted",
        ));
    }
    fs::create_dir_all(&bin).map_err(io_err(&bin))?;
    let name = free_name(&bin, &entry.name, |name| claimed(&format!(".trash/{name}")));
    let from = root.join(&entry.path);
    let to = bin.join(&name);
    write_origin(root, &name, &entry.path);
    if let Err(source) = rename_no_replace(&from, &to) {
        remove_origin(root, &name);
        return Err(io_err(&from)(source));
    }
    sync_dir(&bin);
    Ok(format!(".trash/{name}"))
}

/// Where each thing in `.trash` was, in one file per thing, so that two synced devices never
/// write the same file. What is in the trash is only ever read from `.trash` itself.
const TRASH_ORIGINS: &str = ".notes-app/trash";

#[derive(Serialize, Deserialize)]
struct TrashOrigin {
    from: String,
    trashed_ms: u64,
}

/// One thing in the vault's `.trash` folder (REQ-STO-30).
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct TrashEntry {
    /// Its name in `.trash`, which may have a number added.
    pub name: String,
    pub kind: EntryKind,
    /// The path it had in the vault. None when something else put it in the trash.
    pub from: Option<String>,
    #[ts(type = "number | null")]
    pub trashed_ms: Option<u64>,
}

/// The place of a trash entry's origin file, unless that is behind a link.
fn origin_path(root: &Path, name: &str) -> Option<std::path::PathBuf> {
    let path = format!("{TRASH_ORIGINS}/{name}.json");
    check_no_linked_folder(root, &path).ok()?;
    Some(root.join(path))
}

/// Failing to write it is no reason to refuse a delete: the entry is then restored to the top.
fn write_origin(root: &Path, name: &str, from: &str) {
    let origin = TrashOrigin {
        from: from.to_string(),
        trashed_ms: u64::try_from(nanos() / 1_000_000).unwrap_or_default(),
    };
    remove_origin(root, name);
    if let (Some(path), Ok(json)) = (origin_path(root, name), serde_json::to_vec(&origin)) {
        let _ = fs::create_dir_all(root.join(TRASH_ORIGINS));
        let _ = write_new(&path, &json);
    }
}

fn remove_origin(root: &Path, name: &str) {
    if let Some(path) = origin_path(root, name) {
        let _ = fs::remove_file(path);
    }
}

/// Where a trash entry was. The file may come from another device, so a path that does not stay
/// among the vault's own visible files is not believed.
fn read_origin(root: &Path, name: &str) -> Option<TrashOrigin> {
    let bytes = crate::platform::read_local(&origin_path(root, name)?).ok()?;
    let origin: TrashOrigin = serde_json::from_slice(&bytes).ok()?;
    let inside = !origin.from.is_empty()
        && !origin.from.contains('\\')
        && origin
            .from
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.'))
        && Path::new(&origin.from)
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
    inside.then_some(origin)
}

/// What a trash entry is, or an error when `.trash` has no such file or folder of its own.
fn trashed_kind(root: &Path, name: &str) -> Result<EntryKind> {
    let path = format!(".trash/{name}");
    if name.is_empty() || name.starts_with('.') || name.contains(['/', '\\']) {
        return Err(invalid(&path, "not something in the trash"));
    }
    check_no_linked_folder(root, &path)?;
    let abs = root.join(&path);
    let kind = fs::symlink_metadata(&abs)
        .map_err(io_err(&abs))?
        .file_type();
    if kind.is_dir() {
        Ok(EntryKind::Folder)
    } else if !kind.is_file() {
        Err(invalid(&path, "not a file or folder"))
    } else if is_note(Path::new(name)) {
        Ok(EntryKind::Note)
    } else {
        Ok(EntryKind::Attachment)
    }
}

/// What is in the vault's `.trash` folder, the last deleted first. Hidden files, links and names
/// that are not UTF-8 are left out, as they are from the vault's own list.
pub fn trash_list(root: &Path) -> Result<Vec<TrashEntry>> {
    let bin = root.join(".trash");
    check_no_linked_folder(root, ".trash")?;
    let read = match fs::read_dir(&bin) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        read => read.map_err(io_err(&bin))?,
    };
    let mut entries = Vec::new();
    for entry in read {
        let Ok(name) = entry.map_err(io_err(&bin))?.file_name().into_string() else {
            continue;
        };
        let Ok(kind) = trashed_kind(root, &name) else {
            continue;
        };
        let origin = read_origin(root, &name);
        entries.push(TrashEntry {
            kind,
            trashed_ms: origin.as_ref().map(|origin| origin.trashed_ms),
            from: origin.map(|origin| origin.from),
            name,
        });
    }
    entries.sort_by(|a, b| {
        (b.trashed_ms.cmp(&a.trashed_ms)).then_with(|| name_fold(&a.name).cmp(&name_fold(&b.name)))
    });
    Ok(entries)
}

/// The notes a trash entry holds, itself included, as paths from the vault's top.
pub(crate) fn trashed_notes(root: &Path, name: &str) -> Result<Vec<String>> {
    let mut notes = Vec::new();
    let mut paths = vec![(format!(".trash/{name}"), trashed_kind(root, name)?)];
    while let Some((path, kind)) = paths.pop() {
        if kind == EntryKind::Note {
            notes.push(path);
        } else if kind == EntryKind::Folder {
            let abs = root.join(&path);
            for entry in fs::read_dir(&abs).map_err(io_err(&abs))?.flatten() {
                let (Ok(name), Ok(kind)) = (entry.file_name().into_string(), entry.file_type())
                else {
                    continue;
                };
                let path = format!("{path}/{name}");
                if kind.is_dir() {
                    paths.push((path, EntryKind::Folder));
                } else if kind.is_file() && is_note(Path::new(&name)) {
                    notes.push(path);
                }
            }
        }
    }
    Ok(notes)
}

/// Moves something out of `.trash` to where it was, making its folder again if that is gone. A
/// name that is taken, or `claimed` by the catalog, gets a number, and nothing is replaced. It
/// goes to the top of the vault when its place is not known or can no longer hold it. Returns
/// its path.
pub fn restore(root: &Path, name: &str, claimed: impl Fn(&str) -> bool) -> Result<String> {
    trashed_kind(root, name)?;
    let from = read_origin(root, name).map_or_else(|| name.to_string(), |origin| origin.from);
    let (folder, file) = from.rsplit_once('/').unwrap_or(("", &from));
    let usable = check_no_linked_folder(root, folder).is_ok()
        && fs::create_dir_all(root.join(folder)).is_ok();
    let inside = |name: &str| {
        if usable && !folder.is_empty() {
            format!("{folder}/{name}")
        } else {
            name.to_string()
        }
    };
    let dir = root.join(if usable { folder } else { "" });
    let to = inside(&free_name(&dir, file, |name| claimed(&inside(name))));
    let bin = root.join(".trash");
    let abs = bin.join(name);
    rename_no_replace(&abs, &root.join(&to)).map_err(io_err(&abs))?;
    remove_origin(root, name);
    sync_dir(&dir);
    sync_dir(&bin);
    Ok(to)
}

/// Where a moved entry's link should now point: the bare name when that name is unique
/// in the vault after the move (and the link did not spell out a folder), else the path.
/// A `[[wikilink]]` also takes a unique bare name when it cannot spell the path.
/// A note link keeps or drops `.md` as it was written.
fn new_link_name(
    wiki: bool,
    old_name: &str,
    new_path: &str,
    kind: EntryKind,
    names_after: &HashMap<String, usize>,
) -> String {
    let wrote_ext = kind != EntryKind::Note || is_note(Path::new(old_name));
    let full = if wrote_ext {
        new_path.to_string()
    } else {
        new_path
            .strip_suffix(".md")
            .or_else(|| new_path.strip_suffix(".MD"))
            .unwrap_or(new_path)
            .to_string()
    };
    let bare = full.rsplit('/').next().unwrap_or(&full).to_string();
    let unique = names_after
        .get(&name_key(new_path, kind))
        .copied()
        .unwrap_or(0)
        <= 1;
    if unique && (!old_name.contains('/') || (wiki && !wikilink_can_spell(&full))) {
        bare
    } else {
        full
    }
}

/// Whether `[[name]]` would be read as a link to all of `name`.
fn wikilink_can_spell(name: &str) -> bool {
    !name.contains(['#', '|', '[', ']'])
}

/// Whether a link naming `name`, which means `entry` now, would mean one of the `arriving`
/// paths (and whether each is a note) once it is there. Mirrors `Vault::resolve_link`.
fn captured(name: &str, entry: &TreeEntry, arriving: &[(&str, bool)]) -> bool {
    let name = name.split(['#', '|']).next().unwrap_or("").trim();
    let current = link_rank(name, &entry.path, entry.kind == EntryKind::Note);
    current.is_some_and(|current| {
        arriving
            .iter()
            .any(|(path, note)| link_rank(name, path, *note).is_some_and(|rank| rank < current))
    })
}

/// How strongly `name` means the entry at `path`; the lowest rank wins. `None` if it does
/// not name it at all.
fn link_rank<'a>(name: &str, path: &'a str, note: bool) -> Option<(u8, usize, &'a str)> {
    let with_ext = if is_note(Path::new(name)) {
        name.to_string()
    } else {
        format!("{name}.md")
    };
    let ends = |wanted: &str, has_folder: bool| {
        let path = name_fold(path);
        let wanted = name_fold(wanted);
        let file = |p: &str| p.rsplit('/').next().unwrap_or(p).to_string();
        file(&path) == file(&wanted)
            && (!has_folder || path == wanted || path.ends_with(&format!("/{wanted}")))
    };
    if !note && path == name {
        Some((0, 0, path))
    } else if path == with_ext {
        Some((1, 0, path))
    } else if note && ends(&with_ext, with_ext.contains('/')) {
        Some((2, path.len(), path))
    } else if !note && ends(name, name.contains('/')) {
        Some((3, path.len(), path))
    } else {
        None
    }
}

/// How links find an entry by name: a note by its name without `.md`, an attachment by
/// its file name; both case-insensitive.
fn name_key(path: &str, kind: EntryKind) -> String {
    let file = path.rsplit('/').next().unwrap_or(path);
    let key = if kind == EntryKind::Note {
        file.strip_suffix(".md")
            .or_else(|| file.strip_suffix(".MD"))
            .unwrap_or(file)
    } else {
        file
    };
    format!("{}:{}", kind == EntryKind::Note, name_fold(key))
}

/// Percent-encodes what a Markdown link URL cannot hold as written.
fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            ' ' => out.push_str("%20"),
            '(' => out.push_str("%28"),
            ')' => out.push_str("%29"),
            '<' => out.push_str("%3C"),
            '>' => out.push_str("%3E"),
            '#' => out.push_str("%23"),
            '%' => out.push_str("%25"),
            c => out.push(c),
        }
    }
    out
}

/// The edit that points one link at `name`: the bytes of its source text its old name takes,
/// and what goes there. Fragment, alias, label and title stay as written. `None` if the name
/// cannot be found for certain.
fn rename_edit(text: &str, wiki: bool, target: &str, name: &str) -> Option<(Range<usize>, String)> {
    let path = link_parts(text, wiki, target)?.path;
    if wiki {
        return Some((path, name.to_string()));
    }
    // Within `<…>` only what starts a fragment or an escape, or ends the brackets, is read.
    let encoded = if text[..path.start].ends_with('<') {
        name.replace('%', "%25")
            .replace('#', "%23")
            .replace('<', "%3C")
            .replace('>', "%3E")
    } else {
        url_encode(name)
    };
    Some((path, encoded))
}

fn journal_write(dir: &Path, file: &str, journal: &Journal) -> Result<()> {
    fs::create_dir_all(dir).map_err(io_err(dir))?;
    let path = dir.join(file);
    let tmp = dir.join(format!(".{file}.{}.tmp", nanos()));
    let bytes = serde_json::to_vec_pretty(journal).map_err(|e| Error::Io {
        path: path.clone(),
        source: io::Error::other(e),
    })?;
    (|| {
        let mut f = File::create(&tmp)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
        fs::rename(&tmp, &path)
    })()
    .map_err(io_err(&path))?;
    sync_dir(dir);
    Ok(())
}

fn journal_read(dir: &Path, file: &str) -> Option<Journal> {
    let bytes = fs::read(dir.join(file)).ok()?;
    serde_json::from_slice::<Journal>(&bytes)
        .ok()
        .filter(|j| j.version == JOURNAL_VERSION)
}

/// A journal still pending has identities that have not followed; the next open retries.
fn refuse_unfinished(journal_dir: &Path) -> Result<()> {
    if journal_read(journal_dir, PENDING).is_some() {
        return Err(Error::StalePlan(
            "an earlier rename is unfinished; reopen the vault to complete it, and check the vault's diagnostics if this repeats".into(),
        ));
    }
    Ok(())
}

/// Plans a rename: what moves, and which notes' links change and how.
fn plan(vault: &Vault, reader: &IndexReader, from: &str, to: &str) -> Result<Journal> {
    let entry = vault.lookup(from)?;
    check_new_path(to)?;
    if entry.kind == EntryKind::Note && !is_note(Path::new(to)) {
        return Err(invalid(to, "a note must end in .md"));
    }
    check_linkable(vault.root(), to, Some(&entry.name))?;
    if to == from || to.starts_with(&format!("{from}/")) {
        return Err(invalid(to, "cannot move into itself"));
    }
    // `from` too: its folder may have become a link since the vault was scanned.
    check_no_linked_folder(vault.root(), from)?;
    check_no_linked_folder(vault.root(), to)?;
    if occupied(vault.root(), from, to) {
        return Err(Error::AlreadyExists(to.to_string()));
    }
    // A name that differs only in case is another file here and the same file on macOS and
    // Windows, so it is refused everywhere.
    let folded = to.to_lowercase();
    if let Some(twin) = vault
        .entries()
        .iter()
        .find(|other| other.path != from && other.path.to_lowercase() == folded)
    {
        return Err(Error::AlreadyExists(twin.path.clone()));
    }

    // Everything that moves, old path -> new path.
    let prefix = format!("{from}/");
    let mut moved: Vec<(String, String)> = vec![(from.to_string(), to.to_string())];
    if entry.kind == EntryKind::Folder {
        for e in vault.entries() {
            if let Some(rest) = e.path.strip_prefix(&prefix) {
                moved.push((e.path.clone(), format!("{to}/{rest}")));
            }
        }
    }
    let new_path_of: HashMap<&str, &str> = moved
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let kinds: HashMap<&str, EntryKind> = vault
        .entries()
        .iter()
        .map(|e| (e.path.as_str(), e.kind))
        .collect();

    // How many entries share each link name once the move is done.
    let mut names_after: HashMap<String, usize> = HashMap::new();
    for e in vault
        .entries()
        .iter()
        .filter(|e| e.kind != EntryKind::Folder)
    {
        let path = new_path_of.get(e.path.as_str()).copied().unwrap_or(&e.path);
        *names_after.entry(name_key(path, e.kind)).or_default() += 1;
    }

    // Entries that arrive under a name may be preferred over the one a link means now.
    let arriving: Vec<(&str, bool)> = moved
        .iter()
        .filter_map(|(old, new)| match kinds.get(old.as_str())? {
            EntryKind::Folder => None,
            kind => Some((new.as_str(), *kind == EntryKind::Note)),
        })
        .collect();

    // Notes with at least one link that resolves to something that moves, or that would
    // stop meaning the entry it means now.
    // A Markdown link spells a `#` in a file name as `%23`: cut the fragment off before
    // decoding, so a link to such a file is not taken for one to the name before the `#`.
    let moves_target = |target: &str, kind: LinkKind| {
        let file = link_name(target.split('#').next().unwrap_or(""), kind);
        file.contains('#')
            .then(|| vault.lookup(&file).ok())
            .flatten()
            .filter(|e| e.kind != EntryKind::Folder)
            .or_else(|| vault.resolve_link(&link_name(target, kind)))
            .filter(|e| {
                new_path_of.contains_key(e.path.as_str())
                    || captured(&link_name(target, kind), e, &arriving)
            })
            .map(|e| e.path.clone())
    };
    let mut sources: Vec<String> = reader
        .links()?
        .into_iter()
        .filter(|(_, target, kind, _)| moves_target(target, *kind).is_some())
        .map(|(source, ..)| source)
        .collect();
    sources.dedup();
    // Links written as property values are not in the link index.
    for (source, yaml) in reader.front_matter_with_links()? {
        if property_links(&yaml)
            .iter()
            .any(|link| moves_target(&link.target, LinkKind::Wikilink).is_some())
        {
            sources.push(source);
        }
    }
    let sources: Vec<String> = {
        let mut seen = HashSet::new();
        sources
            .into_iter()
            .filter(|s| seen.insert(s.clone()))
            .collect()
    };

    let mut notes = Vec::new();
    let mut unreadable = Vec::new();
    for source in sources {
        let file = vault.read_note(&source).ok();
        let Some((file, before)) = file.and_then(|file| {
            let text = file.text()?.to_string();
            Some((file, text))
        }) else {
            unreadable.push(
                new_path_of
                    .get(source.as_str())
                    .map(|path| path.to_string())
                    .unwrap_or(source),
            );
            continue;
        };
        let unspellable = || {
            invalid(
                to,
                &format!("a [[link]] in {source} cannot point into a name containing # [ ]"),
            )
        };
        let new_name = |wiki: bool, old_name: &str, target_path: &str| {
            let kind = kinds.get(target_path).copied().unwrap_or(EntryKind::Note);
            let new_path = new_path_of.get(target_path).copied().unwrap_or(target_path);
            new_link_name(wiki, old_name, new_path, kind, &names_after)
        };
        // Each edit replaces only a name, so a link inside another's label stays separate.
        let mut edits: Vec<(Range<usize>, String)> = Vec::new();
        for span in link_spans(&before) {
            let Some(target_path) = moves_target(&span.target, span.kind) else {
                continue;
            };
            let old_name = if span.wiki {
                span.target
                    .split(['#', '|'])
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_string()
            } else {
                link_name(
                    span.target.split('#').next().unwrap_or(""),
                    LinkKind::Markdown,
                )
            };
            let name = new_name(span.wiki, &old_name, &target_path);
            if span.wiki && !wikilink_can_spell(&name) {
                return Err(unspellable());
            }
            let text = &before[span.start..span.end];
            if let Some((range, new_text)) = rename_edit(text, span.wiki, &span.target, &name) {
                edits.push((span.start + range.start..span.start + range.end, new_text));
            }
        }
        for link in note_property_links(&before) {
            let Some(target_path) = moves_target(&link.target, LinkKind::Wikilink) else {
                continue;
            };
            let old_name = link.target.split(['#', '|']).next().unwrap_or("").trim();
            let name = new_name(true, old_name, &target_path);
            if !wikilink_can_spell(&name) {
                return Err(unspellable());
            }
            edits.push((link.path.clone(), link.quoted(&name)));
        }
        edits.sort_by_key(|(range, _)| range.start);
        let mut after = String::with_capacity(before.len());
        let mut at = 0;
        for (range, new_text) in edits {
            // The same name found twice is written once.
            if range.start < at {
                continue;
            }
            after.push_str(&before[at..range.start]);
            after.push_str(&new_text);
            at = range.end;
        }
        after.push_str(&before[at..]);
        if after == before {
            continue;
        }
        notes.push(NoteEdit {
            after_path: new_path_of
                .get(source.as_str())
                .map(|p| p.to_string())
                .unwrap_or_else(|| source.clone()),
            before_path: source,
            before_hash: file.revision.hash.clone(),
            after_hash: blake3::hash(after.as_bytes()).to_hex().to_string(),
            before,
            after,
        });
    }
    Ok(Journal {
        version: JOURNAL_VERSION,
        from: from.to_string(),
        to: to.to_string(),
        moved,
        notes,
        unreadable,
        undo: false,
    })
}

fn current_hash(path: &Path) -> Option<String> {
    fs::read(path)
        .ok()
        .map(|b| blake3::hash(&b).to_hex().to_string())
}

/// Rewrites the planned notes: those still at `from_hash` get `text`; those already at
/// `to_hash` count as done; any other is skipped.
fn apply_notes(root: &Path, j: &Journal, forward: bool, report: &mut RenameReport) {
    report.skipped.extend(j.unreadable.iter().cloned());
    for n in &j.notes {
        let (path, expect, done, text) = if forward {
            (&n.after_path, &n.before_hash, &n.after_hash, &n.after)
        } else {
            (&n.before_path, &n.after_hash, &n.before_hash, &n.before)
        };
        let abs = root.join(path);
        if check_no_linked_folder(root, path).is_err() {
            report.skipped.push(path.clone());
            continue;
        }
        match current_hash(&abs) {
            Some(h) if &h == done => report.rewritten.push(path.clone()),
            Some(h) if &h == expect => match write_atomic(&abs, text.as_bytes(), expect) {
                Ok(None) => report.rewritten.push(path.clone()),
                _ => report.skipped.push(path.clone()),
            },
            _ => report.skipped.push(path.clone()),
        }
    }
}

fn do_move(root: &Path, from: &str, to: &str) -> Result<()> {
    let (a, b) = (root.join(from), root.join(to));
    if let Some(dir) = b.parent() {
        fs::create_dir_all(dir).map_err(io_err(dir))?;
    }
    // A case-only rename is one entry under two names, which a no-replace rename would refuse.
    if from.to_lowercase() == to.to_lowercase() && same_entry(&a, &b) {
        fs::rename(&a, &b)
    } else {
        rename_no_replace(&a, &b)
    }
    .map_err(io_err(&a))?;
    if let Some(dir) = b.parent() {
        sync_dir(dir);
    }
    if let Some(dir) = a.parent() {
        sync_dir(dir);
    }
    Ok(())
}

/// Renames or moves `from` to `to` and rewrites links to it (and, for a folder, to
/// everything inside it). `journal_dir` must be outside the vault.
pub fn rename(
    vault: &Vault,
    reader: &IndexReader,
    journal_dir: &Path,
    from: &str,
    to: &str,
) -> Result<RenameReport> {
    if journal_dir.starts_with(vault.root()) {
        return Err(Error::IndexInsideVault(journal_dir.to_path_buf()));
    }
    refuse_unfinished(journal_dir)?;
    let journal = plan(vault, reader, from, to)?;
    journal_write(journal_dir, PENDING, &journal)?;
    if let Err(e) = do_move(vault.root(), from, to) {
        let _ = fs::remove_file(journal_dir.join(PENDING));
        return Err(e);
    }
    let mut report = RenameReport {
        unchecked: 0,
        moved: journal.moved.clone(),
        ..Default::default()
    };
    apply_notes(vault.root(), &journal, true, &mut report);
    Ok(report)
}

/// The pending journal becomes the one an undo would use. Call it once identities have
/// followed the move: until then the next open runs the rename's completion again (D141).
pub fn finish(journal_dir: &Path) {
    if journal_read(journal_dir, PENDING).is_some_and(|j| j.undo) {
        let _ = fs::remove_file(journal_dir.join(PENDING));
    } else {
        let _ = fs::rename(journal_dir.join(PENDING), journal_dir.join(LAST));
    }
    sync_dir(journal_dir);
}

/// Finishes a rename the app did not get to finish. Returns what it did, if anything.
pub fn recover(root: &Path, journal_dir: &Path) -> Option<RenameReport> {
    let j = journal_read(journal_dir, PENDING)?;
    let (from, to) = (root.join(&j.from), root.join(&j.to));
    // Both names of a case-only rename open the same file, so its listed name decides.
    let unmoved = if j.from.to_lowercase() == j.to.to_lowercase() {
        !listed(&to)
    } else {
        !exists(&to)
    };
    if exists(&from) && unmoved {
        // The move never happened: nothing changed, so the plan is dropped.
        let _ = fs::remove_file(journal_dir.join(PENDING));
        return None;
    }
    let mut report = RenameReport {
        unchecked: 0,
        moved: j.moved.clone(),
        ..Default::default()
    };
    if exists(&to) {
        apply_notes(root, &j, true, &mut report);
    } else {
        let _ = fs::remove_file(journal_dir.join(PENDING));
    }
    Some(report)
}

/// The pre-rewrite path and text of each note whose links the unfinished rename changed.
pub(crate) fn pending_rewrites(journal_dir: &Path) -> Vec<(String, String)> {
    journal_read(journal_dir, PENDING)
        .map(|j| {
            j.notes
                .into_iter()
                .map(|n| (n.before_path, n.before))
                .collect()
        })
        .unwrap_or_default()
}

/// Undoes the last rename: moves it back and restores the links it rewrote, except in
/// notes changed since. Fails if something now stands where the original was.
pub fn undo_last_rename(root: &Path, journal_dir: &Path) -> Result<RenameReport> {
    // Undoing now would revert an older rename and destroy the unfinished one's journal.
    refuse_unfinished(journal_dir)?;
    let Some(j) = journal_read(journal_dir, LAST) else {
        return Err(Error::NothingToUndo);
    };
    if !exists(&root.join(&j.to)) {
        return Err(Error::NothingToUndo);
    }
    // A folder on either side may have become a link since the rename.
    check_no_linked_folder(root, &j.to)?;
    check_no_linked_folder(root, &j.from)?;
    if occupied(root, &j.to, &j.from) {
        return Err(Error::AlreadyExists(j.from.clone()));
    }
    let back = Journal {
        unreadable: Vec::new(),
        undo: true,
        version: JOURNAL_VERSION,
        from: j.to.clone(),
        to: j.from.clone(),
        moved: j
            .moved
            .iter()
            .map(|(a, b)| (b.clone(), a.clone()))
            .collect(),
        notes: j
            .notes
            .iter()
            .map(|n| NoteEdit {
                before_path: n.after_path.clone(),
                after_path: n.before_path.clone(),
                before_hash: n.after_hash.clone(),
                after_hash: n.before_hash.clone(),
                before: n.after.clone(),
                after: n.before.clone(),
            })
            .collect(),
    };
    journal_write(journal_dir, PENDING, &back)?;
    if let Err(e) = do_move(root, &back.from, &back.to) {
        let _ = fs::remove_file(journal_dir.join(PENDING));
        return Err(e);
    }
    let mut report = RenameReport {
        unchecked: 0,
        moved: back.moved.clone(),
        ..Default::default()
    };
    apply_notes(root, &back, true, &mut report);
    // An undo is not itself undone. Its own journal stays until `finish`.
    let _ = fs::remove_file(journal_dir.join(LAST));
    Ok(report)
}

#[cfg(test)]
mod tests;
