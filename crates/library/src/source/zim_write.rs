//! Store layer: writing a small ZIM file (format 6.1) from pages held in memory.

use md5::{Digest, Md5};

/// Clusters stay under the size at which the reader checks a compression ratio, so what is
/// written here is never refused for it.
const CLUSTER_BYTES: usize = 1024 * 1024;
const RAW_CLUSTER_BYTES: usize = 16 * 1024 * 1024;
const HEADER_LEN: usize = 80;
const HTML: u16 = 0;
const PLAIN: u16 = 1;
const PNG: u16 = 2;
const REDIRECT: u16 = 0xffff;

pub(crate) struct Page {
    /// Unique, and in order: the pages are written as given.
    pub path: String,
    pub title: String,
    pub html: String,
}

/// A picture the pages show: PNG bytes, stored as they are.
pub(crate) struct Image {
    pub path: String,
    pub png: Vec<u8>,
}

struct Item<'a> {
    namespace: u8,
    path: &'a str,
    title: &'a str,
    /// `None` is the main page, a redirect to the first page.
    content: Option<(u16, &'a [u8])>,
}

/// A whole ZIM file holding `pages`, the first of which is the main page, and the `images`
/// they show. `metadata` is `(name, value)`, sorted by name.
pub(crate) fn write(
    pages: &[Page],
    images: &[Image],
    metadata: &[(&str, &str)],
) -> std::io::Result<Vec<u8>> {
    // Entries are sorted by namespace and then path: pages and images (C), metadata (M),
    // main page (W).
    let mut content: Vec<Item> = pages
        .iter()
        .map(|page| Item {
            namespace: b'C',
            path: &page.path,
            title: &page.title,
            content: Some((HTML, page.html.as_bytes())),
        })
        .chain(images.iter().map(|image| Item {
            namespace: b'C',
            path: &image.path,
            title: "",
            content: Some((PNG, &image.png)),
        }))
        .collect();
    content.sort_by(|a, b| a.path.cmp(b.path));
    let main = content
        .iter()
        .position(|item| item.path == pages[0].path)
        .expect("the main page is among the entries") as u32;
    let items: Vec<Item> = content
        .into_iter()
        .chain(metadata.iter().map(|&(name, value)| Item {
            namespace: b'M',
            path: name,
            title: "",
            content: Some((PLAIN, value.as_bytes())),
        }))
        .chain([Item {
            namespace: b'W',
            path: "mainPage",
            title: "",
            content: None,
        }])
        .collect();

    // Text is compressed in clusters of about 1 MiB; pictures are PNG already, so they are
    // stored as they are, in clusters of their own.
    let mut clusters: Vec<(bool, Vec<&[u8]>)> = Vec::new();
    let mut open: [Option<(usize, usize)>; 2] = [None, None];
    let mut dirents = Vec::new();
    for item in &items {
        let mut dirent = item
            .content
            .map_or(REDIRECT, |(mime, _)| mime)
            .to_le_bytes()
            .to_vec();
        dirent.extend([0, item.namespace, 0, 0, 0, 0]);
        match item.content {
            Some((mime, bytes)) => {
                let raw = mime == PNG;
                let limit = if raw {
                    RAW_CLUSTER_BYTES
                } else {
                    CLUSTER_BYTES
                };
                let slot = &mut open[usize::from(raw)];
                let (at, size) = match *slot {
                    Some((at, size)) if size + bytes.len() <= limit => (at, size),
                    _ => {
                        clusters.push((raw, Vec::new()));
                        (clusters.len() - 1, 0)
                    }
                };
                *slot = Some((at, size + bytes.len()));
                let cluster = &mut clusters[at].1;
                cluster.push(bytes);
                dirent.extend((at as u32).to_le_bytes());
                dirent.extend((cluster.len() as u32 - 1).to_le_bytes());
            }
            None => dirent.extend(main.to_le_bytes()),
        }
        for text in [item.path, item.title] {
            dirent.extend(text.as_bytes());
            dirent.push(0);
        }
        dirents.push(dirent);
    }

    let mut out = vec![0; HEADER_LEN];
    out.extend(b"text/html\0text/plain\0image/png\0\0");
    let mut offsets = Vec::new();
    for dirent in &dirents {
        offsets.push(out.len() as u64);
        out.extend(dirent);
    }
    let path_list = out.len() as u64;
    for offset in &offsets {
        out.extend(offset.to_le_bytes());
    }
    let title_list = out.len() as u64;
    let mut by_title: Vec<u32> = (0..items.len() as u32).collect();
    by_title.sort_by_key(|&index| {
        let item = &items[index as usize];
        let title = if item.title.is_empty() {
            item.path
        } else {
            item.title
        };
        (item.namespace, title)
    });
    for index in by_title {
        out.extend(index.to_le_bytes());
    }
    let cluster_list = out.len() as u64;
    out.resize(out.len() + clusters.len() * 8, 0);
    for (number, (raw, blobs)) in clusters.iter().enumerate() {
        let at = cluster_list as usize + number * 8;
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
            data.extend(*blob);
        }
        // 1 is none, 5 is zstd.
        if *raw {
            out.push(1);
            out.extend(data);
        } else {
            out.push(5);
            out.extend(zstd::encode_all(data.as_slice(), 9)?);
        }
    }
    let checksum_pos = out.len() as u64;

    // The uuid only has to differ between files: it comes from the content.
    let uuid = blake3::hash(&out[HEADER_LEN..]);
    out[0..4].copy_from_slice(&72_173_914u32.to_le_bytes());
    out[4..6].copy_from_slice(&6u16.to_le_bytes());
    out[6..8].copy_from_slice(&1u16.to_le_bytes());
    out[8..24].copy_from_slice(&uuid.as_bytes()[..16]);
    out[24..28].copy_from_slice(&(items.len() as u32).to_le_bytes());
    out[28..32].copy_from_slice(&(clusters.len() as u32).to_le_bytes());
    out[32..40].copy_from_slice(&path_list.to_le_bytes());
    out[40..48].copy_from_slice(&title_list.to_le_bytes());
    out[48..56].copy_from_slice(&cluster_list.to_le_bytes());
    out[56..64].copy_from_slice(&(HEADER_LEN as u64).to_le_bytes());
    out[64..68].copy_from_slice(&(items.len() as u32 - 1).to_le_bytes());
    out[68..72].copy_from_slice(&[0xff; 4]);
    out[72..80].copy_from_slice(&checksum_pos.to_le_bytes());
    let checksum = Md5::digest(&out);
    out.extend_from_slice(&checksum);
    Ok(out)
}
