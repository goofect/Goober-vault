//! Reading notes on demand, and the revision contract that saving will rely on.
//!
//! Every read returns a `Revision`: the size, the modification time and a BLAKE3 hash of
//! the exact bytes. The hash decides; mtime is only a hint. A save names the revision it
//! was based on, and is refused as a conflict if the file on disk no longer matches it.
//! The full contract, including external changes, is in docs/spec/patching-and-moves.md.

use std::borrow::Cow;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::markdown::render_markdown;
use crate::vault::{DiagnosticKind, EntryKind, TreeEntry, Vault, mtime_ms};
use crate::{Error, Result};

#[cfg(test)]
thread_local! {
    static NOTE_WRITE_WINDOW_TEST_HOOK: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
fn note_write_window_test_hook() {
    NOTE_WRITE_WINDOW_TEST_HOOK.with(|hook| {
        if let Some(hook) = hook.borrow_mut().take() {
            hook();
        }
    });
}

const HYDRATION_WORKERS: usize = 4;
const HYDRATION_QUEUE: usize = 32;
/// The most indexer threads that may wait on content reads at once: half the queue, so
/// interactive reads and save checks keep room while a full index pass runs.
pub(crate) const INDEX_READ_THREADS_MAX: usize = HYDRATION_QUEUE / 2;
pub(crate) const HYDRATION_TIMEOUT: Duration = Duration::from_secs(30);
#[cfg(test)]
use crate::platform::{MACOS_SF_DATALESS, macos_content_unavailable, windows_content_unavailable};

struct HydrationJob {
    /// Whether this read may download an evicted file.
    download: bool,
    operation: HydrationOperation,
}

enum HydrationOperation {
    Read {
        path: std::path::PathBuf,
        root: Option<std::path::PathBuf>,
        max_size: Option<u64>,
        reply: mpsc::Sender<std::result::Result<NoteFile, HydrationFailure>>,
    },
    Revision {
        path: std::path::PathBuf,
        root: Option<std::path::PathBuf>,
        reply: mpsc::Sender<io::Result<Revision>>,
    },
    #[cfg(test)]
    Probe {
        active: Arc<std::sync::atomic::AtomicUsize>,
        maximum: Arc<std::sync::atomic::AtomicUsize>,
        reply: mpsc::Sender<()>,
    },
}

#[derive(Debug)]
pub(crate) enum HydrationFailure {
    QueueFull,
    Timeout,
    Read(io::Error),
    TooLarge(u64),
}

fn hydration_sender() -> &'static SyncSender<HydrationJob> {
    static SENDER: OnceLock<SyncSender<HydrationJob>> = OnceLock::new();
    SENDER.get_or_init(|| {
        let (sender, receiver) = mpsc::sync_channel::<HydrationJob>(HYDRATION_QUEUE);
        let receiver = Arc::new(Mutex::new(receiver));
        for worker in 0..HYDRATION_WORKERS {
            let receiver = Arc::clone(&receiver);
            thread::Builder::new()
                .name(format!("note-hydration-{worker}"))
                .spawn(move || {
                    loop {
                        let job = receiver.lock().unwrap().recv();
                        let Ok(job) = job else { break };
                        crate::platform::allow_downloads(job.download);
                        match job.operation {
                            HydrationOperation::Read {
                                path,
                                root,
                                max_size,
                                reply,
                            } => {
                                let _ = reply.send(read_file(&path, root.as_deref(), max_size));
                            }
                            HydrationOperation::Revision { path, root, reply } => {
                                let _ = reply.send(revision_file(&path, root.as_deref()));
                            }
                            #[cfg(test)]
                            HydrationOperation::Probe {
                                active,
                                maximum,
                                reply,
                            } => {
                                use std::sync::atomic::Ordering;
                                let count = active.fetch_add(1, Ordering::SeqCst) + 1;
                                maximum.fetch_max(count, Ordering::SeqCst);
                                thread::sleep(Duration::from_millis(20));
                                active.fetch_sub(1, Ordering::SeqCst);
                                let _ = reply.send(());
                            }
                        }
                    }
                })
                .expect("could not start note hydration worker");
        }
        sender
    })
}

fn read_hydrated_file_with_max_size(
    path: &Path,
    root: &Path,
    max_size: Option<u64>,
    download: bool,
) -> std::result::Result<NoteFile, HydrationFailure> {
    // The caller asked for this note, and saw whether it has to be downloaded.
    read_hydrated_file_in_root(path, Some(root), max_size, download)
}

pub(crate) fn read_hydrated_file(path: &Path) -> std::result::Result<NoteFile, HydrationFailure> {
    read_hydrated_file_in_root(path, None, None, is_app_file(path))
}

fn read_hydrated_file_in_root(
    path: &Path,
    root: Option<&Path>,
    max_size: Option<u64>,
    download: bool,
) -> std::result::Result<NoteFile, HydrationFailure> {
    let (reply, receiver) = mpsc::channel();
    match hydration_sender().try_send(HydrationJob {
        download,
        operation: HydrationOperation::Read {
            path: path.to_path_buf(),
            root: root.map(Path::to_path_buf),
            max_size,
            reply,
        },
    }) {
        Ok(()) => {}
        Err(TrySendError::Full(_)) => return Err(HydrationFailure::QueueFull),
        Err(TrySendError::Disconnected(_)) => {
            return Err(HydrationFailure::Read(io::Error::other(
                "the hydration workers stopped",
            )));
        }
    }
    wait_for_hydration_result(receiver, HYDRATION_TIMEOUT)
}

pub(crate) fn read_file_bounded_in_root(
    path: &Path,
    root: Option<&Path>,
    max_size: Option<u64>,
) -> io::Result<NoteFile> {
    let result = match root {
        Some(root) => read_hydrated_file_in_root(path, Some(root), max_size, is_app_file(path)),
        None if max_size.is_none() => read_hydrated_file(path),
        None => read_file(path, None, max_size),
    };
    result.map_err(|failure| match failure {
        HydrationFailure::QueueFull => io::Error::new(
            io::ErrorKind::WouldBlock,
            "the bounded content-read queue is full",
        ),
        HydrationFailure::Timeout => io::Error::new(
            io::ErrorKind::TimedOut,
            format!(
                "the content read exceeded {} seconds",
                HYDRATION_TIMEOUT.as_secs()
            ),
        ),
        HydrationFailure::Read(error) => error,
        HydrationFailure::TooLarge(max_size) => io::Error::new(
            io::ErrorKind::InvalidData,
            format!("file exceeds the {max_size}-byte read limit"),
        ),
    })
}

/// The app's own files are needed to run it, so reading one may always download it.
fn is_app_file(path: &Path) -> bool {
    path.components()
        .any(|component| component.as_os_str() == ".notes-app")
}

fn read_hydrated_revision(
    path: &Path,
    root: &Path,
    download: bool,
) -> std::result::Result<Revision, HydrationFailure> {
    let (reply, receiver) = mpsc::channel();
    match hydration_sender().try_send(HydrationJob {
        download,
        operation: HydrationOperation::Revision {
            path: path.to_path_buf(),
            root: Some(root.to_path_buf()),
            reply,
        },
    }) {
        Ok(()) => {}
        Err(TrySendError::Full(_)) => return Err(HydrationFailure::QueueFull),
        Err(TrySendError::Disconnected(_)) => {
            return Err(HydrationFailure::Read(io::Error::other(
                "the hydration workers stopped",
            )));
        }
    }
    match receiver.recv_timeout(HYDRATION_TIMEOUT) {
        Ok(Ok(revision)) => Ok(revision),
        Ok(Err(error)) => Err(HydrationFailure::Read(error)),
        Err(mpsc::RecvTimeoutError::Timeout) => Err(HydrationFailure::Timeout),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(HydrationFailure::Read(io::Error::other(
            "the hydration worker stopped before returning a result",
        ))),
    }
}

fn wait_for_hydration_result(
    receiver: mpsc::Receiver<std::result::Result<NoteFile, HydrationFailure>>,
    timeout: Duration,
) -> std::result::Result<NoteFile, HydrationFailure> {
    match receiver.recv_timeout(timeout) {
        Ok(Ok(file)) => Ok(file),
        Ok(Err(failure)) => Err(failure),
        Err(mpsc::RecvTimeoutError::Timeout) => Err(HydrationFailure::Timeout),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(HydrationFailure::Read(io::Error::other(
            "the hydration worker stopped before returning a result",
        ))),
    }
}

#[cfg(test)]
mod hydration_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn hydration_worker_pool_keeps_bulk_reads_within_its_concurrency_limit() {
        let active = Arc::new(AtomicUsize::new(0));
        let maximum = Arc::new(AtomicUsize::new(0));
        let (reply, replies) = mpsc::channel();
        let jobs = HYDRATION_WORKERS * 4;
        for _ in 0..jobs {
            hydration_sender()
                .send(HydrationJob {
                    download: false,
                    operation: HydrationOperation::Probe {
                        active: Arc::clone(&active),
                        maximum: Arc::clone(&maximum),
                        reply: reply.clone(),
                    },
                })
                .unwrap();
        }
        for _ in 0..jobs {
            replies.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        assert!(maximum.load(Ordering::SeqCst) <= HYDRATION_WORKERS);
        assert_eq!(active.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_slow_provider_read_becomes_a_timeout_result() {
        let (reply, receiver) = mpsc::channel();
        let worker = thread::spawn(move || {
            thread::sleep(Duration::from_millis(25));
            let _ = reply.send(Err(HydrationFailure::Read(io::Error::other(
                "still unavailable",
            ))));
        });
        assert!(matches!(
            wait_for_hydration_result(receiver, Duration::from_millis(1)),
            Err(HydrationFailure::Timeout)
        ));
        worker.join().unwrap();
    }

    #[test]
    fn platform_recall_bits_are_recognized() {
        assert!(macos_content_unavailable(MACOS_SF_DATALESS));
        assert!(!macos_content_unavailable(0));
        assert!(windows_content_unavailable(0x0000_1000));
        assert!(windows_content_unavailable(0x0004_0000));
        assert!(windows_content_unavailable(0x0040_0000));
        assert!(!windows_content_unavailable(0));
    }
}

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
    /// Stable catalog identity for this note, when it has been indexed (D52).
    pub note_entity_id: Option<String>,
    /// True when replacement characters were needed; such a note must stay read-only.
    pub lossy: bool,
    /// True when the whole vault is open read-only (D66); the note cannot be edited.
    #[serde(default)]
    pub vault_read_only: bool,
    /// True when the file's permissions do not allow changing this note (REQ-STO-29).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub file_read_only: bool,
}

/// The answer to a save. A conflict writes nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum SaveOutcome {
    Saved { revision: Revision },
    Conflict { disk: Revision },
}

fn open_regular_file(path: &Path, root: Option<&Path>) -> io::Result<File> {
    open_regular_file_with(path, root, || {})
}

fn open_regular_file_with(
    path: &Path,
    root: Option<&Path>,
    before_open: impl FnOnce(),
) -> io::Result<File> {
    let relative = if let Some(root) = root {
        let relative = path.strip_prefix(root).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "note is outside the vault root",
            )
        })?;
        let mut component = root.to_path_buf();
        for part in relative.components() {
            component.push(part);
            if fs::symlink_metadata(&component)?.file_type().is_symlink() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "note path contains a symbolic link",
                ));
            }
        }
        Some(relative)
    } else {
        None
    };
    #[cfg(not(unix))]
    let _ = &relative;

    if !fs::symlink_metadata(path)?.file_type().is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "note is not a regular file",
        ));
    }

    before_open();
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Inspect the note itself, not what it points to.
        options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    #[cfg(unix)]
    let file = if let (Some(root), Some(relative)) = (root, relative) {
        open_regular_file_beneath(root, relative)?
    } else {
        options.open(path)?
    };
    #[cfg(not(unix))]
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    // A link is not a file here. On Windows that covers every name surrogate, junctions too.
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "note is not a regular file",
        ));
    }
    #[cfg(windows)]
    let file = open_through_provider(path, file, &metadata)?;
    Ok(file)
}

/// Cloud providers and deduplication mark ordinary files as reparse points. Only a normal
/// open lets them serve the content; the inspecting handle could return stub bytes.
#[cfg(windows)]
fn open_through_provider(
    path: &Path,
    inspected: File,
    metadata: &fs::Metadata,
) -> io::Result<File> {
    use std::os::windows::fs::MetadataExt;
    if metadata.file_attributes() & 0x0000_0400 == 0 {
        return Ok(inspected); // no FILE_ATTRIBUTE_REPARSE_POINT
    }
    let file = File::open(path)?;
    // This open follows links, so refuse a path that became one since it was inspected.
    if !fs::symlink_metadata(path)?.file_type().is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "note is not a regular file",
        ));
    }
    Ok(file)
}

#[cfg(unix)]
fn open_regular_file_beneath(root: &Path, relative: &Path) -> io::Result<File> {
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;

    let mut directory = File::open(root)?;
    if !directory.metadata()?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "vault root is not a directory",
        ));
    }

    let mut components = relative.components().peekable();
    while let Some(component) = components.next() {
        let std::path::Component::Normal(name) = component else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "note path is not relative to the vault root",
            ));
        };
        let name = CString::new(name.as_bytes()).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "note path contains a null byte",
            )
        })?;
        let final_component = components.peek().is_none();
        let flags = libc::O_RDONLY
            | libc::O_CLOEXEC
            | libc::O_NOFOLLOW
            | if final_component {
                libc::O_NONBLOCK
            } else {
                libc::O_DIRECTORY
            };
        let fd = unsafe { libc::openat(directory.as_raw_fd(), name.as_ptr(), flags) };
        if fd == -1 {
            return Err(io::Error::last_os_error());
        }
        let opened = unsafe { File::from_raw_fd(fd) };
        if final_component {
            return Ok(opened);
        }
        if !opened.metadata()?.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "note path contains a non-directory component",
            ));
        }
        directory = opened;
    }

    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        "note path has no file name",
    ))
}

fn read_file(
    path: &Path,
    root: Option<&Path>,
    max_size: Option<u64>,
) -> std::result::Result<NoteFile, HydrationFailure> {
    let f = open_regular_file(path, root).map_err(HydrationFailure::Read)?;
    let meta = f.metadata().map_err(HydrationFailure::Read)?;
    if let Some(max_size) = max_size
        && meta.len() > max_size
    {
        return Err(HydrationFailure::TooLarge(max_size));
    }
    let mut bytes = Vec::with_capacity(meta.len().min(max_size.unwrap_or(u64::MAX)) as usize);
    if let Some(max_size) = max_size {
        f.take(max_size.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(HydrationFailure::Read)?;
        if bytes.len() as u64 > max_size {
            return Err(HydrationFailure::TooLarge(max_size));
        }
    } else {
        let mut f = f;
        f.read_to_end(&mut bytes).map_err(HydrationFailure::Read)?;
    }
    Ok(NoteFile {
        revision: Revision::of(&bytes, mtime_ms(&meta)),
        bytes,
    })
}

/// Hashes a note without retaining its body. Reconciliation uses this even when file size
/// and modification time are unchanged, since external tools can preserve both.
fn revision_file(path: &Path, root: Option<&Path>) -> io::Result<Revision> {
    let mut f = open_regular_file(path, root)?;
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

/// Whether this user may not change the file (REQ-STO-29). Replacing by rename needs no
/// permission on the file itself, so it is asked first. Both questions are needed: the mode
/// bits (on Windows the read-only attribute) protect a file even from root, which may open
/// any file; asking the system also covers a file that others may write but this user may not.
pub(crate) fn is_read_only(path: &Path) -> bool {
    if fs::metadata(path).is_ok_and(|meta| meta.permissions().readonly()) {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        if let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) {
            // SAFETY: `path` is a NUL-terminated string that outlives the call.
            if unsafe { libc::access(path.as_ptr(), libc::W_OK) } == -1 {
                return matches!(
                    io::Error::last_os_error().kind(),
                    io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem
                );
            }
        }
    }
    false
}

/// The error for a failed write: a read-only file gets its own code.
pub(crate) fn write_error(path: &Path, source: io::Error) -> Error {
    if source.kind() == io::ErrorKind::PermissionDenied && is_read_only(path) {
        return Error::ReadOnlyFile(path.display().to_string());
    }
    Error::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// Writes through a hidden temporary file in the same folder, then renames it over the
/// note, so a crash leaves either the old file or the new one, never half of each.
fn same_open_file(path: &Path, locked: &File, root: Option<&Path>) -> io::Result<bool> {
    let path_file = open_regular_file(path, root)?;
    crate::lock::same_file(&path_file, locked)
}

pub(crate) fn can_lock_file_in_root(path: &Path, root: &Path) -> io::Result<bool> {
    let file = open_regular_file(path, Some(root))?;
    match crate::lock::try_lock(file) {
        Ok(_locked) => Ok(true),
        Err(std::fs::TryLockError::WouldBlock) => Ok(false),
        Err(std::fs::TryLockError::Error(error))
            if matches!(
                error.kind(),
                io::ErrorKind::Unsupported | io::ErrorKind::PermissionDenied
            ) =>
        {
            Ok(true)
        }
        Err(std::fs::TryLockError::Error(error)) => Err(error),
    }
}

/// The name of the file a note is written to before it takes `name`'s place. A file name
/// may already be as long as the system allows, so only the start of it is kept.
pub(crate) fn temp_name(name: &str, nanos: u128) -> String {
    let mut end = name.len().min(100);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    format!(".{}.{}.{nanos}.tmp", &name[..end], std::process::id())
}

pub(crate) fn write_atomic(
    path: &Path,
    bytes: &[u8],
    expected_hash: &str,
) -> io::Result<Option<Revision>> {
    write_atomic_with_root(path, None, bytes, expected_hash, None)
}

pub(crate) fn write_atomic_in_root(
    path: &Path,
    root: &Path,
    bytes: &[u8],
    expected_hash: &str,
) -> io::Result<Option<Revision>> {
    write_atomic_with_root(path, Some(root), bytes, expected_hash, None)
}

pub(crate) fn write_atomic_in_root_bounded(
    path: &Path,
    root: &Path,
    bytes: &[u8],
    expected_hash: &str,
    max_size: u64,
) -> io::Result<Option<Revision>> {
    write_atomic_with_root(path, Some(root), bytes, expected_hash, Some(max_size))
}

/// The replacement is a new file, so what the old one carried is copied over: extended
/// attributes (Finder tags) and the creation date. Best effort: a filesystem without them
/// must not stop a save.
/// shortcut: macOS only; copy xattrs on Linux and streams on Windows when a user needs them.
#[cfg(target_os = "macos")]
fn keep_file_metadata(path: &Path, new: &File, old: &fs::Metadata) {
    use std::os::fd::AsRawFd;
    use std::os::macos::fs::FileTimesExt;
    if let Ok(source) = File::open(path) {
        // SAFETY: both descriptors are open for the whole call; no state object is used.
        unsafe {
            libc::fcopyfile(
                source.as_raw_fd(),
                new.as_raw_fd(),
                std::ptr::null_mut(),
                libc::COPYFILE_XATTR,
            );
        }
    }
    if let Ok(created) = old.created() {
        let _ = new.set_times(std::fs::FileTimes::new().set_created(created));
    }
}

#[cfg(not(target_os = "macos"))]
fn keep_file_metadata(_path: &Path, _new: &File, _old: &fs::Metadata) {}

fn write_atomic_with_root(
    path: &Path,
    root: Option<&Path>,
    bytes: &[u8],
    expected_hash: &str,
    max_size: Option<u64>,
) -> io::Result<Option<Revision>> {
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
    let tmp = dir.join(temp_name(&name, nanos));
    let result = (|| -> io::Result<Option<Revision>> {
        let note_file = match OpenOptions::new().read(true).write(true).open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => File::open(path)?,
            Err(error) => return Err(error),
        };
        let locked_file = match crate::lock::try_lock(note_file) {
            Ok(file) => Some(file),
            Err(std::fs::TryLockError::WouldBlock) => {
                return Ok(Some(
                    read_file_bounded_in_root(path, root, max_size)?.revision,
                ));
            }
            Err(std::fs::TryLockError::Error(error))
                if matches!(
                    error.kind(),
                    io::ErrorKind::Unsupported | io::ErrorKind::PermissionDenied
                ) =>
            {
                None
            }
            Err(std::fs::TryLockError::Error(error)) => return Err(error),
        };
        if let Some(locked_file) = &locked_file
            && !same_open_file(path, locked_file.file(), root)?
        {
            return Ok(Some(
                read_file_bounded_in_root(path, root, max_size)?.revision,
            ));
        }
        let lock_supported = locked_file.is_some();
        let current = read_file_bounded_in_root(path, root, max_size)?;
        if current.revision.hash != expected_hash {
            return Ok(Some(current.revision));
        }
        // Every rewrite of a file comes through here, so none replaces a read-only one.
        if is_read_only(path) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "the file is read-only, so nothing was written",
            ));
        }
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(bytes)?;
        if let Ok(old) = fs::metadata(path) {
            fs::set_permissions(&tmp, old.permissions())?;
            keep_file_metadata(path, &f, &old);
        }
        f.sync_all()?;
        #[cfg(test)]
        note_write_window_test_hook();
        // Recheck after preparing the temporary file, as close to replacement as possible.
        // Revision checks still cover folders that cannot lock note files.
        let current = read_file_bounded_in_root(path, root, max_size)?;
        if current.revision.hash != expected_hash
            || (lock_supported
                && !same_open_file(path, locked_file.as_ref().unwrap().file(), root)?)
        {
            return Ok(Some(current.revision));
        }
        crate::write_token::issue_bytes(path, bytes);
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
        self.read_note_with_max_size(rel, None)
    }

    /// Reads a note from disk through the bounded content-read path, refusing files larger
    /// than `max_size` before reading their contents.
    pub fn read_note_with_max_size(&self, rel: &str, max_size: Option<u64>) -> Result<NoteFile> {
        self.read_note_as(rel, max_size, false)
    }

    /// Reads a note a person asked for: the only read that may download a note that is
    /// only in the cloud (REQ-STO-24). Indexing and other background work use `read_note`.
    pub(crate) fn open_note(&self, rel: &str) -> Result<NoteFile> {
        self.read_note_as(rel, None, true)
    }

    fn read_note_as(&self, rel: &str, max_size: Option<u64>, asked: bool) -> Result<NoteFile> {
        #[cfg(test)]
        if asked {
            asked_reads::record(self.root(), rel);
        }
        let entry = self.note_entry(rel)?;
        let path = self.abs_path(entry);
        let provider_unavailable = self.needs_hydration(rel);
        let download = asked && provider_unavailable;
        let owns_progress = download && self.begin_download(rel);
        let result = read_hydrated_file_with_max_size(&path, self.root(), max_size, download);
        if owns_progress {
            self.end_download(rel);
        }
        match result {
            Ok(file) => {
                if provider_unavailable {
                    self.clear_availability_diagnostics(rel);
                }
                Ok(file)
            }
            Err(failure) => Err(self.hydration_error(rel, &path, failure, provider_unavailable)),
        }
    }

    /// Checks the current file revision using bounded memory.
    pub(crate) fn note_revision(&self, rel: &str) -> Result<Revision> {
        let path = self.abs_path(self.note_entry(rel)?);
        let provider_unavailable = self.needs_hydration(rel);
        let result = read_hydrated_revision(&path, self.root(), false);
        match result {
            Ok(revision) => {
                if provider_unavailable {
                    self.clear_availability_diagnostics(rel);
                }
                Ok(revision)
            }
            Err(failure) => Err(self.hydration_error(rel, &path, failure, provider_unavailable)),
        }
    }

    fn hydration_error(
        &self,
        rel: &str,
        path: &Path,
        failure: HydrationFailure,
        provider_unavailable: bool,
    ) -> Error {
        match failure {
            HydrationFailure::QueueFull => {
                let message = "The bounded content-read queue is full; retry this note shortly.";
                self.record_diagnostic(rel, DiagnosticKind::FileUnavailable, message);
                Error::FileUnavailable(format!("{rel}: {message}"))
            }
            HydrationFailure::Timeout => {
                let message = format!(
                    "The content read did not finish within {} seconds.",
                    HYDRATION_TIMEOUT.as_secs()
                );
                self.record_diagnostic(rel, DiagnosticKind::HydrationTimeout, message.clone());
                Error::FileUnavailable(format!("{rel}: {message}"))
            }
            HydrationFailure::TooLarge(max_size) => Error::Io {
                path: path.to_path_buf(),
                source: io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("file exceeds the {max_size}-byte read limit"),
                ),
            },
            HydrationFailure::Read(source) if crate::platform::refused_download(&source) => {
                let message = "This file is only in the cloud. Open it to download it.";
                self.record_diagnostic(rel, DiagnosticKind::FileUnavailable, message);
                Error::FileUnavailable(format!("{rel}: {message}"))
            }
            HydrationFailure::Read(source) if provider_unavailable || self.possibly_remote() => {
                let message = format!("Could not hydrate this note: {source}");
                self.record_diagnostic(rel, DiagnosticKind::FileUnavailable, message.clone());
                Error::FileUnavailable(format!("{rel}: {message}"))
            }
            HydrationFailure::Read(source) => {
                self.record_diagnostic(rel, DiagnosticKind::UnreadableFile, source.to_string());
                Error::Io {
                    path: path.to_path_buf(),
                    source,
                }
            }
        }
    }

    fn clear_availability_diagnostics(&self, rel: &str) {
        self.clear_diagnostics(
            rel,
            &[
                DiagnosticKind::FileUnavailable,
                DiagnosticKind::HydrationTimeout,
            ],
        );
    }

    /// Reads a note for display or search, recording a non-UTF-8 note as an issue.
    pub(crate) fn read_note_lossy(&self, rel: &str) -> Result<(NoteFile, bool)> {
        let file = self.read_note(rel)?;
        Ok(self.marked_lossy(rel, file))
    }

    fn marked_lossy(&self, rel: &str, file: NoteFile) -> (NoteFile, bool) {
        let lossy = file.text().is_none();
        if lossy {
            self.record_diagnostic(
                rel,
                DiagnosticKind::NotUtf8,
                "Not valid UTF-8: shown with replacement characters and read-only.",
            );
        }
        (file, lossy)
    }

    pub fn render_note(&self, rel: &str) -> Result<RenderedNote> {
        let (file, lossy) = self.marked_lossy(rel, self.open_note(rel)?);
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
        self.note_source(rel, file, lossy)
    }

    /// The source of a note a person is opening, downloading it if need be.
    pub(crate) fn open_note_source(&self, rel: &str) -> Result<NoteSource> {
        let (file, lossy) = self.marked_lossy(rel, self.open_note(rel)?);
        self.note_source(rel, file, lossy)
    }

    fn note_source(&self, rel: &str, file: NoteFile, lossy: bool) -> Result<NoteSource> {
        Ok(NoteSource {
            path: rel.to_string(),
            text: file.text_lossy().into_owned(),
            revision: file.revision,
            note_entity_id: None,
            lossy,
            vault_read_only: false,
            file_read_only: is_read_only(&self.abs_path(self.note_entry(rel)?)),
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
        // A save is asked for, so a note evicted since it was opened comes back.
        let disk = self.open_note(rel)?;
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
        if is_read_only(&path) {
            return Err(Error::ReadOnlyFile(rel.to_string()));
        }
        match write_atomic_in_root(&path, self.root(), text.as_bytes(), &base.hash) {
            Ok(Some(disk)) => return Ok(SaveOutcome::Conflict { disk }),
            Ok(None) => {}
            Err(source)
                if source.kind() == io::ErrorKind::TimedOut
                    || source.kind() == io::ErrorKind::WouldBlock
                    || self.needs_hydration(rel)
                    || self.possibly_remote() =>
            {
                let timeout = source.kind() == io::ErrorKind::TimedOut;
                let kind = if timeout {
                    DiagnosticKind::HydrationTimeout
                } else {
                    DiagnosticKind::FileUnavailable
                };
                self.record_diagnostic(rel, kind, source.to_string());
                return Err(Error::FileUnavailable(format!("{rel}: {source}")));
            }
            Err(source) => return Err(io_err(source)),
        }
        let meta = fs::metadata(&path).map_err(io_err)?;
        Ok(SaveOutcome::Saved {
            revision: Revision::of(text.as_bytes(), mtime_ms(&meta)),
        })
    }
}

#[cfg(test)]
mod tests;

/// Which reads said a person asked, so a test can show that indexing never does.
#[cfg(test)]
pub(crate) mod asked_reads {
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    static ASKED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

    pub(super) fn record(root: &Path, rel: &str) {
        ASKED.lock().unwrap().push(root.join(rel));
    }

    pub(crate) fn under(root: &Path) -> usize {
        let asked = ASKED.lock().unwrap();
        asked.iter().filter(|path| path.starts_with(root)).count()
    }
}
