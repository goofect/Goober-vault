//! `[[name:: target]]` links (REQ-ONT-35): each states the relation `name`, wherever it is
//! written, and names `target` everywhere a link's target is used.

use super::*;

fn indexed(files: &[(&str, &str)]) -> (tempfile::TempDir, tempfile::TempDir, Index, Vault) {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in files {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let vault = Vault::open(dir.path()).unwrap();
    let index_dir = tempfile::tempdir().unwrap();
    let (mut index, _) = Index::open(&index_dir.path().join("v.sqlite")).unwrap();
    index.sync(&vault).unwrap();
    (dir, index_dir, index, vault)
}

/// `(predicate, source path, target as written)`, sorted.
fn edges(index: &Index) -> Vec<(String, String, String)> {
    let mut stmt = index
        .conn
        .prepare(
            "SELECT e.predicate,s.path,e.target_raw FROM relation_edges e
               JOIN files s ON s.file_id=e.source_file_id ORDER BY 1,2,3",
        )
        .unwrap();
    stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .map(|row| row.unwrap())
        .collect()
}

fn edge(predicate: &str, source: &str, target: &str) -> (String, String, String) {
    (predicate.into(), source.into(), target.into())
}

#[test]
fn a_typed_link_states_its_relation_wherever_it_is_written() {
    let (_dir, _index_dir, index, _vault) = indexed(&[
        (
            "A.md",
            "It [[supports:: B]] in prose.\n\n- [[is part of:: B#Head|shown]]\n\n![[quotes:: B]]\n\n\
             `[[code:: B]]` and %%[[hidden:: B]]%% state nothing.\n",
        ),
        (
            "Y.md",
            "---\nlinks: [\"[[cites:: B]]\", \"[[B]]\"]\nsupports: \"[[supports:: B]]\"\n---\n",
        ),
        ("B.md", "# Head\n"),
    ]);
    assert_eq!(
        edges(&index),
        vec![
            edge("cites", "Y.md", "B"),
            edge("is part of", "A.md", "B#Head"),
            edge("links", "Y.md", "B"),
            edge("quotes", "A.md", "B"),
            edge("supports", "A.md", "B"),
            edge("supports", "Y.md", "B"),
        ]
    );
    // No stray text property is read out of the brackets.
    let stray: i64 = index
        .conn
        .query_row(
            "SELECT COUNT(*) FROM properties WHERE key IN ('supports','quotes','is part of')
              AND origin<>'frontmatter'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stray, 0);
    // The link graph counts it as a link to B.
    let backlinks: i64 = index
        .conn
        .query_row(
            "SELECT backlink_count FROM note_link_metrics m JOIN files f USING(file_id)
              WHERE f.path='B.md'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(backlinks, 1);
}

#[test]
fn one_written_link_states_one_relation() {
    // The link's own name wins over the property around it, and a heading that promotes
    // links leaves a typed one alone.
    let dir_files = [
        (
            ".notes-app/predicates.json",
            r#"{"promoted":{"promote":[{"heading":"Under"}]}}"#,
        ),
        (
            "A.md",
            "- related:: [[supports:: B]]\n\n# Under\n\n[[refutes:: B]] and [[B]]\n",
        ),
        ("B.md", ""),
    ];
    let (_dir, _index_dir, index, _vault) = indexed(&dir_files);
    assert_eq!(
        edges(&index),
        vec![
            edge("promoted", "A.md", "B"),
            edge("refutes", "A.md", "B"),
            edge("supports", "A.md", "B"),
        ]
    );
}

#[test]
fn a_typed_link_takes_qualifiers_and_declared_rules() {
    let (_dir, _index_dir, index, _vault) = indexed(&[
        (
            ".notes-app/predicates.json",
            r#"{"supports":{"inverse":"supported_by","irreflexive":true}}"#,
        ),
        ("A.md", "- [[supports:: B]]\n  - weight:: 2\n"),
        ("B.md", ""),
    ]);
    let qualifier: (String, f64) = index
        .conn
        .query_row(
            "SELECT q.key,COALESCE(q.value_int,q.value_num) FROM assertion_qualifiers q
               JOIN relation_edges e ON e.edge_id=q.edge_id WHERE e.predicate='supports'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(qualifier, ("weight".to_string(), 2.0));
    let inverse: i64 = index
        .conn
        .query_row(
            "SELECT COUNT(*) FROM cache_relation_edges e JOIN files f ON f.file_id=e.source_node
              WHERE e.predicate='supported_by' AND f.path='B.md'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(inverse, 1);
}

#[test]
fn a_typed_link_is_a_property_of_its_note_and_follows_edits() {
    let (dir, _index_dir, mut index, _vault) =
        indexed(&[("A.md", "[[supports:: B]]\n"), ("B.md", "")]);
    let values = |index: &Index, vault: &Vault| {
        let reader = index.reader().unwrap();
        let metrics = reader.relation_metrics(vault).unwrap();
        metrics
            .virtual_properties
            .get(&("A.md".to_string(), "supports".to_string()))
            .cloned()
            .unwrap_or_default()
    };
    let vault = Vault::open(dir.path()).unwrap();
    assert_eq!(values(&index, &vault), ["B.md"]);

    fs::write(dir.path().join("A.md"), "[[B]]\n").unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    index.sync(&vault).unwrap();
    assert_eq!(values(&index, &vault), Vec::<String>::new());
    assert_eq!(edges(&index), Vec::new());
}
