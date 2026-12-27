use super::*;

const SET: &str = "#curie_map:\n#  ex: https://example.org/terms/\nsubject_id\tpredicate_id\tobject_id\tmapping_justification\tpredicate_modifier\ntopics:alpha\tskos:exactMatch\tex:Alpha\tsemapv:ManualMappingCuration\t\ntopics:old\tskos:broadMatch\tex:Beta\tsemapv:ManualMappingCuration\tNot\ntopics:gone\tskos:closeMatch\tex:Gamma\tsemapv:ManualMappingCuration\n";

fn vault(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in files {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    dir
}

const CONCEPTS: &str = "{\"id\":\"alpha\"}\n{\"id\":\"old\",\"status\":\"merged\",\"redirects\":[{\"to\":\"alpha\",\"kind\":\"merged_into\"}]}\n";

#[test]
fn a_mapping_file_is_read_as_sssom_writes_it() {
    let dir = vault(&[(".notes-app/mappings/own.sssom.tsv", SET)]);
    let read = Correspondences::load(dir.path());
    assert!(read.problems.is_empty(), "{:?}", read.problems);
    assert_eq!(read.rows.len(), 3);
    assert_eq!(read.rows[0].prefixes["ex"], "https://example.org/terms/");
    assert!(read.rows[1].negated && !read.rows[2].negated);
}

#[test]
fn an_invalid_mapping_file_is_reported_and_gives_no_rows() {
    for bad in [
        "subject_id\tobject_id\n",
        "subject_id\tpredicate_id\tobject_id\tmapping_justification\na:b\tskos:exactMatch\ta:c\tx:y\na:b\t\ta:c\tx:y\n",
    ] {
        let dir = vault(&[(".notes-app/mappings/bad.sssom.tsv", bad)]);
        let read = Correspondences::load(dir.path());
        assert!(read.rows.is_empty());
        assert_eq!(read.problems[0].code, "concept_mapping_invalid");
    }
}

#[test]
fn a_row_naming_a_missing_or_retired_concept_is_reported() {
    let dir = vault(&[
        (".notes-app/mappings/own.sssom.tsv", SET),
        (".notes-app/concepts/topics.ndjson", CONCEPTS),
    ]);
    let registry = ConceptRegistry::load(dir.path());
    let found = Correspondences::load(dir.path()).problems_with(&registry);
    let messages = found.iter().map(|p| p.message.as_str()).collect::<Vec<_>>();
    assert_eq!(
        messages,
        [
            "A mapping names 'topics:old', which is merged. See topics:alpha.",
            "A mapping names 'topics:gone', which scheme 'topics' does not have.",
        ],
    );
}
