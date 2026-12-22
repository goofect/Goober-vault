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
