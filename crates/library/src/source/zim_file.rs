//! Store layer: the ZIM container, read with bounded positioned reads. Every number in the
//! file is untrusted: offsets are checked against the file length before they are used.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use super::{MAX_ENTRY_BYTES, check_ratio, read_limited};
use crate::error::{Error, Result};

const MAGIC: u32 = 72_173_914;
const HEADER_LEN: usize = 80;
/// The most bytes the MIME type list, and one directory entry, may take.
const MAX_LIST_BYTES: u64 = 64 * 1024;
/// The most bytes one decompressed cluster may hold.
const MAX_CLUSTER_BYTES: u64 = 64 * 1024 * 1024;
const MAX_REDIRECTS: usize = 50;

const REDIRECT: u16 = 0xffff;
const ZSTD: u8 = 5;

pub(super) struct Dirent {
    pub namespace: u8,
    /// Raw, as the file sorts them.
    pub path: Vec<u8>,
    /// Empty when the entry has none of its own.
    pub title: String,
    pub target: Target,
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Target {
    Content {
        mime: u16,
        cluster: u32,
        blob: u32,
    },
    Redirect(u32),
    /// Link targets and deleted entries, which hold nothing.
    Other,
}

struct Cluster {
    start: u64,
    zstd: bool,
    offset_len: usize,
}

pub(super) struct ZimFile {
    file: File,
    path: PathBuf,
    len: u64,
    header: [u8; HEADER_LEN],
    entry_count: u32,
    cluster_count: u32,
    path_ptr_pos: u64,
    cluster_ptr_pos: u64,
    checksum_pos: u64,
    mimes: Vec<String>,
    /// The last decompressed cluster; `None` when it failed, so it is not tried again.
    last: Option<(u32, Option<Vec<u8>>)>,
}

fn malformed(message: impl std::fmt::Display) -> Error {
    Error::Malformed(format!("ZIM: {message}"))
}

/// The little-endian number at `at`; `bytes` must be long enough.
fn le<const N: usize>(bytes: &[u8], at: usize) -> u64 {
    let mut wide = [0; 8];
    wide[..N].copy_from_slice(&bytes[at..at + N]);
    u64::from_le_bytes(wide)
}

impl ZimFile {
    /// Reads the header and the MIME type list, and nothing else.
    pub(super) fn open(path: &Path) -> Result<Self> {
        let unavailable = |_| Error::WorkUnavailable(path.display().to_string());
        let metadata = std::fs::metadata(path).map_err(unavailable)?;
        if notes_core::content_evicted(&metadata) {
            return Err(Error::WorkUnavailable(path.display().to_string()));
        }
        let mut zim = Self {
            file: File::open(path).map_err(unavailable)?,
            path: path.to_path_buf(),
            len: metadata.len(),
            header: [0; HEADER_LEN],
            entry_count: 0,
            cluster_count: 0,
            path_ptr_pos: 0,
            cluster_ptr_pos: 0,
            checksum_pos: 0,
            mimes: Vec::new(),
            last: None,
        };
        let bytes = zim.read_at(0, HEADER_LEN as u64)?;
        zim.header.copy_from_slice(&bytes);
        if le::<4>(&bytes, 0) != u64::from(MAGIC) {
            return Err(malformed("not a ZIM file"));
        }
        if le::<2>(&bytes, 4) != 6 || le::<2>(&bytes, 6) < 1 {
            return Err(Error::UnsupportedSource(
                "this ZIM file uses an old layout; only format 6.1 and later is read".into(),
            ));
        }
        zim.entry_count = le::<4>(&bytes, 24) as u32;
        zim.cluster_count = le::<4>(&bytes, 28) as u32;
        zim.path_ptr_pos = le::<8>(&bytes, 32);
        zim.cluster_ptr_pos = le::<8>(&bytes, 48);
        zim.checksum_pos = le::<8>(&bytes, 72);
        if zim.checksum_pos.checked_add(16) != Some(zim.len) {
            return Err(malformed("the file is incomplete or damaged"));
        }
        for (pos, count) in [
            (zim.path_ptr_pos, zim.entry_count),
            (zim.cluster_ptr_pos, zim.cluster_count),
        ] {
            let end = pos.checked_add(u64::from(count) * 8);
            if end.is_none_or(|end| end > zim.len) {
                return Err(malformed("a pointer list runs past the end of the file"));
            }
        }
        if le::<8>(&bytes, 56) != HEADER_LEN as u64 {
            return Err(malformed("the MIME type list is misplaced"));
        }
        let list_len = MAX_LIST_BYTES.min(zim.len - HEADER_LEN as u64);
        let list = zim.read_at(HEADER_LEN as u64, list_len)?;
        let mut names = list.split(|&byte| byte == 0);
        loop {
            match names.next() {
                Some([]) => break,
                Some(name) => zim.mimes.push(String::from_utf8_lossy(name).into_owned()),
                None => return Err(malformed("the MIME type list has no end")),
            }
        }
        Ok(zim)
    }

    pub(super) fn entry_count(&self) -> u32 {
        self.entry_count
    }

    pub(super) fn mime(&self, id: u16) -> Option<&str> {
        self.mimes.get(usize::from(id)).map(String::as_str)
    }

    fn unavailable(&self) -> Error {
        Error::WorkUnavailable(self.path.display().to_string())
    }

    /// Reads exactly `len` bytes. Out of the file is malformed; a failed read is unavailable.
    fn read_at(&mut self, pos: u64, len: u64) -> Result<Vec<u8>> {
        if pos.checked_add(len).is_none_or(|end| end > self.len) {
            return Err(malformed("an offset points outside the file"));
        }
        let mut bytes = vec![0; len as usize];
        self.file
            .seek(SeekFrom::Start(pos))
            .and_then(|_| self.file.read_exact(&mut bytes))
            .map_err(|_| self.unavailable())?;
        Ok(bytes)
    }

    fn pointer(&mut self, list: u64, index: u32, count: u32) -> Result<u64> {
        if index >= count {
            return Err(malformed("an index is out of range"));
        }
        let bytes = self.read_at(list + u64::from(index) * 8, 8)?;
        Ok(le::<8>(&bytes, 0))
    }

    pub(super) fn dirent(&mut self, index: u32) -> Result<Dirent> {
        let pos = self.pointer(self.path_ptr_pos, index, self.entry_count)?;
        let available = self.len.saturating_sub(pos);
        // Most entries are short; the rest are read again at the full limit.
        for window in [512, MAX_LIST_BYTES] {
            let bytes = self.read_at(pos, window.min(available))?;
            if let Some(dirent) = parse_dirent(&bytes) {
                return Ok(dirent);
            }
        }
        Err(malformed("a directory entry has no end"))
    }

    /// Binary search over the entries, which are sorted by namespace and then path.
    pub(super) fn find(&mut self, namespace: u8, path: &str) -> Result<Option<Dirent>> {
        let wanted = (namespace, path.as_bytes());
        let (mut low, mut high) = (0, self.entry_count);
        while low < high {
            let middle = low + (high - low) / 2;
            let entry = self.dirent(middle)?;
            match (entry.namespace, entry.path.as_slice()).cmp(&wanted) {
                std::cmp::Ordering::Less => low = middle + 1,
                std::cmp::Ordering::Greater => high = middle,
                std::cmp::Ordering::Equal => return Ok(Some(entry)),
            }
        }
        Ok(None)
    }

    pub(super) fn resolve(&mut self, mut entry: Dirent) -> Result<Dirent> {
        for _ in 0..MAX_REDIRECTS {
            let Target::Redirect(index) = entry.target else {
                return Ok(entry);
            };
            entry = self.dirent(index)?;
        }
        Err(malformed("redirects go in a circle"))
    }

    fn cluster(&mut self, index: u32) -> Result<Cluster> {
        let start = self.pointer(self.cluster_ptr_pos, index, self.cluster_count)?;
        let info = self.read_at(start, 1)?[0];
        let zstd = match info & 0x0f {
            0 | 1 => false,
            ZSTD => true,
            4 => {
                return Err(Error::UnsupportedSource(
                    "this ZIM file is compressed with xz; only zstd is read".into(),
                ));
            }
            other => {
                return Err(Error::UnsupportedSource(format!(
                    "this ZIM file uses compression {other}; only zstd is read"
                )));
            }
        };
        Ok(Cluster {
            start,
            zstd,
            offset_len: if info & 0x10 == 0 { 4 } else { 8 },
        })
    }

    /// Fails when the cluster's compression cannot be read.
    pub(super) fn check_cluster(&mut self, index: u32) -> Result<()> {
        self.cluster(index).map(drop)
    }

    pub(super) fn blob(&mut self, cluster: u32, blob: u32) -> Result<Vec<u8>> {
        let info = self.cluster(cluster)?;
        let width = info.offset_len;
        // Where the offset at `index` sits in the table.
        let at = |index: u64| index * width as u64;
        if info.zstd {
            let data = self.decompressed(cluster, &info)?;
            let offset = |index: u64| -> Result<u64> {
                let pos = usize::try_from(at(index)).map_err(malformed)?;
                let bytes = data.get(pos..pos.saturating_add(width));
                Ok(wide(
                    bytes.ok_or_else(|| malformed("a blob is out of range"))?,
                ))
            };
            let (start, end) = blob_range(&offset, width, blob)?;
            let bytes = usize::try_from(start)
                .ok()
                .zip(usize::try_from(end).ok())
                .and_then(|(start, end)| data.get(start..end));
            Ok(bytes
                .ok_or_else(|| malformed("a blob is out of range"))?
                .to_vec())
        } else {
            let base = info.start + 1;
            let mut table = [0, 0, 0];
            for (slot, index) in [0, u64::from(blob), u64::from(blob) + 1]
                .into_iter()
                .enumerate()
            {
                let pos = base.saturating_add(at(index));
                table[slot] = wide(&self.read_at(pos, width as u64)?);
            }
            let offset = |index: u64| -> Result<u64> {
                Ok(match index {
                    0 => table[0],
                    index if index == u64::from(blob) => table[1],
                    _ => table[2],
                })
            };
            let (start, end) = blob_range(&offset, width, blob)?;
            self.read_at(base.saturating_add(start), end - start)
        }
    }

    fn decompressed(&mut self, index: u32, info: &Cluster) -> Result<&[u8]> {
        if self.last.as_ref().is_none_or(|(last, _)| *last != index) {
            match self.decompress(index, info) {
                Ok(data) => self.last = Some((index, Some(data))),
                Err(error @ Error::WorkUnavailable(_)) => return Err(error),
                Err(error) => {
                    self.last = Some((index, None));
                    return Err(error);
                }
            }
        }
        self.last
            .as_ref()
            .and_then(|(_, data)| data.as_deref())
            .ok_or_else(|| malformed(format!("cluster {index} could not be read")))
    }

    fn decompress(&mut self, index: u32, info: &Cluster) -> Result<Vec<u8>> {
        let next = if index + 1 < self.cluster_count {
            self.pointer(self.cluster_ptr_pos, index + 1, self.cluster_count)?
        } else {
            self.checksum_pos
        };
        // Clusters are normally in order; if not, the frame still ends the read.
        let end = if next > info.start {
            next.min(self.checksum_pos)
        } else {
            self.checksum_pos
        };
        let compressed = end.saturating_sub(info.start + 1);
        self.file
            .seek(SeekFrom::Start(info.start + 1))
            .map_err(|_| self.unavailable())?;
        let mut input = Watched {
            inner: (&self.file).take(compressed),
            failed: false,
        };
        let data = zstd::stream::read::Decoder::with_buffer(BufReader::new(&mut input))
            .map_err(malformed)
            .and_then(|decoder| {
                read_limited(decoder.single_frame(), MAX_CLUSTER_BYTES, "a ZIM cluster")
            });
        if input.failed {
            return Err(self.unavailable());
        }
        let data = data?;
        check_ratio("a ZIM cluster", compressed, data.len() as u64)?;
        Ok(data)
    }

    /// Changes whenever a writer saves a new file, without reading the whole of it.
    pub(super) fn identity(&mut self) -> Result<String> {
        let checksum = self.read_at(self.checksum_pos, 16)?;
        let mut hasher = blake3::Hasher::new();
        hasher.update(&self.header);
        hasher.update(&checksum);
        hasher.update(&self.len.to_le_bytes());
        Ok(hasher.finalize().to_hex().to_string())
    }
}

/// Remembers that the file failed, not the data: a decoder reports both as I/O errors.
struct Watched<'a> {
    inner: std::io::Take<&'a File>,
    failed: bool,
}

impl Read for Watched<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let read = self.inner.read(buffer);
        match &read {
            // The file ended before the cluster did.
            Ok(0) => self.failed |= !buffer.is_empty() && self.inner.limit() > 0,
            Err(error) => self.failed |= error.kind() != std::io::ErrorKind::Interrupted,
            Ok(_) => {}
        }
        read
    }
}

fn wide(bytes: &[u8]) -> u64 {
    match bytes.len() {
        4 => le::<4>(bytes, 0),
        _ => le::<8>(bytes, 0),
    }
}

/// Where blob `blob` starts and ends, from a cluster's offset table.
fn blob_range(offset: &impl Fn(u64) -> Result<u64>, width: usize, blob: u32) -> Result<(u64, u64)> {
    // The first offset is the table's own size: one entry more than there are blobs.
    let count = offset(0)? / width as u64;
    let blob = u64::from(blob);
    if blob + 1 >= count {
        return Err(malformed("a blob is out of range"));
    }
    let (start, end) = (offset(blob)?, offset(blob + 1)?);
    if end < start {
        return Err(malformed("blob offsets run backwards"));
    }
    if end - start > MAX_ENTRY_BYTES {
        return Err(Error::LimitExceeded(format!(
            "a ZIM entry is larger than {} MiB",
            MAX_ENTRY_BYTES / 1024 / 1024
        )));
    }
    Ok((start, end))
}

fn parse_dirent(bytes: &[u8]) -> Option<Dirent> {
    let mime = u16::from_le_bytes(bytes.get(0..2)?.try_into().ok()?);
    let namespace = *bytes.get(3)?;
    let number = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    let (target, strings) = match mime {
        REDIRECT => (Target::Redirect(number(8)?), 12),
        0xfffd | 0xfffe => (Target::Other, 8),
        mime => (
            Target::Content {
                mime,
                cluster: number(8)?,
                blob: number(12)?,
            },
            16,
        ),
    };
    let mut parts = bytes.get(strings..)?.split(|&byte| byte == 0);
    let path = parts.next()?;
    let title = parts.next()?;
    // A third part exists only when the title's NUL was found.
    parts.next()?;
    let path = path.to_vec();
    let title = String::from_utf8_lossy(title).into_owned();
    Some(Dirent {
        namespace,
        path,
        title,
        target,
    })
}

#[cfg(test)]
#[path = "../../tests/support/zim.rs"]
pub(super) mod writer;

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::writer::ZimWriter;
    use super::*;

    fn fixture() -> ZimWriter {
        ZimWriter::new()
            .html("Alpha", "Alpha", 1, "<h1>Alpha</h1>")
            .html("Delta", "Delta", 0, "<h1>Delta</h1>")
            .redirect("Delta_prime", "Delta prime", "Delta")
            .compressed(1)
    }

    fn write(bytes: &[u8]) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("work.zim");
        std::fs::write(&path, bytes).unwrap();
        (dir, path)
    }

    fn open(bytes: &[u8]) -> Result<ZimFile> {
        let (_dir, path) = write(bytes);
        ZimFile::open(&path)
    }

    fn content(file: &mut ZimFile, path: &str) -> Result<Vec<u8>> {
        let entry = file.find(b'C', path)?.expect(path);
        match entry.target {
            Target::Content { cluster, blob, .. } => file.blob(cluster, blob),
            _ => panic!("{path} holds no content"),
        }
    }

    /// The info byte of a cluster, found the way the reader finds it.
    fn info_byte(bytes: &[u8], cluster: usize) -> usize {
        let list = u64::from_le_bytes(bytes[48..56].try_into().unwrap()) as usize;
        let at = list + cluster * 8;
        u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap()) as usize
    }

    #[test]
    fn reads_entries_from_stored_and_compressed_clusters() {
        let mut file = open(&fixture().build()).unwrap();
        assert_eq!(content(&mut file, "Alpha").unwrap(), b"<h1>Alpha</h1>");
        assert_eq!(content(&mut file, "Delta").unwrap(), b"<h1>Delta</h1>");
        assert!(file.find(b'C', "Beta").unwrap().is_none());
        let redirect = file.find(b'C', "Delta_prime").unwrap().unwrap();
        assert_eq!(redirect.title, "Delta prime");
        assert_eq!(file.resolve(redirect).unwrap().path, b"Delta");
    }

    #[test]
    fn a_partial_download_is_refused() {
        let bytes = fixture().build();
        let error = open(&bytes[..bytes.len() - 1]).err().unwrap();
        assert_eq!(error.code(), "malformed_source", "{error}");
    }

    #[test]
    fn old_layouts_and_xz_are_refused_by_name() {
        let mut old = fixture();
        old.minor = 0;
        let error = open(&old.build()).err().unwrap();
        assert_eq!(error.code(), "unsupported_source");
        assert!(error.to_string().contains("6.1"), "{error}");

        let mut bytes = fixture().build();
        let at = info_byte(&bytes, 1);
        bytes[at] = 4;
        let mut file = open(&bytes).unwrap();
        for error in [
            file.check_cluster(1).unwrap_err(),
            content(&mut file, "Alpha").unwrap_err(),
        ] {
            assert_eq!(error.code(), "unsupported_source");
            assert!(error.to_string().contains("xz"), "{error}");
        }
        file.check_cluster(0).unwrap();
    }

    #[test]
    fn corrupt_bytes_are_errors_never_panics() {
        let good = fixture().build();
        let (_dir, path) = write(&good);
        for at in 0..good.len() {
            let mut bytes = good.clone();
            bytes[at] = 0xff;
            std::fs::write(&path, &bytes).unwrap();
            let Ok(mut file) = ZimFile::open(&path) else {
                continue;
            };
            let _ = file.identity();
            for index in 0..file.entry_count().min(8) {
                let Ok(entry) = file.dirent(index) else {
                    continue;
                };
                let _ = file.find(entry.namespace, &String::from_utf8_lossy(&entry.path));
                if let Ok(Target::Content { cluster, blob, .. }) =
                    file.resolve(entry).map(|entry| entry.target)
                {
                    let _ = file.check_cluster(cluster);
                    let _ = file.blob(cluster, blob);
                }
            }
        }
    }

    #[test]
    fn oversized_content_is_refused() {
        let large = vec![b'a'; 33 * 1024 * 1024];
        let stored = ZimWriter::new().file(b'C', "Alpha", "text/html", 0, &large);
        let mut file = open(&stored.build()).unwrap();
        let error = content(&mut file, "Alpha").unwrap_err();
        assert_eq!(error.code(), "source_limit_exceeded", "{error}");

        let huge = vec![0; 65 * 1024 * 1024];
        let bomb = ZimWriter::new()
            .file(b'C', "Alpha", "text/html", 0, &huge)
            .compressed(0);
        let mut file = open(&bomb.build()).unwrap();
        for _ in 0..2 {
            assert!(content(&mut file, "Alpha").is_err());
        }
    }

    #[test]
    fn a_file_that_fails_mid_cluster_is_unavailable_and_is_read_again() {
        let good = fixture().build();
        let (_dir, path) = write(&good);
        let mut file = ZimFile::open(&path).unwrap();
        std::fs::write(&path, &good[..info_byte(&good, 1) + 3]).unwrap();
        let entry = |file: &mut ZimFile| file.blob(1, 0);
        assert_eq!(entry(&mut file).unwrap_err().code(), "work_unavailable");
        std::fs::write(&path, &good).unwrap();
        assert_eq!(entry(&mut file).unwrap(), b"<h1>Alpha</h1>");
    }

    #[test]
    fn a_redirect_loop_is_refused() {
        let looped = ZimWriter::new()
            .redirect("A", "A", "B")
            .redirect("B", "B", "A");
        let mut file = open(&looped.build()).unwrap();
        let entry = file.find(b'C', "A").unwrap().unwrap();
        assert_eq!(
            file.resolve(entry).err().unwrap().code(),
            "malformed_source"
        );
    }

    #[test]
    fn identity_changes_with_the_content() {
        let identity = |body: &str| {
            open(&ZimWriter::new().html("Alpha", "Alpha", 0, body).build())
                .unwrap()
                .identity()
                .unwrap()
        };
        assert_eq!(identity("one"), identity("one"));
        assert_ne!(identity("one"), identity("two"));
    }
}
