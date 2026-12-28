//! The Encyclopedia Library test plan (`docs/encyclopedia-library.md` section 12):
//! ingestion, hostile archives, indexing and resuming, citations, removal and safety.
//! Fixtures use neutral names and live in temporary folders.

#[path = "support/zim.rs"]
mod zim_writer;

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use notes_library::{
    AddWorkRequest, ContextMode, Library, LibraryEvent, Mark, SearchRequest, SourceFormat,
    SuggestRequest, WorkStatus, note_context, parse_ref,
};
use zim_writer::ZimWriter;

const WAIT: Duration = Duration::from_secs(60);

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// A folder work: Markdown and HTML, a redirect, an image, accents and Greek.
fn folder_work(root: &Path) -> PathBuf {
    let work = root.join("Reference One");
    write(
        &work.join("alpha.md"),
        "---\naliases: [First entry, Primary]\ntags: [group-one]\n---\n# Alpha\n\nAlpha is the first entry of the reference. It links to [[Beta]] and [gamma](topics/gamma.md).\n\nAlpha continues with a rare word: quillwort.\n",
    );
    write(
        &work.join("beta.html"),
        r#"<html><head><title>Beta - Reference</title><meta name="keywords" content="group-two"></head>
        <body><h1>Beta</h1><p>Beta is the second entry.</p><p>It mentions <a href="alpha.md">Alpha</a>.</p>
        <img src="images/one.png"><script>alert("no")</script></body></html>"#,
    );
    write(
        &work.join("topics/gamma.md"),
        "# Gamma\n\nGamma is a topic under topics, near [[Alpha]].\n",
    );
    write(
        &work.join("old-alpha.html"),
        r#"<meta http-equiv="refresh" content="0; url=alpha.md">"#,
    );
    write(
        &work.join("elan.md"),
        "# Élan vital\n\nÉlan vital is an entry with accents.\n",
    );
    write(&work.join("greek.md"), "# Ἄλφα\n\nἌλφα is a Greek entry.\n");
    std::fs::create_dir_all(work.join("images")).unwrap();
    std::fs::write(work.join("images/one.png"), b"\x89PNG fixture").unwrap();
    write(&work.join("LICENSE"), "Public domain\n");
    write(&work.join(".hidden/secret.md"), "# Secret\n\nHidden.\n");
    write(&work.join("notes.txt"), "not an article");
    work
}

fn epub(path: &Path, files: &[(&str, &[u8])], deflate: bool) {
    let file = std::fs::File::create(path).unwrap();
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default().compression_method(if deflate {
        zip::CompressionMethod::Deflated
    } else {
        zip::CompressionMethod::Stored
    });
    for (name, bytes) in files {
        zip.start_file(*name, options).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
}

const CONTAINER: &[u8] = br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;

fn package(items: &str, spine: &str) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" xmlns:dc="http://purl.org/dc/elements/1.1/">
        <metadata><dc:title>Reference Two</dc:title><dc:creator>Owner</dc:creator><dc:rights>CC BY 4.0</dc:rights><dc:language>en</dc:language></metadata>
        <manifest>{items}</manifest><spine>{spine}</spine></package>"#
    )
    .into_bytes()
}

fn epub_work(root: &Path) -> PathBuf {
    let path = root.join("reference-two.epub");
    let items = r#"<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
        <item id="a" href="Text/alpha.xhtml" media-type="application/xhtml+xml"/>
        <item id="d" href="Text/delta.xhtml" media-type="application/xhtml+xml"/>
        <item id="img" href="Images/pic.png" media-type="image/png"/>"#;
    epub(
        &path,
        &[
            ("mimetype", b"application/epub+zip"),
            ("META-INF/container.xml", CONTAINER),
            (
                "OEBPS/content.opf",
                &package(items, r#"<itemref idref="a"/><itemref idref="d"/>"#),
            ),
            (
                "OEBPS/nav.xhtml",
                br#"<html><body><nav epub:type="toc"><ol><li><a href="Text/alpha.xhtml">Alpha</a></li><li><a href="Text/delta.xhtml">Delta</a></li><li><a href="Text/delta.xhtml#more">Delta Prime</a></li></ol></nav></body></html>"#,
            ),
            (
                "OEBPS/Text/alpha.xhtml",
                br#"<html><body><h2>Chapter 1</h2><p>Alpha in the second work, about the first entry.</p><a href="delta.xhtml">Delta</a><img src="../Images/pic.png"/></body></html>"#,
            ),
            (
                "OEBPS/Text/delta.xhtml",
                br#"<html><body><h1>Delta</h1><p>Delta is the fourth entry.</p></body></html>"#,
            ),
            ("OEBPS/Images/pic.png", b"\x89PNG epub fixture"),
        ],
        true,
    );
    path
}

fn tree_hashes(root: &Path) -> BTreeMap<PathBuf, String> {
    let mut out = BTreeMap::new();
    if root.is_file() {
        out.insert(
            root.to_path_buf(),
            blake3::hash(&std::fs::read(root).unwrap())
                .to_hex()
                .to_string(),
        );
        return out;
    }
    for entry in walkdir::WalkDir::new(root) {
        let entry = entry.unwrap();
        if entry.file_type().is_file() {
            out.insert(
                entry.path().to_path_buf(),
                blake3::hash(&std::fs::read(entry.path()).unwrap())
                    .to_hex()
                    .to_string(),
            );
        }
    }
    out
}

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    app_data: PathBuf,
    events: Arc<Mutex<Vec<LibraryEvent>>>,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let app_data = root.join("app-data");
        std::fs::create_dir_all(&app_data).unwrap();
        Self {
            _dir: dir,
            root,
            app_data,
            events: Arc::default(),
        }
    }

    fn open(&self) -> Library {
        let events = self.events.clone();
        Library::open(&self.app_data, move |event| {
            events.lock().unwrap().push(event)
        })
        .unwrap()
    }
}

fn add(library: &Library, path: &Path) -> String {
    library
        .add_work(&AddWorkRequest {
            source_path: path.display().to_string(),
            light: false,
            vault_key: None,
        })
        .unwrap()
        .id
}

fn search(library: &Library, query: &str) -> Vec<(String, String)> {
    library
        .search(&SearchRequest {
            query: query.into(),
            ..SearchRequest::default()
        })
        .unwrap()
        .hits
        .into_iter()
        .map(|hit| (hit.work_id, hit.article_id))
        .collect()
}

#[test]
fn a_folder_work_is_indexed_with_titles_aliases_redirects_and_licence() {
    let fixture = Fixture::new();
    let source = folder_work(&fixture.root);
    let before = tree_hashes(&source);
    let library = fixture.open();
    let id = add(&library, &source);
    assert_eq!(id, "reference-one");
    assert!(library.wait_idle(WAIT));

    let work = &library.list(None).unwrap()[0];
    assert_eq!(work.status, WorkStatus::Ready);
    assert_eq!(work.passes_done, 4);
    // Five articles: the redirect is an alias, hidden and non-article files are skipped.
    assert_eq!(work.article_count, 5);
    assert_eq!(work.license.as_deref(), Some("Public domain"));

    assert_eq!(search(&library, "Alpha")[0], (id.clone(), "alpha".into()));
    assert_eq!(search(&library, "first entry")[0].1, "alpha");
    assert_eq!(
        search(&library, "old-alpha")[0].1,
        "alpha",
        "redirect became an alias"
    );
    assert_eq!(search(&library, "Beta")[0].1, "beta");
    assert_eq!(search(&library, "elan vital")[0].1, "elan");
    assert_eq!(search(&library, "ELAN")[0].1, "elan");
    assert_eq!(search(&library, "αλφα")[0].1, "greek");
    assert_eq!(search(&library, "quillwort")[0].1, "alpha");
    assert!(search(&library, "Secret").is_empty());

    let article = library.article(&id, "alpha").unwrap();
    assert_eq!(article.title, "Alpha");
    assert_eq!(article.aliases, ["First entry", "Primary", "old-alpha"]);
    assert_eq!(article.categories, ["group-one"]);
    assert!(article.lead.starts_with("Alpha is the first entry"));
    assert!(
        article
            .html
            .contains(r#"href="ref:reference-one/topics/gamma""#)
    );

    let beta = library.article(&id, "beta").unwrap();
    assert!(!beta.html.contains("script"));
    assert!(
        beta.html
            .contains(r#"src="library-asset://localhost/reference-one/images/one.png""#)
    );
    assert_eq!(
        library.asset(&id, "images/one.png").unwrap(),
        (b"\x89PNG fixture".to_vec(), "image/png")
    );
    assert!(library.asset(&id, "../outside.png").is_err());
    assert!(library.asset(&id, "alpha.md").is_err());

    assert_eq!(tree_hashes(&source), before, "the source was not modified");
}

#[test]
fn an_epub_work_uses_its_table_of_contents_and_metadata() {
    let fixture = Fixture::new();
    let source = epub_work(&fixture.root);
    let before = tree_hashes(&source);
    let library = fixture.open();
    let id = add(&library, &source);
    assert!(library.wait_idle(WAIT));
    let work = &library.list(None).unwrap()[0];
    assert_eq!(work.status, WorkStatus::Ready, "{:?}", work.error);
    assert_eq!(work.name, "Reference Two");
    assert_eq!(work.article_count, 2);
    assert_eq!(work.license.as_deref(), Some("CC BY 4.0"));
    assert_eq!(work.attribution.as_deref(), Some("Owner"));

    // The table of contents names "Chapter 1" as Alpha.
    assert_eq!(
        search(&library, "alpha")[0],
        (id.clone(), "Text/alpha".into())
    );
    assert_eq!(search(&library, "chapter 1")[0].1, "Text/alpha");
    assert_eq!(search(&library, "delta prime")[0].1, "Text/delta");
    let alpha = library.article(&id, "Text/alpha").unwrap();
    assert!(
        alpha
            .html
            .contains(r#"href="ref:reference-two/Text/delta""#)
    );
    assert!(
        alpha
            .html
            .contains("library-asset://localhost/reference-two/OEBPS/Images/pic.png")
    );
    assert_eq!(
        library.asset(&id, "OEBPS/Images/pic.png").unwrap().0,
        b"\x89PNG epub fixture"
    );
    assert_eq!(tree_hashes(&source), before);
}

#[test]
fn hostile_archives_are_refused_or_neutralized() {
    let fixture = Fixture::new();
    let library = fixture.open();

    // Not an archive at all.
    let fake = fixture.root.join("fake.epub");
    std::fs::write(&fake, "not a zip").unwrap();
    let error = library.inspect(&fake).unwrap_err();
    assert_eq!(error.code(), "malformed_source");

    // A decompression bomb: one entry declares far more than the ratio allows.
    let bomb = fixture.root.join("bomb.epub");
    let zeros = vec![0u8; 4 * 1024 * 1024];
    epub(
        &bomb,
        &[
            ("META-INF/container.xml", CONTAINER),
            ("OEBPS/zeros.xhtml", &zeros),
        ],
        true,
    );
    assert_eq!(
        library.inspect(&bomb).unwrap_err().code(),
        "source_limit_exceeded"
    );

    // Path traversal in the spine, script and remote references in a document.
    let items = r#"<item id="evil" href="../../../evil.xhtml" media-type="application/xhtml+xml"/>
        <item id="ok" href="ok.xhtml" media-type="application/xhtml+xml"/>"#;
    let traversal = fixture.root.join("traversal.epub");
    epub(
        &traversal,
        &[
            ("META-INF/container.xml", CONTAINER),
            (
                "OEBPS/content.opf",
                &package(items, r#"<itemref idref="evil"/><itemref idref="ok"/>"#),
            ),
            ("../../../evil.xhtml", b"<h1>Evil</h1>"),
            (
                "OEBPS/ok.xhtml",
                br#"<h1>Safe</h1><p onmouseover="x()">Safe text.</p><script>steal()</script><img src="https://example.org/t.png"><iframe src="https://example.org"></iframe>"#,
            ),
        ],
        false,
    );
    let id = add(&library, &traversal);
    assert!(library.wait_idle(WAIT));
    let work = library
        .list(None)
        .unwrap()
        .into_iter()
        .find(|w| w.id == id)
        .unwrap();
    assert_eq!(work.status, WorkStatus::Ready);
    assert_eq!(work.article_count, 1, "the escaping entry was never read");
    let article = library.article(&id, "ok").unwrap();
    for forbidden in ["script", "steal", "onmouseover", "example.org", "iframe"] {
        assert!(!article.html.contains(forbidden), "{forbidden}");
    }

    // A malformed package document fails the work without crashing the library.
    let broken = fixture.root.join("broken.epub");
    epub(
        &broken,
        &[("META-INF/container.xml", b"<container><rootfiles>")],
        false,
    );
    assert!(library.inspect(&broken).is_err());
}

/// Pauses a work from inside the event stream, the way a person could at any moment.
fn pausing_library(
    fixture: &Fixture,
    when: impl Fn(&LibraryEvent) -> bool + Send + Sync + 'static,
) -> Arc<Library> {
    let cell: Arc<OnceLock<Weak<Library>>> = Arc::default();
    let events = fixture.events.clone();
    let sink_cell = cell.clone();
    let library = Arc::new(
        Library::open(&fixture.app_data, move |event: LibraryEvent| {
            if when(&event)
                && let Some(library) = sink_cell.get().and_then(Weak::upgrade)
                && let LibraryEvent::Progress { work_id, .. } = &event
            {
                library.pause(work_id).unwrap();
            }
            events.lock().unwrap().push(event);
        })
        .unwrap(),
    );
    cell.set(Arc::downgrade(&library)).unwrap();
    library
}

#[test]
fn titles_are_searchable_before_the_later_passes_finish() {
    let fixture = Fixture::new();
    let source = folder_work(&fixture.root);
    let library = pausing_library(
        &fixture,
        |event| matches!(event, LibraryEvent::Progress { pass: 1, done, total, .. } if done == total),
    );
    let id = add(&library, &source);
    assert!(library.wait_idle(WAIT));
    let work = &library.list(None).unwrap()[0];
    assert_eq!(work.status, WorkStatus::Paused);
    assert_eq!(work.passes_done, 1);
    // Title and alias search work; the full text is not indexed yet.
    assert_eq!(search(&library, "Alpha")[0].1, "alpha");
    assert_eq!(search(&library, "primary")[0].1, "alpha");
    assert!(search(&library, "quillwort").is_empty());

    library.resume(&id).unwrap();
    assert!(library.wait_idle(WAIT));
    assert_eq!(library.list(None).unwrap()[0].status, WorkStatus::Ready);
    assert_eq!(search(&library, "quillwort")[0].1, "alpha");
}

#[test]
fn an_interrupted_index_resumes_where_it_stopped() {
    let fixture = Fixture::new();
    let source = fixture.root.join("Many");
    for n in 0..300 {
        write(
            &source.join(format!("entry-{n:03}.md")),
            &format!("# Entry {n}\n\nEntry {n} is item number {n}.\n"),
        );
    }
    {
        // Stops after the first batch of pass 1, then the app quits.
        let library = pausing_library(&fixture, |event| {
            matches!(event, LibraryEvent::Progress { pass: 1, .. })
        });
        add(&library, &source);
        assert!(library.wait_idle(WAIT));
        let work = &library.list(None).unwrap()[0];
        assert_eq!(work.status, WorkStatus::Paused);
        assert!(work.article_count > 0 && work.article_count < 300);
    }
    fixture.events.lock().unwrap().clear();
    let library = fixture.open();
    library.resume("many").unwrap();
    assert!(library.wait_idle(WAIT));
    let work = &library.list(None).unwrap()[0];
    assert_eq!(work.status, WorkStatus::Ready);
    assert_eq!(work.article_count, 300);
    // Pass 1 after resuming read only the entries the first run had not stored.
    let resumed_total = fixture
        .events
        .lock()
        .unwrap()
        .iter()
        .find_map(|event| match event {
            LibraryEvent::Progress { pass: 1, total, .. } => Some(*total),
            _ => None,
        })
        .unwrap();
    assert!(resumed_total < 300, "{resumed_total}");
    assert_eq!(search(&library, "entry 299")[0].1, "entry-299");
}

#[test]
fn changed_sources_are_indexed_again_and_versions_rebuild() {
    let fixture = Fixture::new();
    let source = folder_work(&fixture.root);
    let library = fixture.open();
    let id = add(&library, &source);
    assert!(library.wait_idle(WAIT));

    write(
        &source.join("beta.html"),
        "<h1>Beta</h1><p>Beta now mentions zircon.</p>",
    );
    write(&source.join("delta.md"), "# Delta\n\nA new entry.\n");
    std::fs::remove_file(source.join("greek.md")).unwrap();
    fixture.events.lock().unwrap().clear();
    library.resume(&id).unwrap();
    assert!(library.wait_idle(WAIT));
    let pass_one_total = fixture
        .events
        .lock()
        .unwrap()
        .iter()
        .find_map(|event| match event {
            LibraryEvent::Progress { pass: 1, total, .. } => Some(*total),
            _ => None,
        });
    assert_eq!(pass_one_total, Some(2), "only the changed and new entries");
    assert_eq!(library.list(None).unwrap()[0].article_count, 5);
    assert_eq!(search(&library, "zircon")[0].1, "beta");
    assert_eq!(search(&library, "Delta")[0].1, "delta");
    assert!(search(&library, "αλφα").is_empty());
    // Links resolve again after the change.
    let graph = library
        .suggest(&SuggestRequest {
            revision: 1,
            vault_key: None,
            note_key: None,
            context: notes_library::SuggestContext {
                title: "Gamma".into(),
                ..Default::default()
            },
            limit: None,
        })
        .unwrap();
    assert!(graph.groups.iter().any(|group| group.title == "Alpha"));

    // An index written by another version is rebuilt from the source.
    let index = library.root().join(&id).join("index.sqlite");
    drop(library);
    let connection = rusqlite::Connection::open(&index).unwrap();
    connection
        .execute(
            "UPDATE index_meta SET value = '0' WHERE key = 'index_version'",
            [],
        )
        .unwrap();
    drop(connection);
    let library = fixture.open();
    library.resume(&id).unwrap();
    assert!(library.wait_idle(WAIT));
    assert_eq!(library.list(None).unwrap()[0].article_count, 5);
    assert_eq!(search(&library, "zircon")[0].1, "beta");
}

#[test]
fn the_lighter_mode_keeps_titles_and_leads_only() {
    let fixture = Fixture::new();
    let source = folder_work(&fixture.root);
    let library = fixture.open();
    let estimate = library.inspect(&source).unwrap();
    assert_eq!(estimate.entries, 6);
    assert!(estimate.estimated_light_bytes < estimate.estimated_index_bytes);
    library.set_disk_budget(Some(1)).unwrap();
    assert!(library.inspect(&source).unwrap().over_budget);

    let work = library
        .add_work(&AddWorkRequest {
            source_path: source.display().to_string(),
            light: true,
            vault_key: None,
        })
        .unwrap();
    assert!(library.wait_idle(WAIT));
    assert!(library.list(None).unwrap()[0].light);
    assert_eq!(search(&library, "first entry")[0].1, "alpha");
    assert!(
        search(&library, "quillwort").is_empty(),
        "body text is not indexed"
    );

    library.set_light(&work.id, false).unwrap();
    assert!(library.wait_idle(WAIT));
    assert_eq!(search(&library, "quillwort")[0].1, "alpha");
}

#[test]
fn citations_round_trip_and_show_unresolved_once_the_work_is_removed() {
    let fixture = Fixture::new();
    let source = folder_work(&fixture.root);
    let before = tree_hashes(&source);
    let vault = fixture.root.join("vault");
    write(&vault.join("note.md"), "# Note\n");
    let vault_before = tree_hashes(&vault);
    let library = fixture.open();
    let id = add(&library, &source);
    assert!(library.wait_idle(WAIT));

    let citation = library.citation(&id, "topics/gamma").unwrap();
    assert_eq!(
        citation,
        "[Gamma, Reference One](ref:reference-one/topics/gamma)"
    );
    let href = citation.rsplit_once('(').unwrap().1.trim_end_matches(')');
    let target = parse_ref(href).unwrap();
    assert_eq!(target.article_id, "topics/gamma");
    let preview = library.preview(href).unwrap().unwrap();
    assert_eq!(preview.title, "Gamma");
    // A citation by title still resolves when the ID is not an article ID.
    assert_eq!(
        library
            .preview("ref:reference-one/Beta")
            .unwrap()
            .unwrap()
            .article_id,
        "beta"
    );
    let excerpt = library.excerpt(&id, "alpha").unwrap();
    assert!(excerpt.starts_with("> Alpha is the first entry"));
    assert!(excerpt.contains("License: Public domain."));

    library.remove_work(&id).unwrap();
    assert!(
        !library.root().join(&id).exists(),
        "the index folder is gone"
    );
    assert!(
        library.preview(href).unwrap().is_none(),
        "unresolved, not an error"
    );
    assert!(library.list(None).unwrap().is_empty());
    assert_eq!(tree_hashes(&source), before, "the source is untouched");
    assert_eq!(
        tree_hashes(&vault),
        vault_before,
        "the library never writes the vault"
    );
    assert!(library.check_outside(&vault).is_ok());
    assert!(library.check_outside(&fixture.root).is_err());
}

#[test]
fn suggestions_follow_context_marks_priorities_and_group_across_works() {
    let fixture = Fixture::new();
    let one = folder_work(&fixture.root);
    let two = epub_work(&fixture.root);
    let library = fixture.open();
    let first = add(&library, &one);
    let second = add(&library, &two);
    assert!(library.wait_idle(WAIT));

    let note = "# Alpha\n\nSome notes about the first entry and [[Beta]].\n\n## Gamma\n\nText about the topic.\n";
    let request = |line: u32, note_key: Option<&str>| SuggestRequest {
        revision: line as u64,
        vault_key: Some("vault-a".into()),
        note_key: note_key.map(str::to_string),
        context: note_context(
            "Alpha.md",
            note,
            ContextMode::FollowCursor,
            Some(line),
            None,
        ),
        limit: None,
    };

    let suggestions = library.suggest(&request(3, None)).unwrap();
    assert_eq!(suggestions.revision, 3);
    let top = &suggestions.groups[0];
    assert_eq!(top.title, "Alpha");
    // One group, both works.
    let works: Vec<&str> = top.variants.iter().map(|v| v.work_id.as_str()).collect();
    assert_eq!(works.len(), 2);
    assert!(works.contains(&first.as_str()) && works.contains(&second.as_str()));
    assert!(
        top.reasons
            .contains(&notes_library::MatchReason::TitleMatch)
    );

    // Following the cursor into the Gamma section brings Gamma up.
    let gamma = library.suggest(&request(7, None)).unwrap();
    let position = |suggestions: &notes_library::Suggestions, title: &str| {
        suggestions
            .groups
            .iter()
            .position(|group| group.title == title)
    };
    assert!(position(&gamma, "Gamma").unwrap() <= 1);

    // Priority decides which work's variant comes first.
    library.set_priority(&second, 5).unwrap();
    let top = &library.suggest(&request(3, None)).unwrap().groups[0];
    assert_eq!(top.variants[0].work_id, second);

    // Dismissing hides an article for that note only; pinning puts one first.
    library
        .mark("vault-a", "note-1", &first, "alpha", Some(Mark::Dismiss))
        .unwrap();
    library
        .mark("vault-a", "note-1", &first, "elan", Some(Mark::Pin))
        .unwrap();
    let marked = library.suggest(&request(3, Some("note-1"))).unwrap();
    assert_eq!(marked.groups[0].title, "Élan vital");
    assert!(marked.groups[0].pinned);
    let alpha = marked
        .groups
        .iter()
        .find(|group| group.title == "Alpha")
        .unwrap();
    assert!(
        alpha
            .variants
            .iter()
            .all(|variant| variant.work_id != first)
    );
    let other_note = library.suggest(&request(3, Some("note-2"))).unwrap();
    assert_eq!(other_note.groups[0].title, "Alpha");

    // A work disabled for the vault is left out there and stays on elsewhere.
    library.set_enabled("vault-a", &second, false).unwrap();
    let alone = library.suggest(&request(3, None)).unwrap();
    assert!(alone.groups.iter().all(|group| {
        group
            .variants
            .iter()
            .all(|variant| variant.work_id == first)
    }));
    let listed = library.list(Some("vault-a")).unwrap();
    assert!(
        !listed
            .iter()
            .find(|work| work.id == second)
            .unwrap()
            .enabled
    );
    assert!(
        library
            .list(Some("vault-b"))
            .unwrap()
            .iter()
            .all(|work| work.enabled)
    );
}

#[test]
fn unsupported_sources_say_what_is_supported() {
    let fixture = Fixture::new();
    let library = fixture.open();
    for (name, code) in [
        ("archive.zim", "malformed_source"),
        ("paper.pdf", "unsupported_source"),
        ("notes.txt", "unsupported_source"),
    ] {
        let path = fixture.root.join(name);
        std::fs::write(&path, "x").unwrap();
        assert_eq!(library.inspect(&path).unwrap_err().code(), code, "{name}");
    }
    let missing = fixture.root.join("missing");
    assert!(library.inspect(&missing).is_err());
    let source = folder_work(&fixture.root);
    let id = add(&library, &source);
    let again = library
        .add_work(&AddWorkRequest {
            source_path: source.display().to_string(),
            light: false,
            vault_key: None,
        })
        .unwrap_err();
    assert_eq!(again.code(), "work_already_added");
    assert!(again.to_string().contains(&id));
}

fn zim_fixture() -> ZimWriter {
    ZimWriter::new()
        .file(b'M', "Title", "text/plain", 0, b"Reference Three")
        .file(b'M', "Creator", "text/plain", 0, b"Owner")
        .file(b'M', "License", "text/plain", 0, b"CC BY 4.0")
        .html(
            "Alpha",
            "Alpha",
            1,
            r#"<h1>Alpha</h1><p>Alpha leads to <a href="./Delta">Delta</a>.</p>
            <img src="./_assets_/pic.png"><script>alert(1)</script>"#,
        )
        .redirect("Delta_prime", "Delta prime", "Delta")
        .file(
            b'C',
            "_assets_/pic.png",
            "image/png",
            0,
            b"\x89PNG zim fixture",
        )
        .compressed(1)
}

fn zim_work(root: &Path, writer: ZimWriter) -> PathBuf {
    let path = root.join("three.zim");
    std::fs::write(&path, writer.build()).unwrap();
    path
}

fn zim_delta() -> ZimWriter {
    zim_fixture().html(
        "Delta",
        "Delta",
        1,
        "<h1>Delta</h1><p>Delta follows Alpha.</p>",
    )
}

#[test]
fn a_zim_work_is_read_in_place() {
    let fixture = Fixture::new();
    let source = zim_work(&fixture.root, zim_delta());
    let before = tree_hashes(&source);
    let library = fixture.open();
    let id = add(&library, &source);
    assert!(library.wait_idle(WAIT));
    let work = &library.list(None).unwrap()[0];
    assert_eq!(work.status, WorkStatus::Ready, "{:?}", work.error);
    assert_eq!(work.format, SourceFormat::Zim);
    assert_eq!(work.name, "Reference Three");
    assert_eq!(work.license.as_deref(), Some("CC BY 4.0"));
    assert_eq!(work.attribution.as_deref(), Some("Owner"));
    assert_eq!((work.article_count, work.skipped_entries), (2, 0));
    assert_eq!(search(&library, "delta prime")[0].1, "Delta");
    let alpha = library.article(&id, "Alpha").unwrap();
    assert!(alpha.html.contains(r#"href="ref:reference-three/Delta""#));
    assert!(
        alpha
            .html
            .contains("library-asset://localhost/reference-three/_assets_/pic.png")
    );
    assert!(!alpha.html.contains("script"));
    assert_eq!(
        library.asset(&id, "_assets_/pic.png").unwrap().0,
        b"\x89PNG zim fixture"
    );
    assert_eq!(tree_hashes(&source), before);
}

#[test]
fn a_replaced_zim_is_indexed_again() {
    let fixture = Fixture::new();
    let source = zim_work(&fixture.root, zim_delta());
    let library = fixture.open();
    let id = add(&library, &source);
    assert!(library.wait_idle(WAIT));
    zim_work(&fixture.root, zim_fixture());
    library.resume(&id).unwrap();
    assert!(library.wait_idle(WAIT));
    assert_eq!(library.list(None).unwrap()[0].article_count, 1);
    assert!(search(&library, "delta").iter().all(|hit| hit.1 != "Delta"));
}

#[test]
fn a_missing_zim_is_unavailable_and_keeps_its_index() {
    let fixture = Fixture::new();
    let source = zim_work(&fixture.root, zim_delta());
    let library = fixture.open();
    let id = add(&library, &source);
    assert!(library.wait_idle(WAIT));
    std::fs::remove_file(&source).unwrap();
    let error = library.article(&id, "Alpha").unwrap_err();
    assert_eq!(error.code(), "work_unavailable");
    assert_eq!(search(&library, "alpha")[0].1, "Alpha");
}

#[test]
fn zim_redirect_links_open_their_target() {
    let fixture = Fixture::new();
    let writer = ZimWriter::new()
        .html("11", "11", 0, "eleven")
        .html("Events", "Events", 0, "events")
        .html("Q:_Are_We", "Q: Are We", 0, "q")
        .html("Start", "Start", 0, r#"<a href="./Q:_Are_We">q</a>"#)
        .redirect("9/11", "9/11", "Events")
        .redirect("Alpha/Beta", "Another name", "Events");
    let source = zim_work(&fixture.root, writer);
    let library = fixture.open();
    let id = add(&library, &source);
    assert!(library.wait_idle(WAIT));
    assert_eq!(library.list(None).unwrap()[0].skipped_entries, 0);
    for path in ["9/11", "Alpha/Beta"] {
        assert_eq!(library.article(&id, path).unwrap().article_id, "Events");
    }
    let link = notes_library::sanitize::ref_href(&id, "Q:_Are_We");
    assert!(library.article(&id, "Start").unwrap().html.contains(&link));
    assert_eq!(
        library.article(&id, "Q:_Are_We").unwrap().title,
        "Q: Are We"
    );
}

#[test]
fn a_redirect_names_one_article_even_when_ids_fold_alike() {
    let fixture = Fixture::new();
    let writer = ZimWriter::new()
        .html("Sat", "Sat", 0, "day")
        .html("SAT", "SAT", 0, "test")
        .redirect("Exam", "Exam", "SAT");
    let source = zim_work(&fixture.root, writer);
    let library = fixture.open();
    add(&library, &source);
    assert!(library.wait_idle(WAIT));
    let hits: Vec<String> = search(&library, "exam")
        .into_iter()
        .map(|hit| hit.1)
        .collect();
    assert_eq!(hits, ["SAT"]);
}
