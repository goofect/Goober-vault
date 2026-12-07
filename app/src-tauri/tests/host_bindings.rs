use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

fn snapshot(dir: &Path) -> BTreeMap<PathBuf, String> {
    fs::read_dir(dir)
        .unwrap_or_else(|error| panic!("could not read {}: {error}", dir.display()))
        .map(|entry| {
            let path = entry.unwrap().path();
            let contents = fs::read_to_string(&path).unwrap();
            (path.file_name().unwrap().into(), contents)
        })
        .collect()
}

#[test]
fn checked_in_host_bindings_match_rust_types() {
    let generated = tempfile::tempdir().unwrap();
    notes_app_lib::bindings::export_host_bindings(generated.path()).unwrap();

    let checked_in = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../src/host/bindings");
    let expected = snapshot(&checked_in);
    let actual = snapshot(generated.path());
    let stale: Vec<_> = expected
        .keys()
        .chain(actual.keys())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .filter(|path| expected.get(*path) != actual.get(*path))
        .map(|path| path.display().to_string())
        .collect();

    assert!(
        stale.is_empty(),
        "Host API bindings are stale ({stale:?}); run `cargo run -p notes-app --example export_host_bindings`"
    );

    for (path, contents) in actual {
        assert!(
            !contents.contains("bigint"),
            "{} maps a serialized integer to bigint; annotate the Rust field as a JSON number",
            path.display()
        );
    }
}
