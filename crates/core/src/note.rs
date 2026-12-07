//! Reading notes on demand, and the revision contract that saving will rely on.
//!
//! Every read returns a `Revision`: the size, the modification time and a BLAKE3 hash of
//! the exact bytes. The hash decides; mtime is only a hint. A save names the revision it
//! was based on, and is refused as a conflict if the file on disk no longer matches it.
//! The full contract, including external changes, is in docs/save-contract.md.

use std::borrow::Cow;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::markdown::render_markdown;
use crate::vault::{DiagnosticKind, EntryKind, TreeEntry, Vault, mtime_ms};
use crate::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Revision {
    #[ts(type = "number")]
    pub size: u64,
    #[ts(type = "number | null")]
    pub mtime_ms: Option<u64>,
    /// BLAKE3 of the file's bytes, lower-case hex.
    pub hash: String,
}

impl Revision {
    pub fn of(bytes: &[u8], mtime_ms: Option<u64>) -> Revision {
        Revision {
            size: bytes.len() as u64,
            mtime_ms,
            hash: blake3::hash(bytes).to_hex().to_string(),
        }
    }
}

/// A note's bytes as read from disk, with the revision they belong to.
#[derive(Debug)]
pub struct NoteFile {
    pub bytes: Vec<u8>,
    pub revision: Revision,
}

impl NoteFile {
    /// The text, if the file is valid UTF-8. Only such notes can ever be edited, because
    /// anything else could not be written back byte for byte.
    pub fn text(&self) -> Option<&str> {
        std::str::from_utf8(&self.bytes).ok()
    }

    /// The text for display or search, with replacement characters if needed.
    pub fn text_lossy(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(&self.bytes)
    }
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(rename = "Rendered")]
pub struct RenderedNote {
    pub path: String,
    pub html: String,
    pub bytes: usize,
    pub render_ms: f64,
    pub revision: Revision,
    /// True when the note is not valid UTF-8: shown with replacement characters, read-only.
    pub lossy: bool,
}

/// The complete source of one note, loaded only when the caller requests it.
#[derive(Debug, Clone, Serialize, TS)]
pub struct NoteSource {
    pub path: String,
    pub text: String,
    pub revision: Revision,
    /// True when replacement characters were needed; such a note must stay read-only.
    pub lossy: bool,
}

/// The answer to a save. A conflict writes nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum SaveOutcome {
    Saved { revision: Revision },
    Conflict { disk: Revision },
}

fn read_file(path: &Path) -> io::Result<NoteFile> {
    let mut f = File::open(path)?;
    let meta = f.metadata()?;
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    f.read_to_end(&mut bytes)?;
    Ok(NoteFile {
        revision: Revision::of(&bytes, mtime_ms(&meta)),
        bytes,
    })
}

/// Hashes a note without retaining its body. Reconciliation uses this even when file size
/// and modification time are unchanged, since external tools can preserve both.
fn revision_file(path: &Path) -> io::Result<Revision> {
    let mut f = File::open(path)?;
    let meta = f.metadata()?;
    let mut hasher = blake3::Hasher::new();
    let mut size = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
        size += n as u64;
    }
    Ok(Revision {
        size,
        mtime_ms: mtime_ms(&meta),
        hash: hasher.finalize().to_hex().to_string(),
    })
}

/// Writes through a hidden temporary file in the same folder, then renames it over the
/// note, so a crash leaves either the old file or the new one, never half of each.
pub(crate) fn write_atomic(
    path: &Path,
    bytes: &[u8],
    expected_hash: &str,
) -> io::Result<Option<Revision>> {
    crate::write_token::issue_bytes(path, bytes);
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("no parent folder"))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = dir.join(format!(".{name}.{}.{nanos}.tmp", std::process::id()));
    let result = (|| -> io::Result<Option<Revision>> {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(bytes)?;
        if let Ok(old) = fs::metadata(path) {
            fs::set_permissions(&tmp, old.permissions())?;
        }
        f.sync_all()?;
        // Recheck after preparing the temporary file, as close to replacement as possible.
        // There is no portable filesystem compare-and-swap, so external writers must still
        // coordinate for protection against a change in the final check/rename interval.
        let current = read_file(path)?;
        if current.revision.hash != expected_hash {
            return Ok(Some(current.revision));
        }
        fs::rename(&tmp, path)?;
        #[cfg(unix)]
        File::open(dir)?.sync_all()?;
        Ok(None)
    })();
    if !matches!(&result, Ok(None)) {
        let _ = fs::remove_file(&tmp);
    }
    result
}

impl Vault {
    fn note_entry(&self, rel: &str) -> Result<&TreeEntry> {
        let entry = self.lookup(rel)?;
        if entry.kind != EntryKind::Note {
            return Err(Error::NotANote(rel.to_string()));
        }
        Ok(entry)
    }

    /// Reads a note from disk. A failure is returned and also recorded as an issue.
    pub fn read_note(&self, rel: &str) -> Result<NoteFile> {
        let path = self.abs_path(self.note_entry(rel)?);
        read_file(&path).map_err(|source| {
            self.record_diagnostic(rel, DiagnosticKind::UnreadableFile, source.to_string());
            Error::Io { path, source }
        })
    }

    /// Checks the current file revision using bounded memory.
    pub(crate) fn note_revision(&self, rel: &str) -> Result<Revision> {
        let path = self.abs_path(self.note_entry(rel)?);
        revision_file(&path).map_err(|source| {
            self.record_diagnostic(rel, DiagnosticKind::UnreadableFile, source.to_string());
            Error::Io { path, source }
        })
    }

    /// Reads a note for display or search, recording a non-UTF-8 note as an issue.
    pub(crate) fn read_note_lossy(&self, rel: &str) -> Result<(NoteFile, bool)> {
        let file = self.read_note(rel)?;
        let lossy = file.text().is_none();
        if lossy {
            self.record_diagnostic(
                rel,
                DiagnosticKind::NotUtf8,
                "Not valid UTF-8: shown with replacement characters and read-only.",
            );
        }
        Ok((file, lossy))
    }

    pub fn render_note(&self, rel: &str) -> Result<RenderedNote> {
        let (file, lossy) = self.read_note_lossy(rel)?;
        let r = render_markdown(&file.text_lossy());
        Ok(RenderedNote {
            path: rel.to_string(),
            html: r.html,
            bytes: r.bytes,
            render_ms: r.render_ms,
            revision: file.revision,
            lossy,
        })
    }

    /// Reads one note's source on demand. Invalid UTF-8 is represented lossily and marked
    /// read-only in the result; callers should never send that text back to `save_note`.
    pub fn read_note_source(&self, rel: &str) -> Result<NoteSource> {
        let (file, lossy) = self.read_note_lossy(rel)?;
        Ok(NoteSource {
            path: rel.to_string(),
            text: file.text_lossy().into_owned(),
            revision: file.revision,
            lossy,
        })
    }

    /// Saves `text` over a note, but only if the file on disk is still `base`.
    ///
    /// Saving text equal to what is on disk does not touch the file.
    pub fn save_note(&self, rel: &str, text: &str, base: &Revision) -> Result<SaveOutcome> {
        let path = self.abs_path(self.note_entry(rel)?);
        let io_err = |source| Error::Io {
            path: path.clone(),
            source,
        };
        let disk = read_file(&path).map_err(io_err)?;
        if disk.revision.hash != base.hash {
            return Ok(SaveOutcome::Conflict {
                disk: disk.revision,
            });
        }
        if disk.text().is_none() {
            self.record_diagnostic(
                rel,
                DiagnosticKind::NotUtf8,
                "Not valid UTF-8: shown with replacement characters and read-only.",
            );
            return Err(Error::InvalidEncoding(rel.to_string()));
        }
        if disk.bytes == text.as_bytes() {
            return Ok(SaveOutcome::Saved {
                revision: disk.revision,
            });
        }
        if let Some(disk) = write_atomic(&path, text.as_bytes(), &base.hash).map_err(io_err)? {
            return Ok(SaveOutcome::Conflict { disk });
        }
        let meta = fs::metadata(&path).map_err(io_err)?;
        Ok(SaveOutcome::Saved {
            revision: Revision::of(text.as_bytes(), mtime_ms(&meta)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::tests::sample;

    #[test]
    fn reads_return_a_revision_of_the_exact_bytes() {
        let dir = sample();
        let v = Vault::open(dir.path()).unwrap();
        let f = v.read_note("A note.md").unwrap();
        assert_eq!(f.text(), Some("# A"));
        assert_eq!(f.revision.size, 3);
        assert_eq!(f.revision.hash, blake3::hash(b"# A").to_hex().to_string());
        assert!(matches!(
            v.read_note("Projects/diagram.png"),
            Err(Error::NotANote(_))
        ));
    }

    #[test]
    fn save_is_compare_and_swap() {
        let dir = sample();
        let v = Vault::open(dir.path()).unwrap();
        let base = v.read_note("A note.md").unwrap().revision;

        let SaveOutcome::Saved { revision: r1 } =
            v.save_note("A note.md", "# A\nmore", &base).unwrap()
        else {
            panic!("expected a save");
        };
        assert_eq!(
            fs::read_to_string(dir.path().join("A note.md")).unwrap(),
            "# A\nmore"
        );

        // A save based on the old revision is now a conflict and writes nothing.
        let out = v.save_note("A note.md", "stale edit", &base).unwrap();
        assert_eq!(out, SaveOutcome::Conflict { disk: r1.clone() });
        assert_eq!(
            fs::read_to_string(dir.path().join("A note.md")).unwrap(),
            "# A\nmore"
        );

        // An external change is caught the same way.
        fs::write(dir.path().join("A note.md"), "changed elsewhere").unwrap();
        assert!(matches!(
            v.save_note("A note.md", "mine", &r1).unwrap(),
            SaveOutcome::Conflict { .. }
        ));

        // No temporary files are left behind.
        let leftovers: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn saving_unchanged_text_does_not_touch_the_file() {
        let dir = sample();
        let v = Vault::open(dir.path()).unwrap();
        let path = dir.path().join("A note.md");
        let before = fs::metadata(&path).unwrap().modified().unwrap();
        let base = v.read_note("A note.md").unwrap().revision;
        assert!(matches!(
            v.save_note("A note.md", "# A", &base).unwrap(),
            SaveOutcome::Saved { .. }
        ));
        assert_eq!(before, fs::metadata(&path).unwrap().modified().unwrap());
    }

    #[test]
    fn non_utf8_notes_render_lossy_and_are_reported() {
        let dir = sample();
        fs::write(dir.path().join("latin1.md"), b"caf\xe9").unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let r = v.render_note("latin1.md").unwrap();
        assert!(r.lossy);
        assert!(r.html.contains('\u{fffd}'));
        assert!(
            v.diagnostics()
                .iter()
                .any(|i| i.path == "latin1.md" && i.kind == DiagnosticKind::NotUtf8)
        );
    }

    #[test]
    fn rendering_does_not_change_the_file() {
        let dir = sample();
        let path = dir.path().join("b note.md");
        let before = fs::metadata(&path).unwrap().modified().unwrap();
        let v = Vault::open(dir.path()).unwrap();
        v.render_note("b note.md").unwrap();
        assert_eq!(before, fs::metadata(&path).unwrap().modified().unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_notes_are_reported() {
        use std::os::unix::fs::PermissionsExt;
        let dir = sample();
        let path = dir.path().join("A note.md");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let held = File::open(&path).is_err();
        let result = v.read_note("A note.md");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        if held {
            assert!(matches!(result, Err(Error::Io { .. })));
            assert!(
                v.diagnostics()
                    .iter()
                    .any(|i| i.path == "A note.md" && i.kind == DiagnosticKind::UnreadableFile)
            );
        }
    }
}
