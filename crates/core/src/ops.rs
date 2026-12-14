//! File operations: create, rename or move (rewriting the links that point at what moved),
//! and delete to the vault's `.trash` folder.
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
use std::path::{Component, Path};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::index::IndexReader;
use crate::markdown::{LinkKind, link_name, link_spans};
use crate::note::write_atomic;
use crate::vault::{EntryKind, Vault, is_note};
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
}

const JOURNAL_VERSION: u32 = 1;
const PENDING: &str = "rename.json";
const LAST: &str = "last-rename.json";

/// Characters Obsidian does not allow in file names, plus the path separator on Windows.
const FORBIDDEN: &[char] = &['*', '"', '\\', '<', '>', ':', '|', '?'];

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

/// The vault scan skips links, so nothing is created through a linked folder.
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

#[cfg(unix)]
fn same_entry(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let id = |p| fs::symlink_metadata(p).map(|m| (m.dev(), m.ino())).ok();
    id(a).is_some() && id(a) == id(b)
}

#[cfg(not(unix))]
fn same_entry(a: &Path, b: &Path) -> bool {
    matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

/// Whether moving `from` to `to` would replace something. A case-only rename on a
/// case-insensitive disk finds `from` itself at `to`; anywhere else it is another entry.
fn occupied(root: &Path, from: &str, to: &str) -> bool {
    let (a, b) = (root.join(from), root.join(to));
    exists(&b) && !(from.to_lowercase() == to.to_lowercase() && same_entry(&a, &b))
}

#[cfg(unix)]
fn sync_dir(dir: &Path) {
    if let Ok(f) = File::open(dir) {
        let _ = f.sync_all();
    }
}

#[cfg(not(unix))]
fn sync_dir(_dir: &Path) {}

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
    let tmp = dir.join(format!(".{name}.{}.{}.tmp", std::process::id(), nanos()));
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

/// Creates a folder (and any missing folders above it).
pub fn create_folder(root: &Path, path: &str) -> Result<()> {
    check_new_path(path)?;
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
    fs::create_dir_all(&bin).map_err(io_err(&bin))?;
    let name = free_name(&bin, &entry.name, |name| claimed(&format!(".trash/{name}")));
    let from = root.join(&entry.path);
    let to = bin.join(&name);
    fs::rename(&from, &to).map_err(io_err(&from))?;
    sync_dir(&bin);
    Ok(format!(".trash/{name}"))
}

/// Where a moved entry's link should now point: the bare name when that name is unique
/// in the vault after the move (and the link did not spell out a folder), else the path.
/// A note link keeps or drops `.md` as it was written.
fn new_link_name(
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
    if !old_name.contains('/') && unique {
        bare
    } else {
        full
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
    format!("{}:{}", kind == EntryKind::Note, key.to_lowercase())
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
            c => out.push(c),
        }
    }
    out
}

/// The link's source text with its target name replaced by `name`; fragment, alias and
/// label stay as written. `None` if the text is not shaped as expected.
fn rewrite_link(text: &str, wiki: bool, name: &str) -> Option<String> {
    if wiki {
        let open = text.find("[[")? + 2;
        let close = text.rfind("]]")?;
        let inner = &text[open..close];
        let end = inner.find(['#', '|']).unwrap_or(inner.len());
        return Some(format!("{}{}{}", &text[..open], name, &text[open + end..]));
    }
    let open = text.rfind("](")? + 2;
    let rest = &text[open..];
    let lead = rest.len() - rest.trim_start().len();
    let rest_t = rest.trim_start();
    let (angle, url_len) = if let Some(inner) = rest_t.strip_prefix('<') {
        (true, inner.find('>')?)
    } else {
        (false, rest_t.find(|c: char| c.is_whitespace() || c == ')')?)
    };
    let url_start = open + lead + usize::from(angle);
    let url = &text[url_start..url_start + url_len];
    let path_end = url.find('#').unwrap_or(url.len());
    let encoded = if angle {
        name.to_string()
    } else {
        url_encode(name)
    };
    Some(format!(
        "{}{}{}",
        &text[..url_start],
        encoded,
        &text[url_start + path_end..]
    ))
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

/// Plans a rename: what moves, and which notes' links change and how.
fn plan(vault: &Vault, reader: &IndexReader, from: &str, to: &str) -> Result<Journal> {
    let entry = vault.lookup(from)?;
    check_new_path(to)?;
    if entry.kind == EntryKind::Note && !is_note(Path::new(to)) {
        return Err(invalid(to, "a note must end in .md"));
    }
    if to == from || to.starts_with(&format!("{from}/")) {
        return Err(invalid(to, "cannot move into itself"));
    }
    if occupied(vault.root(), from, to) {
        return Err(Error::AlreadyExists(to.to_string()));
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

    // Notes with at least one link that resolves to something that moves.
    let moves_target = |target: &str, kind: LinkKind| {
        vault
            .resolve_link(&link_name(target, kind))
            .filter(|e| new_path_of.contains_key(e.path.as_str()))
            .map(|e| e.path.clone())
    };
    let mut sources: Vec<String> = reader
        .links()?
        .into_iter()
        .filter(|(_, target, kind, _)| moves_target(target, *kind).is_some())
        .map(|(source, ..)| source)
        .collect();
    sources.dedup();
    let sources: Vec<String> = {
        let mut seen = HashSet::new();
        sources
            .into_iter()
            .filter(|s| seen.insert(s.clone()))
            .collect()
    };

    let mut notes = Vec::new();
    for source in sources {
        let Ok(file) = vault.read_note(&source) else {
            continue;
        };
        let Some(before) = file.text().map(str::to_string) else {
            continue;
        };
        let mut after = String::with_capacity(before.len());
        let mut at = 0;
        for span in link_spans(&before) {
            let Some(target_path) = moves_target(&span.target, span.kind) else {
                continue;
            };
            let new_path = new_path_of[target_path.as_str()];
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
            let kind = kinds
                .get(target_path.as_str())
                .copied()
                .unwrap_or(EntryKind::Note);
            let name = new_link_name(&old_name, new_path, kind, &names_after);
            let text = &before[span.start..span.end];
            let Some(new_text) = rewrite_link(text, span.wiki, &name) else {
                continue;
            };
            after.push_str(&before[at..span.start]);
            after.push_str(&new_text);
            at = span.end;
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
    for n in &j.notes {
        let (path, expect, done, text) = if forward {
            (&n.after_path, &n.before_hash, &n.after_hash, &n.after)
        } else {
            (&n.before_path, &n.after_hash, &n.before_hash, &n.before)
        };
        let abs = root.join(path);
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
    fs::rename(&a, &b).map_err(io_err(&a))?;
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
    let journal = plan(vault, reader, from, to)?;
    journal_write(journal_dir, PENDING, &journal)?;
    if let Err(e) = do_move(vault.root(), from, to) {
        let _ = fs::remove_file(journal_dir.join(PENDING));
        return Err(e);
    }
    let mut report = RenameReport {
        moved: journal.moved.clone(),
        ..Default::default()
    };
    apply_notes(vault.root(), &journal, true, &mut report);
    Ok(report)
}

/// The pending journal becomes the one an undo would use. Call it once identities have
/// followed the move: until then the next open runs the rename's completion again (D141).
pub fn finish(journal_dir: &Path) {
    let _ = fs::rename(journal_dir.join(PENDING), journal_dir.join(LAST));
    sync_dir(journal_dir);
}

/// Finishes a rename the app did not get to finish. Returns what it did, if anything.
pub fn recover(root: &Path, journal_dir: &Path) -> Option<RenameReport> {
    let j = journal_read(journal_dir, PENDING)?;
    let (from, to) = (root.join(&j.from), root.join(&j.to));
    let case_only = j.from.to_lowercase() == j.to.to_lowercase();
    if exists(&from) && (!exists(&to) || case_only) {
        // The move never happened (or it is a case-only rename that cannot be told
        // apart): nothing changed, so the plan is dropped.
        let _ = fs::remove_file(journal_dir.join(PENDING));
        return None;
    }
    let mut report = RenameReport {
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
    let Some(j) = journal_read(journal_dir, LAST) else {
        return Err(Error::NothingToUndo);
    };
    if !exists(&root.join(&j.to)) {
        return Err(Error::NothingToUndo);
    }
    if occupied(root, &j.to, &j.from) {
        return Err(Error::AlreadyExists(j.from.clone()));
    }
    let back = Journal {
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
        moved: back.moved.clone(),
        ..Default::default()
    };
    apply_notes(root, &back, true, &mut report);
    // An undo is not itself undone; the slate is clean.
    let _ = fs::remove_file(journal_dir.join(PENDING));
    let _ = fs::remove_file(journal_dir.join(LAST));
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::Index;
    use std::path::PathBuf;

    struct Fixture {
        vault_dir: tempfile::TempDir,
        side: tempfile::TempDir,
        index: Index,
    }

    impl Fixture {
        fn new(files: &[(&str, &str)]) -> Fixture {
            let vault_dir = tempfile::tempdir().unwrap();
            for (path, text) in files {
                let p = vault_dir.path().join(path);
                fs::create_dir_all(p.parent().unwrap()).unwrap();
                fs::write(p, text).unwrap();
            }
            let side = tempfile::tempdir().unwrap();
            let (mut index, _) = Index::open(&side.path().join("i.sqlite")).unwrap();
            index.sync(&Vault::open(vault_dir.path()).unwrap()).unwrap();
            Fixture {
                vault_dir,
                side,
                index,
            }
        }
        fn vault(&self) -> Vault {
            Vault::open(self.vault_dir.path()).unwrap()
        }
        fn journal(&self) -> PathBuf {
            self.side.path().join("ops")
        }
        fn rename(&mut self, from: &str, to: &str) -> Result<RenameReport> {
            let v = self.vault();
            self.index.sync(&v).unwrap();
            let report = rename(&v, &self.index.reader().unwrap(), &self.journal(), from, to);
            if report.is_ok() {
                finish(&self.journal());
            }
            report
        }
        fn read(&self, path: &str) -> String {
            fs::read_to_string(self.vault_dir.path().join(path)).unwrap()
        }
    }

    #[cfg(unix)]
    #[test]
    fn nothing_is_created_through_a_linked_folder() {
        let vault = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), vault.path().join("Group")).unwrap();

        assert!(create_note(vault.path(), "Group/Alpha", "").is_err());
        assert!(create_note(vault.path(), "Group/Item/Alpha", "").is_err());
        assert!(create_folder(vault.path(), "Group/Item").is_err());

        assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
    }

    #[test]
    fn rename_rewrites_every_kind_of_link() {
        let mut f = Fixture::new(&[
            ("Alpha.md", "# Alpha\n"),
            (
                "Notes/Uses.md",
                "[[Alpha]] [[Alpha#Section|details]] ![[Alpha]] [[Alpha.md]] [p](Alpha.md#Section) [q](<Alpha.md>) `[[Alpha]]` [[Other]]\n",
            ),
            ("Other.md", "see [[alpha]]\n"),
        ]);
        let r = f.rename("Alpha.md", "Group/Entry.md").unwrap();
        assert_eq!(r.moved, [("Alpha.md".into(), "Group/Entry.md".into())]);
        assert_eq!(r.rewritten, ["Notes/Uses.md", "Other.md"]);
        assert!(r.skipped.is_empty());
        assert_eq!(
            f.read("Notes/Uses.md"),
            "[[Entry]] [[Entry#Section|details]] ![[Entry]] [[Entry.md]] [p](Entry.md#Section) [q](<Entry.md>) `[[Alpha]]` [[Other]]\n"
        );
        assert_eq!(f.read("Other.md"), "see [[Entry]]\n");
        assert_eq!(f.read("Group/Entry.md"), "# Alpha\n");
    }

    #[test]
    fn only_links_to_what_moved_change() {
        let mut f = Fixture::new(&[
            ("A/Entry.md", ""),
            ("B/Other.md", ""),
            ("Uses.md", "[[Entry]] [[A/Entry]]"),
        ]);
        f.rename("B/Other.md", "B/Entry.md").unwrap();
        // Uses.md linked to A/Entry, not to what moved: untouched.
        assert_eq!(f.read("Uses.md"), "[[Entry]] [[A/Entry]]");
        f.rename("A/Entry.md", "A/Alpha.md").unwrap();
        assert_eq!(f.read("Uses.md"), "[[Alpha]] [[A/Alpha]]");
    }

    #[test]
    fn moving_a_folder_rewrites_links_to_everything_in_it() {
        let mut f = Fixture::new(&[
            ("Old/Same name.md", ""),
            ("Elsewhere/Same name.md", ""),
            ("Old/Inner.md", "[[Old/Same name]] ![[pic.png]]"),
            ("Old/pic.png", "png"),
            (
                "Index.md",
                "[[Inner]] [[Old/Same name]] [[Elsewhere/Same name]]",
            ),
        ]);
        let r = f.rename("Old", "New/Place").unwrap();
        assert_eq!(r.moved.len(), 4);
        assert_eq!(
            f.read("Index.md"),
            "[[Inner]] [[New/Place/Same name]] [[Elsewhere/Same name]]"
        );
        assert_eq!(
            f.read("New/Place/Inner.md"),
            "[[New/Place/Same name]] ![[pic.png]]"
        );
    }

    #[test]
    fn refuses_bad_targets() {
        let mut f = Fixture::new(&[("A.md", ""), ("B.md", ""), ("F/x.md", "")]);
        assert!(matches!(
            f.rename("A.md", "B.md"),
            Err(Error::AlreadyExists(_))
        ));
        assert!(matches!(
            f.rename("A.md", ".hidden.md"),
            Err(Error::InvalidPath(_))
        ));
        assert!(matches!(
            f.rename("A.md", "../out.md"),
            Err(Error::InvalidPath(_))
        ));
        assert!(matches!(
            f.rename("A.md", "A.txt"),
            Err(Error::InvalidPath(_))
        ));
        assert!(matches!(
            f.rename("A.md", "a:b.md"),
            Err(Error::InvalidPath(_))
        ));
        assert!(matches!(f.rename("F", "F/G"), Err(Error::InvalidPath(_))));
        assert!(matches!(
            f.rename("Nope.md", "C.md"),
            Err(Error::NotInVault(_))
        ));
        assert_eq!(f.read("A.md"), "");
    }

    #[test]
    fn a_taken_target_is_refused_before_the_rename_journal_is_written() {
        let mut f = Fixture::new(&[("item.md", "source"), ("entry.md", "target")]);
        let result = f.rename("item.md", "entry.md");

        assert!(matches!(result, Err(Error::AlreadyExists(_))));
        assert!(!f.journal().exists());
        assert_eq!(f.read("item.md"), "source");
        assert_eq!(f.read("entry.md"), "target");
    }

    #[test]
    fn a_folder_move_to_a_taken_path_is_refused_before_the_rename_journal_is_written() {
        let mut f = Fixture::new(&[("source/item.md", "source"), ("entry/item.md", "target")]);
        let result = f.rename("source", "entry");

        assert!(matches!(result, Err(Error::AlreadyExists(_))));
        assert!(!f.journal().exists());
        assert_eq!(f.read("source/item.md"), "source");
        assert_eq!(f.read("entry/item.md"), "target");
    }

    #[test]
    fn a_note_changed_after_planning_is_skipped_not_overwritten() {
        let mut f = Fixture::new(&[("Entry.md", ""), ("Uses.md", "[[Entry]]")]);
        let v = f.vault();
        f.index.sync(&v).unwrap();
        let j = plan(&v, &f.index.reader().unwrap(), "Entry.md", "Alpha.md").unwrap();
        journal_write(&f.journal(), PENDING, &j).unwrap();
        do_move(v.root(), "Entry.md", "Alpha.md").unwrap();
        fs::write(v.root().join("Uses.md"), "[[Entry]] and new words").unwrap();
        // The app stopped here; the next open finishes the journal.
        let r = recover(v.root(), &f.journal()).unwrap();
        assert_eq!(r.skipped, ["Uses.md"]);
        assert_eq!(f.read("Uses.md"), "[[Entry]] and new words");
        finish(&f.journal());
        assert!(!f.journal().join(PENDING).exists());
    }

    #[test]
    fn recovery_finishes_or_drops_an_interrupted_rename() {
        let mut f = Fixture::new(&[("Entry.md", ""), ("Uses.md", "[[Entry]]")]);
        let v = f.vault();
        f.index.sync(&v).unwrap();
        let j = plan(&v, &f.index.reader().unwrap(), "Entry.md", "Alpha.md").unwrap();

        // Stopped before the move: nothing happened, the plan is dropped.
        journal_write(&f.journal(), PENDING, &j).unwrap();
        assert!(recover(v.root(), &f.journal()).is_none());
        assert!(!f.journal().join(PENDING).exists());
        assert_eq!(f.read("Uses.md"), "[[Entry]]");

        // Stopped after the move: the links are rewritten on the next open.
        journal_write(&f.journal(), PENDING, &j).unwrap();
        do_move(v.root(), "Entry.md", "Alpha.md").unwrap();
        let r = recover(v.root(), &f.journal()).unwrap();
        assert_eq!(r.rewritten, ["Uses.md"]);
        assert_eq!(f.read("Uses.md"), "[[Alpha]]");
        // Until the caller finishes it, recovery runs again with the same outcome.
        assert_eq!(recover(v.root(), &f.journal()), Some(r));
        finish(&f.journal());
        assert!(recover(v.root(), &f.journal()).is_none());
    }

    #[test]
    fn undo_moves_back_and_restores_links() {
        let mut f = Fixture::new(&[
            ("Entry.md", "x"),
            ("Uses.md", "[[Entry]]"),
            ("Other.md", "[[Entry|p]]"),
        ]);
        f.rename("Entry.md", "Archive/Alpha.md").unwrap();
        fs::write(f.vault_dir.path().join("Other.md"), "[[Entry|p]] edited").unwrap();
        let r = undo_last_rename(f.vault_dir.path(), &f.journal()).unwrap();
        assert_eq!(r.rewritten, ["Uses.md"]);
        assert_eq!(r.skipped, ["Other.md"]);
        assert_eq!(f.read("Entry.md"), "x");
        assert_eq!(f.read("Uses.md"), "[[Entry]]");
        assert!(matches!(
            undo_last_rename(f.vault_dir.path(), &f.journal()),
            Err(Error::NothingToUndo)
        ));
    }

    #[test]
    fn a_case_only_name_held_by_another_note_is_not_replaced() {
        let mut f = Fixture::new(&[("Entry.md", "upper")]);
        let lower = f.vault_dir.path().join("entry.md");
        if exists(&lower) {
            return; // case-insensitive disk: both names are one file
        }
        fs::write(&lower, "lower").unwrap();
        assert!(matches!(
            f.rename("Entry.md", "entry.md"),
            Err(Error::AlreadyExists(_))
        ));
        assert_eq!(
            (f.read("Entry.md"), f.read("entry.md")),
            ("upper".into(), "lower".into())
        );

        fs::remove_file(&lower).unwrap();
        f.rename("Entry.md", "entry.md").unwrap();
        fs::write(f.vault_dir.path().join("Entry.md"), "new").unwrap();
        assert!(matches!(
            undo_last_rename(f.vault_dir.path(), &f.journal()),
            Err(Error::AlreadyExists(_))
        ));
        assert_eq!(
            (f.read("Entry.md"), f.read("entry.md")),
            ("new".into(), "upper".into())
        );
    }

    #[test]
    fn create_and_trash() {
        let f = Fixture::new(&[("A.md", "")]);
        let root = f.vault_dir.path();
        assert_eq!(
            create_note(root, "Folder/New", "hi").unwrap(),
            "Folder/New.md"
        );
        assert_eq!(f.read("Folder/New.md"), "hi");
        assert!(matches!(
            create_note(root, "A.md", "x"),
            Err(Error::AlreadyExists(_))
        ));
        assert_eq!(f.read("A.md"), "", "an existing note is never replaced");
        assert!(matches!(
            create_note(root, "x.png", ""),
            Err(Error::InvalidPath(_))
        ));
        create_folder(root, "Empty/Inner").unwrap();
        assert!(root.join("Empty/Inner").is_dir());
        assert!(matches!(
            create_folder(root, "Empty"),
            Err(Error::AlreadyExists(_))
        ));

        let v = f.vault();
        assert_eq!(trash(&v, "A.md", |_| false).unwrap(), ".trash/A.md");
        fs::write(root.join("A.md"), "again").unwrap();
        assert_eq!(
            trash(&f.vault(), "A.md", |_| false).unwrap(),
            ".trash/A 2.md"
        );
        assert_eq!(
            fs::read_to_string(root.join(".trash/A 2.md")).unwrap(),
            "again"
        );
        assert_eq!(
            trash(&f.vault(), "Folder", |_| false).unwrap(),
            ".trash/Folder"
        );
        assert!(!root.join("Folder").exists());
    }

    #[test]
    fn link_rewriting_keeps_fragments_aliases_and_labels() {
        assert_eq!(
            rewrite_link("[[Old#H|a]]", true, "New").unwrap(),
            "[[New#H|a]]"
        );
        assert_eq!(rewrite_link("![[Old]]", true, "New").unwrap(), "![[New]]");
        assert_eq!(
            rewrite_link("[l](Old.md#x \"t\")", false, "N w.md").unwrap(),
            "[l](N%20w.md#x \"t\")"
        );
        assert_eq!(
            rewrite_link("![a](<O l.png>)", false, "N w.png").unwrap(),
            "![a](<N w.png>)"
        );
    }
}
