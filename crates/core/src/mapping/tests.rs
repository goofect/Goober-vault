use super::*;
use crate::{Vault, index::Index};

const MAPPING: &str = r#"{
  "base": "https://example.org/",
  "prefixes": {"ex": "https://example.org/ns#"},
  "subjects": [{"schema": "item", "iri": "ex:item/{code}", "types": ["ex:Item"]}],
  "properties": {"title": {"term": "ex:title", "language": "en"}, "count": {"datatype": "xsd:nonNegativeInteger"}}
}"#;

const PREDICATES: &str = r#"{
  "related": {"term": "ex:related", "range": ["item"], "graph": "ex:graph/{subject.code}",
              "qualifiers": {"weight": {"term": "ex:weight"}}},
  "supports": {"extends": "related", "term": "skos:related"}
}"#;

struct Folder {
    dir: tempfile::TempDir,
    _index_dir: tempfile::TempDir,
    index: Index,
}

impl Folder {
    fn new(notes: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join(".notes-app");
        std::fs::create_dir_all(app.join("schemas")).unwrap();
        std::fs::write(app.join("mapping.json"), MAPPING).unwrap();
        std::fs::write(app.join("predicates.json"), PREDICATES).unwrap();
        std::fs::write(
            app.join("schemas/item.schema.json"),
            r#"{"$id":"item","x-notes":{"match":[{"folder":"**"}]},"properties":{}}"#,
        )
        .unwrap();
        for (path, text) in notes {
            std::fs::write(dir.path().join(path), text).unwrap();
        }
        let index_dir = tempfile::tempdir().unwrap();
        let (index, _) = Index::open(&index_dir.path().join("v.sqlite")).unwrap();
        let mut folder = Self {
            dir,
            _index_dir: index_dir,
            index,
        };
        folder.sync();
        folder
    }

    fn sync(&mut self) {
        let vault = Vault::open(self.dir.path()).unwrap();
        self.index.sync(&vault).unwrap();
    }

    fn write(&mut self, path: &str, text: &str) {
        std::fs::write(self.dir.path().join(path), text).unwrap();
        self.sync();
    }

    /// The TriG output, the report, and each note's names by path.
    fn mapped(&self) -> (String, Vec<String>, BTreeMap<String, NoteName>) {
        let mapping = Mapping::load(self.dir.path()).unwrap();
        let predicates = PredicateRegistry::load(self.dir.path()).unwrap();
        let facts = self.index.reader().unwrap().mapping_facts(false).unwrap();
        let mut mapped = Mapped::new(&mapping, &predicates, &facts);
        let trig = mapped.trig();
        let names = facts
            .notes
            .iter()
            .map(|n| (n.path.clone(), mapped.note_name(&n.id).unwrap().clone()))
            .collect();
        (trig, mapped.report.clone(), names)
    }
}

const ALPHA: &str = "---\ncode: a1\ntitle: \"Say \\\"one\\\"\"\ncount: 3\n---\n- [[supports:: Bravo]]\n  - weight:: 2\n";
const BRAVO: &str = "---\ncode: b2\n---\n[[supports:: Alpha]]\n";

#[test]
fn statements_carry_subject_predicate_object_graph_and_term() {
    let folder = Folder::new(&[("Alpha.md", ALPHA), ("Bravo.md", BRAVO)]);
    let (trig, report, names) = folder.mapped();
    assert_eq!(report, Vec::<String>::new());
    let (a, b) = (
        "<https://example.org/ns#item/a1>",
        "<https://example.org/ns#item/b2>",
    );
    assert_eq!(names["Alpha.md"].iri, a[1..a.len() - 1]);
    for line in [
        format!("{a} <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <https://example.org/ns#Item> ."),
        format!("{a} <https://example.org/ns#title> \"Say \\\"one\\\"\"@en ."),
        format!("{a} <https://example.org/property/count> \"3\"^^<http://www.w3.org/2001/XMLSchema#nonNegativeInteger> ."),
        format!("{a} <https://example.org/property/code> \"a1\" ."),
        // `supports` takes its graph from the relation it extends, and keeps its own term.
        "<https://example.org/ns#graph/a1> {".to_string(),
        format!("  {a} <http://www.w3.org/2004/02/skos/core#related> {b} ."),
        // The statement is named, and says which subject, predicate and object it is.
        format!("<http://www.w3.org/1999/02/22-rdf-syntax-ns#subject> {a} ."),
        "<http://www.w3.org/1999/02/22-rdf-syntax-ns#predicate> <http://www.w3.org/2004/02/skos/core#related> .".to_string(),
        format!("<http://www.w3.org/1999/02/22-rdf-syntax-ns#object> {b} ."),
        "<https://example.org/ns#weight> \"2\"^^<http://www.w3.org/2001/XMLSchema#".to_string(),
    ] {
        assert!(trig.contains(&line), "missing {line}\n{trig}");
    }
}

#[test]
fn a_note_id_carries_its_relations_and_still_finds_the_note() {
    let mut folder = Folder::new(&[("Alpha.md", ALPHA), ("Bravo.md", BRAVO), ("C.md", "")]);
    let (_, _, before) = folder.mapped();
    let alpha = before["Alpha.md"].id.clone();
    // Two notes that point at each other are both named.
    let (stored, digest) = alpha.split_once('~').unwrap();
    assert_eq!(digest.len(), 16);
    assert!(before["Bravo.md"].id.contains('~'));
    // A note that states nothing has its stored identity alone.
    assert!(!before["C.md"].id.contains('~'));
    assert_eq!(stored_note_id(&alpha), stored);
    assert_eq!(stored_note_id(stored), stored);
    assert_eq!(stored_note_id("a~b"), "a~b");

    // Prose and qualifiers are not relations: the ID stands.
    folder.write("Alpha.md", &format!("{ALPHA}\nMore words.\n"));
    assert_eq!(folder.mapped().2["Alpha.md"].id, alpha);

    // A new relation changes the part after `~`, never the part before it.
    folder.write("Alpha.md", &format!("{ALPHA}\n[[related:: C]]\n"));
    let after = folder.mapped().2["Alpha.md"].id.clone();
    assert_ne!(after, alpha);
    assert_eq!(stored_note_id(&after), stored);

    // Taking it away again gives the first ID back: it is worked out, not counted.
    folder.write("Alpha.md", ALPHA);
    assert_eq!(folder.mapped().2["Alpha.md"].id, alpha);
}

#[test]
fn an_exported_address_stays_when_relations_change() {
    let mut folder = Folder::new(&[("A.md", "[[supports:: B]]\n"), ("B.md", ""), ("C.md", "")]);
    let (before, _, old) = folder.mapped();
    let (a, b) = (old["A.md"].iri.clone(), old["B.md"].iri.clone());
    let triple = format!("<{a}> <http://www.w3.org/2004/02/skos/core#related> <{b}> .");
    assert!(before.contains(&triple), "{before}");

    folder.write("B.md", "[[supports:: C]]\n");
    let (after, _, new) = folder.mapped();
    assert_ne!(new["B.md"].id, old["B.md"].id);
    assert_eq!(new["B.md"].iri, b);
    assert_eq!(
        b,
        format!(
            "https://example.org/note/{}",
            stored_note_id(&new["B.md"].id)
        )
    );
    assert!(after.contains(&triple), "{after}");
    // The full ID is recorded beside the address.
    let full = format!(
        "<{b}> <http://purl.org/dc/terms/identifier> \"{}\" .",
        new["B.md"].id
    );
    assert!(after.contains(&full), "{after}");
}

#[test]
fn a_note_id_does_not_change_with_the_base_or_the_mapping_file() {
    let folder = Folder::new(&[("Alpha.md", ALPHA), ("Bravo.md", BRAVO)]);
    let ids =
        |names: BTreeMap<String, NoteName>| names.into_values().map(|n| n.id).collect::<Vec<_>>();
    let before = ids(folder.mapped().2);
    for mapping in [
        "{}",
        r#"{"base":"https://other.invalid/","prefixes":{"ex":"https://other.invalid/ns#"}}"#,
    ] {
        std::fs::write(folder.dir.path().join(MAPPING_PATH), mapping).unwrap();
        assert_eq!(ids(folder.mapped().2), before, "{mapping}");
    }
}

#[test]
fn an_undeclared_prefix_is_reported_and_never_written() {
    let folder = Folder::new(&[
        ("Alpha.md", "---\ncode: a1\n---\n[[odd:: Bravo]]\n"),
        ("Bravo.md", ""),
    ]);
    std::fs::write(
        folder.dir.path().join(".notes-app/predicates.json"),
        r#"{"odd":{"term":"nope:odd"}}"#,
    )
    .unwrap();
    let (trig, report, _) = folder.mapped();
    assert!(!trig.contains("<nope:"), "{trig}");
    assert!(
        trig.contains("<https://example.org/predicate/odd>"),
        "{trig}"
    );
    assert!(
        report.iter().any(|line| line.contains("'nope:odd'")),
        "{report:?}"
    );
}

#[test]
fn a_list_keeps_its_text_and_an_unresolved_qualifier_link_is_reported() {
    let folder = Folder::new(&[
        (
            "Alpha.md",
            "---\nmixed: [\"[[Bravo]]\", \"plain text\"]\n---\n- [[supports:: Bravo]]\n  - gone:: [[Nowhere]]\n",
        ),
        ("Bravo.md", ""),
    ]);
    let (trig, report, _) = folder.mapped();
    assert!(trig.contains("\"plain text\""), "{trig}");
    assert!(!trig.contains("Nowhere"), "{trig}");
    assert!(
        report.iter().any(|line| line.contains("Qualifier 'gone'")),
        "{report:?}"
    );
}

#[test]
fn a_misspelled_mapping_key_skips_the_file() {
    for bad in [
        r#"{"properties":{"title":{"trem":"ex:title"}}}"#,
        r#"{"subjects":[{"schema":"item","type":["ex:Item"]}]}"#,
    ] {
        let mapping = Mapping::from_bytes(bad.as_bytes());
        assert!(
            mapping.diagnostics[0].contains("is not a known key"),
            "{:?}",
            mapping.diagnostics
        );
    }
}

#[test]
fn what_cannot_be_mapped_is_reported_and_never_guessed() {
    let folder = Folder::new(&[
        ("Alpha.md", "---\ncode: same\n---\n[[supports:: Missing]]\n"),
        ("Bravo.md", "---\ncode: same\n---\n"),
        ("C.md", "No code.\n"),
    ]);
    let (trig, report, names) = folder.mapped();
    for name in names.values() {
        assert!(
            name.iri.starts_with("https://example.org/note/"),
            "{name:?}"
        );
    }
    assert!(!trig.contains("Missing"), "{trig}");
    for part in [
        "is made by Alpha.md, Bravo.md",
        "C.md: 'ex:item/{code}' cannot be filled",
        "point at no note or concept, left out: 1.",
    ] {
        assert!(report.iter().any(|line| line.contains(part)), "{report:?}");
    }
}

#[test]
fn a_mapping_file_is_used_whole_or_not_at_all() {
    for bad in [
        "{",
        r#"{"subjects":[{"iri":"ex:x"}]}"#,
        r#"{"base":"not an iri"}"#,
        r#"{"surprise":1}"#,
        r#"{"properties":{"a":{"language":"not a tag"}}}"#,
    ] {
        let mapping = Mapping::from_bytes(bad.as_bytes());
        assert_eq!(mapping.diagnostics.len(), 1, "{bad}");
        assert!(mapping.subjects.is_empty() && mapping.properties.is_empty());
    }
}

#[test]
fn what_is_said_under_a_relation_is_checked_and_never_refused() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join(".notes-app");
    std::fs::create_dir_all(app.join("schemas")).unwrap();
    std::fs::write(
        app.join("schemas/person.schema.json"),
        r#"{"$id":"person","x-notes":{"match":[{"folder":"People"}]},"properties":{}}"#,
    )
    .unwrap();
    std::fs::write(
        app.join("predicates.json"),
        r#"{"mentor":{"range":["person"]},
            "item":{"qualifiers":{"weight":{"required":true,"type":"number"},
                                   "by":{"relation":"mentor"}}},
            "strict_item":{"extends":"item"},
            "loop_a":{"extends":"loop_b"},"loop_b":{"extends":"loop_a"}}"#,
    )
    .unwrap();
    std::fs::create_dir_all(dir.path().join("People")).unwrap();
    std::fs::write(dir.path().join("People/P.md"), "").unwrap();
    std::fs::write(dir.path().join("T.md"), "").unwrap();
    std::fs::write(
        dir.path().join("A.md"),
        "- [[item:: T]]\n  - weight:: 1\n  - by:: [[P]]\n\n\
         - [[strict_item:: T]]\n  - by:: [[T]]\n\n\
         - [[item:: T]]\n  - weight:: high\n",
    )
    .unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let index_dir = tempfile::tempdir().unwrap();
    let (mut index, _) = Index::open(&index_dir.path().join("v.sqlite")).unwrap();
    index.sync(&vault).unwrap();
    let conn = rusqlite::Connection::open(index_dir.path().join("v.sqlite")).unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT code,message FROM diagnostics WHERE code LIKE 'relation_qualifier_%'
              ORDER BY code,message",
        )
        .unwrap();
    let found = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    let expect = |code: &str, message: &str| (code.to_string(), message.to_string());
    assert_eq!(
        found,
        vec![
            expect(
                "relation_qualifier_missing",
                "'weight' is required under 'strict_item:: T'."
            ),
            expect(
                "relation_qualifier_range",
                "'by' under 'strict_item:: T' must link to: person."
            ),
            expect(
                "relation_qualifier_type",
                "'weight' under 'item:: T' must be a number."
            ),
        ]
    );
    let registry = PredicateRegistry::load(dir.path()).unwrap();
    assert_eq!(
        registry
            .diagnostics
            .iter()
            .filter(|d| d.message.contains("leads back to itself"))
            .count(),
        2
    );
}

#[test]
fn a_mapping_file_is_exported_with_why_each_row_is_there() {
    let folder = Folder::new(&[("Alpha.md", "Alpha\n")]);
    std::fs::create_dir_all(folder.dir.path().join(".notes-app/mappings")).unwrap();
    let mut facts = folder.index.reader().unwrap().mapping_facts(false).unwrap();
    std::fs::write(
        folder.dir.path().join(".notes-app/mappings/own.sssom.tsv"),
        "#curie_map:\n#  other: https://other.example/\n\
         subject_id\tpredicate_id\tobject_id\tmapping_justification\tpredicate_modifier\n\
         topics:alpha\tskos:exactMatch\tother:A\tsemapv:ManualMappingCuration\t\n\
         topics:alpha\tskos:exactMatch\tother:B\tsemapv:ManualMappingCuration\tNot\n\
         topics:alpha\tskos:exactMatch\tnope:C\tsemapv:ManualMappingCuration\t\n",
    )
    .unwrap();
    facts.concepts.insert("concept:topics:alpha".into(), None);
    facts.correspondences = crate::correspondences::Correspondences::load(folder.dir.path());
    let mapping = Mapping::load(folder.dir.path()).unwrap();
    let predicates = PredicateRegistry::load(folder.dir.path()).unwrap();
    let mut mapped = Mapped::new(&mapping, &predicates, &facts);
    let trig = mapped.trig();
    let triple = "<https://example.org/concept/topics%3Aalpha> \
                  <http://www.w3.org/2004/02/skos/core#exactMatch> <https://other.example/A> .";
    assert!(trig.contains(triple), "{trig}");
    assert!(trig.contains(
        "<https://w3id.org/sssom/mapping_justification> \
         <https://w3id.org/semapv/vocab/ManualMappingCuration>"
    ));
    assert!(!trig.contains("https://other.example/B"));
    assert!(mapped.report.iter().any(|line| line.contains("'nope:C'")));
    assert!(
        mapped
            .report
            .iter()
            .any(|line| line.ends_with("left out: 1."))
    );
}

impl Folder {
    fn declare(&self, file: &str, text: &str) {
        std::fs::write(self.dir.path().join(".notes-app").join(file), text).unwrap();
    }

    fn coverage(&self) -> Coverage {
        let root = self.dir.path();
        coverage(
            &Mapping::load(root).unwrap(),
            &PredicateRegistry::load(root).unwrap(),
            &self.index.reader().unwrap().mapping_facts(false).unwrap(),
            &crate::metadata::SchemaRegistry::load(root)
                .unwrap()
                .note_type_ids(),
        )
    }
}

fn names(group: &CoverageGroup) -> Vec<(&str, u32)> {
    group
        .missing
        .iter()
        .map(|item| (item.name.as_str(), item.count))
        .collect()
}

const UNEXPORTED: &str = "Block properties are never exported.";

#[test]
fn coverage_lists_what_has_no_term_and_what_export_leaves_out() {
    let mut folder = Folder::new(&[]);
    folder.declare(
        "mapping.json",
        r#"{"prefixes":{"ex":"https://example.org/ns#"},
            "subjects":[{"schema":"item","types":["ex:Item"]}],
            "properties":{"owner":{"term":"ex:owner"}}}"#,
    );
    folder.declare("predicates.json", r#"{"related": {}}"#);
    for (id, applies_to) in [("entry", "both"), ("part", "block")] {
        folder.declare(
            &format!("schemas/{id}.schema.json"),
            &format!(
                r#"{{"$id":"{id}","x-notes":{{"applies_to":"{applies_to}","match":[{{"folder":"none/**"}}]}},"properties":{{}}}}"#
            ),
        );
    }
    folder.write(
        "Alpha.md",
        "---\nowner: one\nstatus: open\nsee: \"[[Bravo]]\"\n---\n[[related:: Bravo]]\n\n[[related:: Missing]]\n",
    );
    folder.write("Bravo.md", "Bravo\n");
    let got = folder.coverage();
    assert_eq!(
        (got.types.total, names(&got.types)),
        (2, vec![("entry", 0)])
    );
    assert_eq!(
        (got.properties.total, names(&got.properties)),
        (2, vec![("status", 1)])
    );
    assert_eq!(
        (got.relations.total, names(&got.relations)),
        (2, vec![("related", 2), ("see", 1)])
    );
    assert!(
        got.left_out
            .contains(&"Relations that point at no note or concept, left out: 1.".to_string())
    );
    assert_eq!(got.left_out.last().unwrap(), UNEXPORTED);
}

#[test]
fn coverage_reports_a_bad_term_once_and_a_skipped_mapping_file() {
    let mut folder = Folder::new(&[]);
    folder.declare("predicates.json", r#"{"related": {"term": "nope:x"}}"#);
    folder.write("Bravo.md", "Bravo\n");
    folder.write(
        "Alpha.md",
        "[[related:: Bravo]]\n\n[[related:: Bravo]]\n\n[[related:: Bravo]]\n",
    );
    let got = folder.coverage();
    assert!(
        got.relations.missing[0]
            .problem
            .as_ref()
            .unwrap()
            .contains("nope:x")
    );
    let lines = got.left_out.iter().filter(|line| line.contains("nope:x"));
    assert_eq!(lines.count(), 1);

    folder.declare("mapping.json", "{");
    let got = folder.coverage();
    assert_eq!(names(&got.types), vec![("item", 2)]);
    assert!(got.left_out.iter().any(|line| line.contains("is skipped")));
}

#[test]
fn coverage_of_an_empty_vault_is_all_zero() {
    let folder = Folder::new(&[]);
    std::fs::remove_dir_all(folder.dir.path().join(".notes-app")).unwrap();
    let got = folder.coverage();
    for group in [&got.types, &got.properties, &got.relations] {
        assert_eq!((group.total, group.missing.len()), (0, 0));
    }
    assert_eq!(got.left_out, vec![UNEXPORTED.to_string()]);
}

#[test]
fn coverage_skips_blank_values_and_lists_a_class_that_is_never_written() {
    let mut folder = Folder::new(&[]);
    folder.declare(
        "schemas/entry.schema.json",
        r#"{"$id":"entry","x-notes":{"match":[{"folder":"**"}]},"properties":{}}"#,
    );
    folder.declare(
        "mapping.json",
        r#"{"subjects":[{"schema":"item","types":["rdf:Item"]},
                        {"schema":"entry","types":["rdf:Entry"]}]}"#,
    );
    folder.write("Alpha.md", "---\nowner:\n---\nAlpha\n");
    let got = folder.coverage();
    assert_eq!((got.properties.total, names(&got.properties)), (0, vec![]));
    assert_eq!(names(&got.types), vec![("entry", 1)]);
    assert!(
        got.types.missing[0]
            .problem
            .as_ref()
            .unwrap()
            .contains("item")
    );
}

#[test]
fn coverage_reports_a_bad_class_once() {
    let mut folder = Folder::new(&[]);
    folder.declare(
        "mapping.json",
        r#"{"subjects":[{"schema":"item","types":["nope:Item"]}]}"#,
    );
    folder.write("Alpha.md", "Alpha\n");
    folder.write("Bravo.md", "Bravo\n");
    let got = folder.coverage();
    let lines = got
        .left_out
        .iter()
        .filter(|line| line.contains("nope:Item"));
    assert_eq!(lines.count(), 1);
}
