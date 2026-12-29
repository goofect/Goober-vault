//! Writes small ZIM files (format 6.1) for tests. Fixtures are built here, so no third-party
//! file is committed.

#![allow(dead_code)] // Shared by the reader's unit tests and tests/library.rs.

enum Kind {
    Content {
        mime: String,
        cluster: u32,
        bytes: Vec<u8>,
    },
    Redirect(String),
}

struct Entry {
    namespace: u8,
    path: String,
    title: String,
    kind: Kind,
}

pub struct ZimWriter {
    pub minor: u16,
    entries: Vec<Entry>,
    compressed: Vec<u32>,
}

impl ZimWriter {
    pub fn new() -> Self {
        Self {
            minor: 1,
            entries: Vec::new(),
            compressed: Vec::new(),
        }
    }

    fn push(mut self, namespace: u8, path: &str, title: &str, kind: Kind) -> Self {
        self.entries.push(Entry {
            namespace,
            path: path.into(),
            title: title.into(),
            kind,
        });
        self
    }

    pub fn html(self, path: &str, title: &str, cluster: u32, body: &str) -> Self {
        let kind = Kind::Content {
            mime: "text/html".into(),
            cluster,
            bytes: body.into(),
        };
        self.push(b'C', path, title, kind)
    }

    pub fn file(self, namespace: u8, path: &str, mime: &str, cluster: u32, bytes: &[u8]) -> Self {
        let kind = Kind::Content {
            mime: mime.into(),
            cluster,
            bytes: bytes.to_vec(),
        };
        self.push(namespace, path, "", kind)
    }

    pub fn redirect(self, path: &str, title: &str, target: &str) -> Self {
        self.push(b'C', path, title, Kind::Redirect(target.into()))
    }

    pub fn compressed(mut self, cluster: u32) -> Self {
        self.compressed.push(cluster);
        self
    }

    pub fn build(&self) -> Vec<u8> {
        let mut entries: Vec<&Entry> = self.entries.iter().collect();
        entries.sort_by_key(|entry| (entry.namespace, entry.path.as_bytes()));

        let mut mimes: Vec<&str> = Vec::new();
        let mut clusters: Vec<Vec<&[u8]>> = Vec::new();
        let mut dirents = Vec::new();
        for entry in &entries {
            let (mime, tail) = match &entry.kind {
                Kind::Content {
                    mime,
                    cluster,
                    bytes,
                } => {
                    let index = mimes
                        .iter()
                        .position(|known| known == mime)
                        .unwrap_or_else(|| {
                            mimes.push(mime);
                            mimes.len() - 1
                        });
                    let cluster_index = *cluster as usize;
                    if clusters.len() <= cluster_index {
                        clusters.resize(cluster_index + 1, Vec::new());
                    }
                    clusters[cluster_index].push(bytes);
                    let blob = clusters[cluster_index].len() as u32 - 1;
                    let mut tail = cluster.to_le_bytes().to_vec();
                    tail.extend(blob.to_le_bytes());
                    (index as u16, tail)
                }
                Kind::Redirect(target) => {
                    let index = entries
                        .iter()
                        .position(|other| other.namespace == b'C' && other.path == *target)
                        .map_or(u32::MAX, |index| index as u32);
                    (0xffff, index.to_le_bytes().to_vec())
                }
            };
            let mut dirent = mime.to_le_bytes().to_vec();
            dirent.extend([0, entry.namespace, 0, 0, 0, 0]);
            dirent.extend(tail);
            for text in [&entry.path, &entry.title] {
                dirent.extend(text.as_bytes());
                dirent.push(0);
            }
            dirents.push(dirent);
        }

        let mut out = vec![0; 80];
        for mime in &mimes {
            out.extend(mime.as_bytes());
            out.push(0);
        }
        out.push(0);
        let mut offsets = Vec::new();
        for dirent in &dirents {
            offsets.push(out.len() as u64);
            out.extend(dirent);
        }
        let path_ptr_pos = out.len() as u64;
        for offset in &offsets {
            out.extend(offset.to_le_bytes());
        }
        let cluster_ptr_pos = out.len() as u64;
        out.resize(out.len() + clusters.len() * 8, 0);
        for (index, blobs) in clusters.iter().enumerate() {
            let at = cluster_ptr_pos as usize + index * 8;
            let start = out.len() as u64;
            out[at..at + 8].copy_from_slice(&start.to_le_bytes());
            let mut data = Vec::new();
            let mut offset = (blobs.len() as u32 + 1) * 4;
            data.extend(offset.to_le_bytes());
            for blob in blobs {
                offset += blob.len() as u32;
                data.extend(offset.to_le_bytes());
            }
            for blob in blobs {
                data.extend_from_slice(blob);
            }
            if self.compressed.contains(&(index as u32)) {
                out.push(5);
                out.extend(zstd::encode_all(data.as_slice(), 3).unwrap());
            } else {
                out.push(1);
                out.extend(data);
            }
        }
        let checksum_pos = out.len() as u64;

        out[0..4].copy_from_slice(&72_173_914u32.to_le_bytes());
        out[4..6].copy_from_slice(&6u16.to_le_bytes());
        out[6..8].copy_from_slice(&self.minor.to_le_bytes());
        out[8..24].copy_from_slice(b"notes-test-zim!!");
        out[24..28].copy_from_slice(&(entries.len() as u32).to_le_bytes());
        out[28..32].copy_from_slice(&(clusters.len() as u32).to_le_bytes());
        out[32..40].copy_from_slice(&path_ptr_pos.to_le_bytes());
        out[40..48].copy_from_slice(&u64::MAX.to_le_bytes());
        out[48..56].copy_from_slice(&cluster_ptr_pos.to_le_bytes());
        out[56..64].copy_from_slice(&80u64.to_le_bytes());
        out[64..72].copy_from_slice(&[0xff; 8]);
        out[72..80].copy_from_slice(&checksum_pos.to_le_bytes());
        // A stand-in for the MD5: the reader never verifies it, but it must follow the content.
        let digest = blake3::hash(&out);
        out.extend_from_slice(&digest.as_bytes()[..16]);
        out
    }
}
