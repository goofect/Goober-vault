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

#[cfg(unix)]
fn link(f: &Fixture, outside: &Path, at: &str) {
    std::os::unix::fs::symlink(outside, f.vault_dir.path().join(at)).unwrap();
}

#[cfg(unix)]
#[test]
fn a_rename_into_a_linked_folder_is_refused_and_changes_nothing() {
    let mut f = Fixture::new(&[
        ("Alpha.md", "alpha"),
        ("Group/Item.md", "item"),
        ("Uses.md", "[[Alpha]] [[Item]] [[Group/Item]]"),
    ]);
    let outside = tempfile::tempdir().unwrap();
    link(&f, outside.path(), "Linked");

    for (from, to) in [
        ("Alpha.md", "Linked/Alpha.md"),
        ("Alpha.md", "Linked/Deeper/Entry.md"),
        ("Group", "Linked/Group"),
    ] {
        let result = f.rename(from, to);
        assert!(
            matches!(result, Err(Error::InvalidPath(_))),
            "{from} -> {to}: {result:?}"
        );
        assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0, "{to}");
    }
    assert_eq!(f.read("Alpha.md"), "alpha");
    assert_eq!(f.read("Group/Item.md"), "item");
    assert_eq!(f.read("Uses.md"), "[[Alpha]] [[Item]] [[Group/Item]]");
    assert!(!f.journal().exists());
}

#[cfg(unix)]
#[test]
fn a_rename_out_of_a_folder_that_became_a_link_is_refused() {
    let f = Fixture::new(&[("Group/Alpha.md", "alpha")]);
    let v = f.vault();
    let outside = tempfile::tempdir().unwrap();
    let moved = outside.path().join("Group");
    fs::rename(f.vault_dir.path().join("Group"), &moved).unwrap();
    link(&f, &moved, "Group");

    // `v` was scanned while `Group` was still a folder.
    let result = rename(
        &v,
        &f.index.reader().unwrap(),
        &f.journal(),
        "Group/Alpha.md",
        "Alpha.md",
    );
    assert!(matches!(result, Err(Error::InvalidPath(_))), "{result:?}");
    assert_eq!(fs::read_to_string(moved.join("Alpha.md")).unwrap(), "alpha");
    assert!(!f.vault_dir.path().join("Alpha.md").exists());
}

#[cfg(unix)]
#[test]
fn undo_is_refused_when_the_old_folder_became_a_link() {
    for (from, to, moved_file) in [
        ("Group/Alpha.md", "Alpha.md", "Alpha.md"),
        ("Group/Inner", "Inner", "Inner/Alpha.md"),
    ] {
        let file = if from.ends_with(".md") {
            from.to_string()
        } else {
            format!("{from}/Alpha.md")
        };
        let mut f = Fixture::new(&[(&file, "alpha"), ("Uses.md", &format!("[[{file}]]"))]);
        f.rename(from, to).unwrap();
        let rewritten = f.read("Uses.md");
        let outside = tempfile::tempdir().unwrap();
        fs::remove_dir(f.vault_dir.path().join("Group")).unwrap();
        link(&f, outside.path(), "Group");

        let result = undo_last_rename(f.vault_dir.path(), &f.journal());
        assert!(
            matches!(result, Err(Error::InvalidPath(_))),
            "{from}: {result:?}"
        );
        assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0, "{from}");
        assert_eq!(f.read(moved_file), "alpha");
        assert_eq!(f.read("Uses.md"), rewritten);

        // With a real folder back, the same rename can still be undone.
        fs::remove_file(f.vault_dir.path().join("Group")).unwrap();
        undo_last_rename(f.vault_dir.path(), &f.journal()).unwrap();
        finish(&f.journal());
        assert_eq!(f.read(&file), "alpha");
    }
}

#[cfg(unix)]
#[test]
fn undo_is_refused_when_what_moved_is_now_behind_a_link() {
    let mut f = Fixture::new(&[("Alpha.md", "alpha"), ("Uses.md", "[[Alpha]]")]);
    f.rename("Alpha.md", "Group/Entry.md").unwrap();
    let outside = tempfile::tempdir().unwrap();
    let moved = outside.path().join("Group");
    fs::rename(f.vault_dir.path().join("Group"), &moved).unwrap();
    link(&f, &moved, "Group");

    let result = undo_last_rename(f.vault_dir.path(), &f.journal());
    assert!(matches!(result, Err(Error::InvalidPath(_))), "{result:?}");
    assert_eq!(fs::read_to_string(moved.join("Entry.md")).unwrap(), "alpha");
    assert!(!f.vault_dir.path().join("Alpha.md").exists());
    assert_eq!(f.read("Uses.md"), "[[Entry]]");
}

#[cfg(unix)]
#[test]
fn finishing_or_undoing_a_rename_never_rewrites_through_a_linked_folder() {
    let mut f = Fixture::new(&[("Alpha.md", ""), ("Group/Uses.md", "[[Alpha]]")]);
    let v = f.vault();
    f.index.sync(&v).unwrap();
    let j = plan(&v, &f.index.reader().unwrap(), "Alpha.md", "Entry.md").unwrap();
    journal_write(&f.journal(), PENDING, &j).unwrap();
    do_move(v.root(), "Alpha.md", "Entry.md").unwrap();
    // Before the next open, the linking note's folder moves out and is linked back.
    let outside = tempfile::tempdir().unwrap();
    let moved = outside.path().join("Group");
    fs::rename(f.vault_dir.path().join("Group"), &moved).unwrap();
    link(&f, &moved, "Group");
    let uses = moved.join("Uses.md");

    let r = recover(v.root(), &f.journal()).unwrap();
    assert_eq!(r.skipped, ["Group/Uses.md"]);
    assert_eq!(fs::read_to_string(&uses).unwrap(), "[[Alpha]]");

    fs::write(&uses, "[[Entry]]").unwrap();
    finish(&f.journal());
    let r = undo_last_rename(v.root(), &f.journal()).unwrap();
    finish(&f.journal());
    assert_eq!(r.skipped, ["Group/Uses.md"]);
    assert_eq!(fs::read_to_string(&uses).unwrap(), "[[Entry]]");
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
fn a_rename_journal_that_cannot_be_saved_leaves_no_file_behind() {
    let mut f = Fixture::new(&[("Entry.md", "")]);
    // A folder where the journal belongs, so it cannot be put in place.
    let taken = f.journal().join(PENDING);
    fs::create_dir_all(&taken).unwrap();
    assert!(f.rename("Entry.md", "Alpha.md").is_err());
    let left: Vec<_> = fs::read_dir(f.journal())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(left, [taken]);
    assert!(f.vault_dir.path().join("Entry.md").exists());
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
    finish(&f.journal());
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

#[cfg(unix)]
#[test]
fn trash_refuses_a_linked_trash_folder_and_deletes_nothing() {
    let f = Fixture::new(&[("Alpha.md", "alpha"), ("Group/Item.md", "item")]);
    let outside = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), f.vault_dir.path().join(".trash")).unwrap();
    let v = f.vault();

    for path in ["Alpha.md", "Group"] {
        let result = trash(&v, path, |_| false);
        assert!(
            matches!(result, Err(Error::InvalidPath(_))),
            "{path}: {result:?}"
        );
    }
    assert_eq!(f.read("Alpha.md"), "alpha");
    assert_eq!(f.read("Group/Item.md"), "item");
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
    fs::write(outside.path().join("Other.md"), "other").unwrap();
    assert!(trash_list(f.vault_dir.path()).is_err());
    assert!(restore(f.vault_dir.path(), "Other.md", |_| false).is_err());
    assert!(outside.path().join("Other.md").exists());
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

/// Deletes `path` and returns its name in the trash.
fn throw(f: &Fixture, path: &str) -> String {
    let to = trash(&f.vault(), path, |_| false).unwrap();
    to.strip_prefix(".trash/").unwrap().to_string()
}

#[test]
fn restore_puts_things_back_where_they_were() {
    let f = Fixture::new(&[
        ("Group/Inner/Alpha.md", "a \r\nb"),
        ("Group/Inner/part.png", "p"),
        ("Bravo.md", "bravo"),
    ]);
    let root = f.vault_dir.path();
    let alpha = throw(&f, "Group/Inner/Alpha.md");
    let bravo = throw(&f, "Bravo.md");
    let group = throw(&f, "Group");

    let list = trash_list(root).unwrap();
    let mut places: Vec<_> = list
        .iter()
        .map(|entry| (entry.name.as_str(), entry.kind, entry.from.as_deref()))
        .collect();
    places.sort_by_key(|place| place.0);
    assert_eq!(
        places,
        [
            ("Alpha.md", EntryKind::Note, Some("Group/Inner/Alpha.md")),
            ("Bravo.md", EntryKind::Note, Some("Bravo.md")),
            ("Group", EntryKind::Folder, Some("Group")),
        ]
    );
    assert!(
        list.windows(2)
            .all(|two| two[0].trashed_ms >= two[1].trashed_ms)
    );

    // Its folder is in the trash too, so it is made again.
    assert_eq!(
        restore(root, &alpha, |_| false).unwrap(),
        "Group/Inner/Alpha.md"
    );
    assert_eq!(f.read("Group/Inner/Alpha.md"), "a \r\nb");
    assert_eq!(restore(root, &bravo, |_| false).unwrap(), "Bravo.md");
    // The folder has a new one in its place, and comes back whole beside it.
    assert_eq!(restore(root, &group, |_| false).unwrap(), "Group 2");
    assert_eq!(f.read("Group 2/Inner/part.png"), "p");
    assert_eq!(trash_list(root).unwrap(), []);
    assert_eq!(fs::read_dir(root.join(TRASH_ORIGINS)).unwrap().count(), 0);
}

#[test]
fn restore_never_replaces_a_file() {
    let f = Fixture::new(&[("Group/Alpha.md", "one")]);
    let root = f.vault_dir.path();
    for text in ["two", "three"] {
        throw(&f, "Group/Alpha.md");
        fs::write(root.join("Group/Alpha.md"), text).unwrap();
    }
    assert_eq!(
        restore(root, "Alpha.md", |_| false).unwrap(),
        "Group/Alpha 2.md"
    );
    // Numbered in the trash, it still has the name it had.
    fs::remove_file(root.join("Group/Alpha.md")).unwrap();
    assert_eq!(
        restore(root, "Alpha 2.md", |_| false).unwrap(),
        "Group/Alpha.md"
    );
    assert_eq!(f.read("Group/Alpha 2.md"), "one");
    assert_eq!(f.read("Group/Alpha.md"), "two");
    assert!(
        restore(root, "Alpha.md", |_| false).is_err(),
        "it is back already"
    );
}

#[test]
fn restore_goes_to_the_top_when_the_old_place_is_unknown_or_unusable() {
    let f = Fixture::new(&[
        ("Group/Alpha.md", "alpha"),
        ("Group/Bravo.md", "bravo"),
        (".trash/Other.md", "other"),
    ]);
    let root = f.vault_dir.path();
    let other = &trash_list(root).unwrap()[0];
    assert_eq!((other.from.clone(), other.trashed_ms), (None, None));
    assert_eq!(restore(root, "Other.md", |_| false).unwrap(), "Other.md");

    // A file has taken the folder's name.
    throw(&f, "Group/Alpha.md");
    throw(&f, "Group/Bravo.md");
    fs::remove_dir(root.join("Group")).unwrap();
    fs::write(root.join("Group"), "file").unwrap();
    assert_eq!(restore(root, "Alpha.md", |_| false).unwrap(), "Alpha.md");
    assert_eq!(f.read("Group"), "file");

    // The folder is now a link out of the vault.
    #[cfg(unix)]
    {
        let outside = tempfile::tempdir().unwrap();
        fs::remove_file(root.join("Group")).unwrap();
        std::os::unix::fs::symlink(outside.path(), root.join("Group")).unwrap();
        assert_eq!(restore(root, "Bravo.md", |_| false).unwrap(), "Bravo.md");
        assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
    }
}

#[test]
fn restore_does_not_believe_a_place_outside_the_vault() {
    let f = Fixture::new(&[("Alpha.md", "alpha")]);
    let root = f.vault_dir.path();
    for from in [
        "../Alpha.md",
        "/tmp/Alpha.md",
        "a/../../Alpha.md",
        ".notes-app/Alpha.md",
        "a//b.md",
        "",
    ] {
        throw(&f, "Alpha.md");
        let origin = serde_json::json!({ "from": from, "trashed_ms": 1 });
        fs::write(
            root.join(TRASH_ORIGINS).join("Alpha.md.json"),
            origin.to_string(),
        )
        .unwrap();
        assert_eq!(trash_list(root).unwrap()[0].from, None, "{from}");
        assert_eq!(
            restore(root, "Alpha.md", |_| false).unwrap(),
            "Alpha.md",
            "{from}"
        );
    }
    for name in ["", "..", "../Alpha.md", ".hidden", "a/b.md"] {
        assert!(restore(root, name, |_| false).is_err(), "{name}");
    }
    assert_eq!(f.read("Alpha.md"), "alpha");
}

/// One link's source text, pointed at `name` as a rename does it.
fn rewrite_link(text: &str, wiki: bool, name: &str) -> Option<String> {
    let target = link_spans(text).first()?.target.clone();
    let (range, new_text) = rename_edit(text, wiki, &target, name)?;
    Some(format!(
        "{}{new_text}{}",
        &text[..range.start],
        &text[range.end..]
    ))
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

#[test]
fn a_new_name_that_links_cannot_spell_is_refused_and_writes_nothing() {
    let uses = "see [[Entry]] and [md](Entry.md)\n";
    let mut f = Fixture::new(&[("Entry.md", "body\n"), ("Uses.md", uses)]);
    for to in [
        "Meeting #3.md",
        "a ^b.md",
        "x]] y.md",
        "Note [draft].md",
        "Group #1/Entry.md",
    ] {
        match f.rename("Entry.md", to) {
            Err(e @ Error::InvalidPath(_)) => {
                assert!(e.to_string().contains("# ^ [ ]"), "{e}")
            }
            other => panic!("{to}: {other:?}"),
        }
        assert!(!f.journal().exists(), "{to}");
        assert_eq!(f.read("Uses.md"), uses, "{to}");
        assert_eq!(f.read("Entry.md"), "body\n", "{to}");
    }
    let root = f.vault_dir.path();
    assert!(!root.join("Group #1").exists());
    for name in [
        "Meeting #3",
        "a ^b",
        "x]] y",
        "Note [draft]",
        "Group #1/Alpha",
    ] {
        assert!(
            matches!(create_note(root, name, ""), Err(Error::InvalidPath(_))),
            "{name}"
        );
        assert!(
            matches!(create_folder(root, name), Err(Error::InvalidPath(_))),
            "{name}"
        );
    }
    assert_eq!(fs::read_dir(root).unwrap().count(), 2);
}

#[test]
fn existing_names_that_links_cannot_spell_can_still_be_moved_and_renamed() {
    let mut f = Fixture::new(&[
        ("Old #1.md", "one"),
        ("a ^b.md", "two"),
        ("Note [draft].md", "three"),
        ("C#/Entry.md", "four"),
        ("Group/keep.md", ""),
    ]);
    // Moving keeps the name, so nothing new is named.
    f.rename("Old #1.md", "Group/Old #1.md").unwrap();
    f.rename("a ^b.md", "Group/a ^b.md").unwrap();
    f.rename("Note [draft].md", "Group/Note [draft].md")
        .unwrap();
    f.rename("C#", "Group/C#").unwrap();
    // A folder that already exists keeps its name.
    f.rename("Group/C#/Entry.md", "Group/C#/Alpha.md").unwrap();
    create_note(f.vault_dir.path(), "Group/C#/Beta", "").unwrap();
    // And each can be given a name links can spell.
    f.rename("Group/Old #1.md", "Group/Old 1.md").unwrap();
    f.rename("Group/C#", "Group/Sharp").unwrap();
    assert_eq!(f.read("Group/Old 1.md"), "one");
    assert_eq!(f.read("Group/a ^b.md"), "two");
    assert_eq!(f.read("Group/Note [draft].md"), "three");
    assert_eq!(f.read("Group/Sharp/Alpha.md"), "four");
    // Undo restores the old name, which the vault had before.
    undo_last_rename(f.vault_dir.path(), &f.journal()).unwrap();
    finish(&f.journal());
    assert_eq!(f.read("Group/C#/Alpha.md"), "four");
}

#[test]
fn markdown_links_encode_hash_and_percent() {
    for name in ["C#.md", "50% (v2).md", "a%20b.md"] {
        for angle in [false, true] {
            let old = if angle {
                "[l](<Old.md>)"
            } else {
                "[l](Old.md#x)"
            };
            let link = rewrite_link(old, false, name).unwrap();
            let span = link_spans(&link).remove(0);
            let file = span.target.split('#').next().unwrap();
            assert_eq!(link_name(file, LinkKind::Markdown), name, "{link}");
        }
    }

    let mut f = Fixture::new(&[
        ("Entry.md", ""),
        ("Uses.md", "[a](Entry.md#h) [b](<Entry.md>)"),
    ]);
    f.rename("Entry.md", "50% (v2).md").unwrap();
    assert_eq!(
        f.read("Uses.md"),
        "[a](50%25%20%28v2%29.md#h) [b](<50%25 (v2).md>)"
    );
}

#[test]
fn a_markdown_link_naming_a_file_with_a_hash_follows_that_file() {
    let mut f = Fixture::new(&[
        ("C.md", ""),
        ("A/C#.md", ""),
        ("Uses.md", "[a](A/C%23.md) [b](A/C%23.md#h) [[C]]"),
    ]);
    f.rename("C.md", "Entry.md").unwrap();
    assert_eq!(
        f.read("Uses.md"),
        "[a](A/C%23.md) [b](A/C%23.md#h) [[Entry]]"
    );
    f.rename("A/C#.md", "B/C#.md").unwrap();
    assert_eq!(
        f.read("Uses.md"),
        "[a](B/C%23.md) [b](B/C%23.md#h) [[Entry]]"
    );
    f.rename("B/C#.md", "B/Sharp.md").unwrap();
    assert_eq!(
        f.read("Uses.md"),
        "[a](B/Sharp.md) [b](B/Sharp.md#h) [[Entry]]"
    );
}

#[test]
fn a_wikilink_is_never_rewritten_into_a_folder_it_cannot_spell() {
    // The bare name is enough where it is unique.
    let mut f = Fixture::new(&[
        ("A/Entry.md", ""),
        ("C#/keep.md", ""),
        ("Uses.md", "[[A/Entry]] [m](A/Entry.md)"),
    ]);
    f.rename("A/Entry.md", "C#/Entry.md").unwrap();
    assert_eq!(f.read("Uses.md"), "[[Entry]] [m](C%23/Entry.md)");

    // Where it is not, no link can say which note is meant: the move is refused.
    let mut f = Fixture::new(&[
        ("A/Entry.md", ""),
        ("B/Entry.md", ""),
        ("C#/keep.md", ""),
        ("Uses.md", "[[A/Entry]]"),
    ]);
    assert!(matches!(
        f.rename("A/Entry.md", "C#/Entry.md"),
        Err(Error::InvalidPath(_))
    ));
    assert!(!f.journal().exists());
    assert_eq!(f.read("Uses.md"), "[[A/Entry]]");
    assert_eq!(f.read("A/Entry.md"), "");
}

/// Renames `from` to `to` in a vault where `Uses.md` holds `text`, and returns `Uses.md`.
fn renamed(from: &str, to: &str, text: &str) -> String {
    let mut f = Fixture::new(&[(from, "# Alpha\n"), ("Uses.md", text)]);
    f.rename(from, to).unwrap();
    f.read("Uses.md")
}

#[test]
fn a_rename_keeps_the_escaped_pipe_of_a_table_link() {
    // Unescaped, the pipe would end the table cell and cut the link in two.
    assert_eq!(
        renamed(
            "Alpha.md",
            "Bravo.md",
            "| a | b |\n|---|---|\n| [[Alpha\\|x]] | ![[Alpha#S\\|y]] |\n"
        ),
        "| a | b |\n|---|---|\n| [[Bravo\\|x]] | ![[Bravo#S\\|y]] |\n"
    );
}

#[test]
fn a_rename_of_a_typed_link_keeps_its_relation() {
    assert_eq!(
        renamed(
            "Alpha.md",
            "Bravo.md",
            "---\none: \"[[supports:: Alpha]]\"\n---\n[[supports:: Alpha#S|x]] ![[quotes::Alpha]]\n",
        ),
        "---\none: \"[[supports:: Bravo]]\"\n---\n[[supports:: Bravo#S|x]] ![[quotes::Bravo]]\n"
    );
}

#[test]
fn a_rename_rewrites_a_link_wrapped_around_another_link() {
    let mut f = Fixture::new(&[
        ("Old/Alpha.md", ""),
        ("Old/pic.png", "png"),
        ("Uses.md", "[![i](Old/pic.png)](Old/Alpha.md) end\n"),
    ]);
    f.rename("Old", "New").unwrap();
    assert_eq!(f.read("Uses.md"), "[![i](New/pic.png)](New/Alpha.md) end\n");
}

#[test]
fn a_rename_replaces_the_whole_destination_of_a_markdown_link() {
    for (from, text, after) in [
        (
            "file(1).png",
            "![x](file(1).png) after\n",
            "![x](Bravo.png) after\n",
        ),
        ("a)b.md", "[x](a\\)b.md) after\n", "[x](Bravo.md) after\n"),
        ("a&b.md", "[x](a&amp;b.md) after\n", "[x](Bravo.md) after\n"),
        (
            "Alpha.md",
            "[x](Alpha.md \"a](b\") after\n",
            "[x](Bravo.md \"a](b\") after\n",
        ),
        (
            "Alpha.md",
            "> [x](\n> Alpha.md\n> ) after\n",
            "> [x](\n> Bravo.md\n> ) after\n",
        ),
        (
            "Alpha.md",
            "[x](Alpha.md#S(2)) after\n",
            "[x](Bravo.md#S(2)) after\n",
        ),
    ] {
        let to = if from.ends_with(".png") {
            "Bravo.png"
        } else {
            "Bravo.md"
        };
        assert_eq!(renamed(from, to, text), after, "{text:?}");
    }
}

#[test]
fn a_rename_rewrites_links_written_in_front_matter() {
    let text = concat!(
        "---\n",
        "one: \"[[Alpha]]\"\n",
        "many:\n",
        "  - '[[Alpha|x]]'\n",
        "  - \"[[Alpha#S]]\" # \"[[Alpha]]\"\n",
        "flow: [\"[[Alpha]]\", '[[Other]]']\n",
        "prose: \"see [[Alpha]]\"\n",
        "bare: [[Alpha]]\n",
        "---\n",
        "body [[Alpha]]\n",
    );
    let mut f = Fixture::new(&[("Alpha.md", ""), ("Other.md", ""), ("Uses.md", text)]);
    let report = f.rename("Alpha.md", "Bravo.md").unwrap();
    assert_eq!(report.rewritten, ["Uses.md"]);
    assert_eq!(
        f.read("Uses.md"),
        concat!(
            "---\n",
            "one: \"[[Bravo]]\"\n",
            "many:\n",
            "  - '[[Bravo|x]]'\n",
            "  - \"[[Bravo#S]]\" # \"[[Alpha]]\"\n",
            "flow: [\"[[Bravo]]\", '[[Other]]']\n",
            "prose: \"see [[Alpha]]\"\n",
            "bare: [[Alpha]]\n",
            "---\n",
            "body [[Bravo]]\n",
        )
    );
    undo_last_rename(f.vault_dir.path(), &f.journal()).unwrap();
    finish(&f.journal());
    assert_eq!(f.read("Uses.md"), text);
}

#[test]
fn a_front_matter_link_stays_valid_yaml_when_the_new_name_needs_escaping() {
    // A front-matter-only note: nothing in the body points the rename at it.
    let mut f = Fixture::new(&[
        ("Alpha.md", ""),
        (
            "Uses.md",
            "---\r\na: '[[Alpha]]'\r\nb: \"[[Alpha]]\"\r\n---\r\n",
        ),
    ]);
    f.rename("Alpha.md", "Alex's notes.md").unwrap();
    assert_eq!(
        f.read("Uses.md"),
        "---\r\na: '[[Alex''s notes]]'\r\nb: \"[[Alex's notes]]\"\r\n---\r\n"
    );
    // The escaped spelling is read back, so a second rename finds it.
    f.rename("Alex's notes.md", "Alpha.md").unwrap();
    assert_eq!(
        f.read("Uses.md"),
        "---\r\na: '[[Alpha]]'\r\nb: \"[[Alpha]]\"\r\n---\r\n"
    );
}

#[test]
fn a_note_with_a_very_long_name_can_be_created() {
    let vault = tempfile::tempdir().unwrap();
    // 243 bytes with `.md`: a legal file name that leaves no room to spell it twice.
    let name = "é".repeat(120);
    let path = create_note(vault.path(), &name, "text").unwrap();
    assert_eq!(fs::read_to_string(vault.path().join(path)).unwrap(), "text");
}

#[test]
fn a_link_finds_a_name_stored_in_another_unicode_form() {
    // Some macOS apps store "é" as "e" and a combining accent; a keyboard types one letter.
    let stored = "Cafe\u{301}.md";
    let mut f = Fixture::new(&[
        (stored, ""),
        ("Group/Re\u{301}sume\u{301}.png", "png"),
        ("Uses.md", "[[Caf\u{e9}]] ![[R\u{e9}sum\u{e9}.png]]"),
    ]);
    let vault = f.vault();
    assert_eq!(vault.resolve_link("Caf\u{e9}").unwrap().path, stored);
    let reader = f.index.reader().unwrap();
    assert_eq!(reader.backlinks(&vault, stored).unwrap().len(), 1);
    assert!(
        !reader
            .outgoing(&vault, "Uses.md")
            .unwrap()
            .iter()
            .any(|link| link.missing)
    );
    drop(reader);
    f.rename(stored, "Bravo.md").unwrap();
    assert_eq!(f.read("Uses.md"), "[[Bravo]] ![[R\u{e9}sum\u{e9}.png]]");
}

#[test]
fn a_link_written_as_a_property_shows_on_both_notes() {
    let f = Fixture::new(&[
        ("Alpha.md", ""),
        (
            "Uses.md",
            "---\nrelated:\n  - \"[[Alpha]]\"\n  - '[[Bravo]]'\n---\n\n[[Alpha]]\n",
        ),
    ]);
    let vault = f.vault();
    let reader = f.index.reader().unwrap();
    let lines: Vec<u32> = reader
        .backlinks(&vault, "Alpha.md")
        .unwrap()
        .iter()
        .map(|link| link.line)
        .collect();
    assert_eq!(lines, [3, 7]);
    let out: Vec<(String, bool, u32)> = reader
        .outgoing(&vault, "Uses.md")
        .unwrap()
        .into_iter()
        .map(|link| (link.path, link.missing, link.line))
        .collect();
    assert_eq!(
        out,
        [
            ("Alpha.md".to_string(), false, 3),
            ("Bravo.md".to_string(), true, 4),
            ("Alpha.md".to_string(), false, 7),
        ]
    );
}

#[test]
fn a_name_that_differs_only_in_case_from_another_is_refused() {
    let mut f = Fixture::new(&[("Alpha.md", ""), ("Beta.md", "")]);
    assert!(matches!(
        f.rename("Beta.md", "alpha.md"),
        Err(Error::AlreadyExists(_))
    ));
    assert!(f.rename("Beta.md", "beta.md").is_ok());
}

#[test]
fn a_move_never_replaces_a_file_that_appeared_at_the_destination() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.md"), "mine").unwrap();
    std::fs::write(dir.path().join("b.md"), "theirs").unwrap();
    assert!(super::do_move(dir.path(), "a.md", "b.md").is_err());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.md")).unwrap(),
        "mine"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("b.md")).unwrap(),
        "theirs"
    );
}

#[test]
fn a_rename_never_overwrites_an_unfinished_one() {
    let mut f = Fixture::new(&[("a.md", "a"), ("c.md", "c")]);
    let v = f.vault();
    f.index.sync(&v).unwrap();
    let reader = f.index.reader().unwrap();
    rename(&v, &reader, &f.journal(), "a.md", "b.md").unwrap();
    let second = rename(&f.vault(), &reader, &f.journal(), "c.md", "d.md");
    assert!(second.is_err());
    assert_eq!(
        recover(f.vault_dir.path(), &f.journal()).unwrap().moved[0].1,
        "b.md"
    );
}

#[test]
fn a_finished_case_only_rename_is_recovered_not_dropped() {
    let mut f = Fixture::new(&[("item.md", "a")]);
    let v = f.vault();
    f.index.sync(&v).unwrap();
    rename(
        &v,
        &f.index.reader().unwrap(),
        &f.journal(),
        "item.md",
        "Item.md",
    )
    .unwrap();
    let r = recover(f.vault_dir.path(), &f.journal()).expect("the move happened");
    assert_eq!(
        r.moved,
        vec![("item.md".to_string(), "Item.md".to_string())]
    );
}

#[test]
fn an_undo_stays_recoverable_until_it_is_finished() {
    let mut f = Fixture::new(&[("a.md", "a")]);
    f.rename("a.md", "b.md").unwrap();
    undo_last_rename(f.vault_dir.path(), &f.journal()).unwrap();
    assert!(recover(f.vault_dir.path(), &f.journal()).is_some());
    finish(&f.journal());
    assert!(recover(f.vault_dir.path(), &f.journal()).is_none());
    assert!(matches!(
        undo_last_rename(f.vault_dir.path(), &f.journal()),
        Err(Error::NothingToUndo)
    ));
}

#[test]
fn an_undo_is_refused_while_a_rename_is_unfinished() {
    let mut f = Fixture::new(&[("a.md", "a"), ("c.md", "c")]);
    f.rename("a.md", "b.md").unwrap();
    let v = f.vault();
    f.index.sync(&v).unwrap();
    rename(&v, &f.index.reader().unwrap(), &f.journal(), "c.md", "d.md").unwrap();
    assert!(undo_last_rename(f.vault_dir.path(), &f.journal()).is_err());
    assert_eq!(
        recover(f.vault_dir.path(), &f.journal()).unwrap().moved[0].1,
        "d.md"
    );
}

#[test]
fn a_rename_to_a_used_name_keeps_other_links_on_their_note() {
    let mut f = Fixture::new(&[
        ("Sub/Item.md", "the first"),
        ("Draft.md", "the second"),
        (
            "Links.md",
            "---\nsee: \"[[Item]]\"\n---\n[[Item]] [[Item|label]] ![[Item#Part]] [x](Item.md) [[Draft]]\n",
        ),
    ]);
    let report = f.rename("Draft.md", "Item.md").unwrap();
    assert_eq!(report.rewritten, ["Links.md"]);
    assert_eq!(
        f.read("Links.md"),
        "---\nsee: \"[[Sub/Item]]\"\n---\n[[Sub/Item]] [[Sub/Item|label]] ![[Sub/Item#Part]] [x](Sub/Item.md) [[Item]]\n"
    );
}

#[test]
fn a_move_nearer_the_top_keeps_links_on_the_note_they_meant() {
    let mut f = Fixture::new(&[
        ("Long name/Item.md", "the first"),
        ("Very long folder name/Item.md", "the second"),
        ("Links.md", "[[Item]]\n"),
    ]);
    f.rename("Very long folder name", "A").unwrap();
    assert_eq!(f.read("Links.md"), "[[Long name/Item]]\n");
}

#[test]
fn a_move_that_takes_no_link_over_rewrites_nothing_else() {
    let mut f = Fixture::new(&[
        ("Item.md", "the first"),
        ("Sub/Draft.md", "the second"),
        ("Links.md", "[[Item]]\n"),
    ]);
    let report = f.rename("Sub/Draft.md", "Sub/Item.md").unwrap();
    assert!(report.rewritten.is_empty());
    assert_eq!(f.read("Links.md"), "[[Item]]\n");
}
