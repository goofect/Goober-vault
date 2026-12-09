use notes_core::{index::Index, metadata::PropertyOrigin, vault::Vault};
use serde_json::Value;
use std::fs;

#[test]
fn inspector_fields_follow_schema_order_and_include_slot_metadata() {
    let vault_dir = tempfile::tempdir().unwrap();
    let schemas = vault_dir.path().join(".notes-app/schemas");
    fs::create_dir_all(&schemas).unwrap();
    fs::write(
        schemas.join("Alpha.schema.json"),
        r#"{
          "$id":"Alpha",
          "x-notes":{"match":[{"property":"group","equals":"Alpha"}]},
          "required":["status"],
          "properties":{
            "owner":{"type":"string","x-notes":{"prompt":true}},
            "status":{"type":"string"},
            "entry":{"type":"string","default":"Bravo","x-notes":{"prompt":true}},
            "group":{"type":"string"}
          }
        }"#,
    )
    .unwrap();
    fs::write(
        vault_dir.path().join("item.md"),
        "---\ngroup: Alpha\n---\nItem.\n",
    )
    .unwrap();
    let vault = Vault::open(vault_dir.path()).unwrap();
    let index_dir = tempfile::tempdir().unwrap();
    let (mut index, _) = Index::open(&index_dir.path().join("index.sqlite")).unwrap();
    index.sync(&vault).unwrap();

    let inspector = index
        .reader()
        .unwrap()
        .property_inspector("item.md", None, None)
        .unwrap();
    assert_eq!(
        inspector
            .fields
            .iter()
            .map(|field| field.key.as_str())
            .collect::<Vec<_>>(),
        ["owner", "status", "entry", "group"]
    );
    assert!(inspector.fields[0].prompt);
    assert!(inspector.fields[1].required);
    assert!(inspector.fields[2].prompt);
    assert!(inspector.properties.iter().any(|property| {
        property.key == "entry"
            && property.value == Some(Value::from("Bravo"))
            && property.origin == PropertyOrigin::Default
    }));
    assert!(inspector.diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "required_property" && diagnostic.key.as_deref() == Some("status")
    }));
    assert!(!inspector.diagnostics.iter().any(|diagnostic| {
        diagnostic.key.as_deref() == Some("owner") && diagnostic.code == "required_property"
    }));
}
