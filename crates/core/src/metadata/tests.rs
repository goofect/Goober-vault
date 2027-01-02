use super::*;
use crate::catalog::Catalog;
use crate::vault::Vault;

#[test]
fn glob_segments_backtrack_to_the_last_suffix_match() {
    assert!(glob_match("*.md", "a.md.md"));
    assert!(glob_match("notes/*-draft*.md", "notes/x-draft-2-draft.md"));
    assert!(glob_match("Group/**", "Group/a/b.md"));
    assert!(glob_match("a*b", "ab"));
    assert!(!glob_match("a*b", "abc"));
    assert!(!glob_match("*.md", "a/b.md"));
    assert!(!glob_match("Group", "Group/a.md"));
}

fn patched(source: &str, key: &str, patch: PropertyPatch) -> Result<String> {
    let analysis = analyze(source);
    let ids = Vec::new();
    let metadata = extract_properties(source, &analysis, &ids);
    patch_source(
        source,
        &analysis,
        &ids,
        &metadata,
        &PropertyTarget::File,
        key,
        &patch,
    )
}

#[test]
fn inline_span_brackets_are_balanced() {
    for (source, value) in [
        ("[group:: [[Beta]]]\n", "[[Beta]]"),
        ("(group:: a (b) c)\n", "a (b) c"),
    ] {
        let metadata = extract_properties(source, &analyze(source), &[]);
        assert_eq!(metadata.properties[0].value, Value::String(value.into()));
        let span = metadata.properties[0].value_span.as_ref().unwrap();
        assert_eq!(&source[span.start as usize..span.end as usize], value);
    }
}

#[test]
fn list_marker_is_not_part_of_a_line_property_key() {
    let source = "- due:: x\n  - owner:: y\n1. group:: z\n";
    let analysis = analyze(source);
    let ids = (0..analysis.blocks.len())
        .map(|i| format!("b{i}"))
        .collect::<Vec<_>>();
    let metadata = extract_properties(source, &analysis, &ids);
    let keys = metadata
        .properties
        .iter()
        .map(|p| p.key.as_str())
        .collect::<Vec<_>>();
    assert_eq!(keys, ["due", "owner", "group"]);
    let blocks = metadata
        .properties
        .iter()
        .map(|p| analysis.blocks[p.block_ordinal.unwrap() as usize].line_start)
        .collect::<Vec<_>>();
    assert_eq!(blocks, [1, 2, 3], "each item owns its own line");

    // Removing a property keeps the bullet that nested items hang from.
    let target = PropertyTarget::Block(metadata.properties[0].block_id.clone().unwrap());
    let patch = PropertyPatch::Remove;
    let output = patch_source(source, &analysis, &ids, &metadata, &target, "due", &patch);
    assert_eq!(output.unwrap(), "- \n  - owner:: y\n1. group:: z\n");
}

#[test]
fn quoted_and_punctuated_front_matter_keys_are_visible() {
    let source = "---\n\"my key\": a\n'it''s': b\na.b: c\n---\n";
    let metadata = extract_properties(source, &analyze(source), &[]);
    let keys = metadata
        .properties
        .iter()
        .map(|p| p.key.as_str())
        .collect::<Vec<_>>();
    assert_eq!(keys, ["my key", "it's", "a.b"]);
    for key in keys {
        let add = PropertyPatch::Add(Value::String("z".into()));
        assert!(
            patched(source, key, add).is_err(),
            "{key} would be duplicated"
        );
    }
}

#[test]
fn code_creates_no_properties() {
    for source in [
        "- item\n\n  ```\n  key:: v\n  [other:: v]\n  ```\n",
        "- ```\n  key:: v\n  ```\n",
        "> ```\n> [key:: v]\n> ```\n",
        "Text `[key:: v]` here.\n",
        "- a\n  - nested `(key:: v)` here\n",
        "> quoted `[key:: v]`\n",
        "Text `open\nkey:: v\nclose` end.\n",
        "| a |\n| - |\n| `[key:: v]` |\n",
    ] {
        let metadata = extract_properties(source, &analyze(source), &[]);
        assert!(metadata.properties.is_empty(), "{source:?}");
    }
    // Code in a value or beside a property does not hide it.
    let source = "key:: `v`\n\n`x` [other:: y]\n";
    let metadata = extract_properties(source, &analyze(source), &[]);
    assert_eq!(metadata.properties.len(), 2);
}

#[test]
fn a_list_wrapper_is_not_a_property_scope() {
    let source = "# Alpha\n\n- due:: x\n";
    let analysis = analyze(source);
    let ids = (0..analysis.blocks.len())
        .map(|i| format!("b{i}"))
        .collect::<Vec<_>>();
    let metadata = extract_properties(source, &analysis, &ids);
    let owner = &analysis.blocks[metadata.properties[0].block_ordinal.unwrap() as usize];
    assert_eq!(owner.kind, "list_item");
    let parent = &analysis.blocks[owner.parent_ordinal.unwrap() as usize];
    assert_eq!(parent.kind, "heading");
}

#[test]
fn a_list_item_is_written_so_it_reads_back_as_itself() {
    for source in [
        "- a\n  key:: [\"[[Alpha]]\"]\n",
        "---\nkey: [\"[[Alpha]]\"]\n---\n",
    ] {
        for (index, item) in [(1, "[[Beta]]"), (1, "a, b"), (0, "[[Beta]]")] {
            let analysis = analyze(source);
            let ids = (0..analysis.blocks.len())
                .map(|i| format!("b{i}"))
                .collect::<Vec<_>>();
            let metadata = extract_properties(source, &analysis, &ids);
            let target = metadata.properties[0]
                .block_id
                .clone()
                .map_or(PropertyTarget::File, PropertyTarget::Block);
            let patch = PropertyPatch::SetListItem(ListItemPatch {
                index,
                value: Value::from(item),
            });
            let output =
                patch_source(source, &analysis, &ids, &metadata, &target, "key", &patch).unwrap();
            let value = &extract_properties(&output, &analyze(&output), &[]).properties[0].value;
            assert_eq!(value[index], Value::from(item), "{output:?}");
        }
    }
}

#[test]
fn property_batch_updates_multiple_root_fields_as_one_patch() {
    let source = "---\nstatus: Alpha # keep\n---\nBody\n";
    let output = patched(
        source,
        "",
        PropertyPatch::Batch(vec![
            PropertyPatchEntry {
                key: "status".into(),
                operation: PropertyPatchOperation::Set(Value::String("Bravo".into())),
            },
            PropertyPatchEntry {
                key: "owner".into(),
                operation: PropertyPatchOperation::Add(Value::String("Alpha".into())),
            },
        ]),
    )
    .unwrap();
    assert_eq!(
        output,
        "---\nstatus: Bravo # keep\nowner: Alpha\n---\nBody\n"
    );

    let rejected = patched(
        source,
        "",
        PropertyPatch::Batch(vec![
            PropertyPatchEntry {
                key: "owner".into(),
                operation: PropertyPatchOperation::Add(Value::String("Alpha".into())),
            },
            PropertyPatchEntry {
                key: "status".into(),
                operation: PropertyPatchOperation::Add(Value::String("Bravo".into())),
            },
        ]),
    );
    assert!(rejected.is_err(), "a failing entry rejects the whole batch");
}

#[test]
fn property_batch_preserves_untouched_list_item_text() {
    let source = "---\nentries:\n  - first # keep first\n  - untouched # keep this\n  - removed\n---\nBody\n";
    let output = patched(
        source,
        "",
        PropertyPatch::Batch(vec![
            PropertyPatchEntry {
                key: "entries".into(),
                operation: PropertyPatchOperation::SetListItem(ListItemPatch {
                    index: 0,
                    value: Value::String("changed".into()),
                }),
            },
            PropertyPatchEntry {
                key: "entries".into(),
                operation: PropertyPatchOperation::SetListItem(ListItemPatch {
                    index: 3,
                    value: Value::String("added".into()),
                }),
            },
            PropertyPatchEntry {
                key: "entries".into(),
                operation: PropertyPatchOperation::RemoveListItem(2),
            },
        ]),
    )
    .unwrap();

    assert_eq!(
        output,
        "---\nentries:\n  - changed # keep first\n  - untouched # keep this\n  - added\n---\nBody\n"
    );
}

fn front_matter(note: &str) -> Yaml {
    let body = note.strip_prefix("---\n").expect("front matter");
    let end = body.find("\n---").expect("closing fence");
    yaml_rust2::YamlLoader::load_from_str(&body[..end])
        .unwrap_or_else(|e| panic!("invalid YAML {e:?}: {note:?}"))
        .remove(0)
}

fn extracted(
    block_id: Option<&str>,
    key: &str,
    value: Value,
    value_type: PropertyType,
) -> ExtractedProperty {
    ExtractedProperty {
        block_id: block_id.map(str::to_string),
        block_ordinal: None,
        key: key.into(),
        origin: if block_id.is_some() {
            PropertyOrigin::Line
        } else {
            PropertyOrigin::Frontmatter
        },
        value_type,
        value,
        value_span: None,
        remove_span: ByteSpan { start: 0, end: 0 },
        conflicted: false,
    }
}

fn schema_with_field(key: &str, field: Value) -> ResolvedSchema {
    let mut fields = serde_json::Map::new();
    fields.insert(key.to_string(), field);
    SchemaRegistry::from_json_documents([(
        "rule".into(),
        serde_json::json!({
            "$id":"rule",
            "x-notes":{"match":[{"folder":"**"}]},
            "properties": Value::Object(fields)
        }),
    )])
    .resolve("A.md", &[])
}

#[test]
fn set_replaces_the_whole_multi_line_value() {
    let cases = [
        "---\ntags:\n  - a\n  - b\nother: 1\n---\nbody\n",
        "---\ntags:\n- a\n- b\nother: 1\n---\nbody\n",
        "---\ntags: |\n  line one\n  line two\nother: 1\n---\nbody\n",
        "---\ntags: >-\n  folded\n  text\nother: 1\n---\nbody\n",
        "---\ntags: [a,\n  b]\nother: 1\n---\nbody\n",
        "---\ntags: \"wrapped\n  quote\"\nother: 1\n---\nbody\n",
        "---\ntags:\n  nested: 1\n  deeper:\n    x: 2\nother: 1\n---\nbody\n",
    ];
    for source in cases {
        let out = patched(
            source,
            "tags",
            PropertyPatch::Set(Value::String("new".into())),
        )
        .unwrap_or_else(|e| panic!("{source:?}: {e}"));
        let yaml = front_matter(&out);
        assert_eq!(yaml["tags"].as_str(), Some("new"), "{out:?}");
        assert_eq!(yaml["other"].as_i64(), Some(1), "{out:?}");
        assert!(out.ends_with("---\nbody\n"), "{out:?}");
    }
}

#[test]
fn removing_the_only_property_leaves_the_body_readable() {
    for newline in ["\n", "\r\n"] {
        for bom in ["", "\u{feff}"] {
            let note = |text: &str| format!("{bom}{}", text.replace('\n', newline));
            let body = "first part #topic\n\n---\n\nsecond part\n";
            let source = note(&format!("---\nowner: me\n---\n{body}"));
            let output = patched(&source, "owner", PropertyPatch::Remove).unwrap();
            assert_eq!(output, note(&format!("---\n---\n{body}")));
            let analysis = analyze(&output);
            assert_eq!(analysis.tags.len(), 1, "{output:?}");
            assert_eq!(analysis.blocks[0].kind, "paragraph");
            // The empty block still takes a property.
            let value = PropertyPatch::Add(Value::String("me".into()));
            assert_eq!(patched(&output, "owner", value).unwrap(), source);
        }
    }
}

#[test]
fn a_property_line_after_an_empty_front_matter_block_belongs_to_its_block() {
    let source = "---\n---\nstatus:: open\n\n---\n";
    let analysis = analyze(source);
    let ids = (0..analysis.blocks.len())
        .map(|i| format!("b{i}"))
        .collect::<Vec<_>>();
    let metadata = extract_properties(source, &analysis, &ids);
    assert_eq!(metadata.properties[0].block_id.as_deref(), Some("b0"));
}

#[test]
fn a_fence_inside_a_text_value_does_not_end_the_front_matter() {
    for newline in ["\n", "\r\n", "\r"] {
        let note = |text: &str| text.replace('\n', newline);
        let source = note("---\nnote: |\n  a\n  ---\n  b\nowner: Alpha\n---\nEntry.\n");
        let metadata = extract_properties(&source, &analyze(&source), &["b0".into()]);
        let keys = metadata
            .properties
            .iter()
            .map(|property| property.key.as_str())
            .collect::<Vec<_>>();
        assert_eq!(keys, ["note", "owner"], "{source:?}");
        let value = PropertyPatch::Add(Value::String("open".into()));
        assert_eq!(
            patched(&source, "status", value).unwrap(),
            note("---\nnote: |\n  a\n  ---\n  b\nowner: Alpha\nstatus: open\n---\nEntry.\n")
        );
    }
}

#[test]
fn text_the_parser_shows_as_body_holds_no_front_matter_properties() {
    for source in [
        "--- \nowner: Alpha\n---\nEntry.\n",
        "---\nowner: Alpha\n--- \nEntry.\n",
    ] {
        let analysis = analyze(source);
        assert!(analysis.frontmatter.is_none(), "{source:?}");
        let ids = (0..analysis.blocks.len())
            .map(|i| format!("b{i}"))
            .collect::<Vec<_>>();
        let metadata = extract_properties(source, &analysis, &ids);
        assert!(metadata.properties.is_empty(), "{source:?}");
    }
}

#[test]
fn remove_takes_every_line_of_the_value() {
    let cases = [
        "---\ntags:\n  - a\n  - b\nother: 1\n---\nbody\n",
        "---\ntags:\n- a\n- b\nother: 1\n---\nbody\n",
        "---\ntags: |\n  one\n\n  two\nother: 1\n---\nbody\n",
        "---\ntags:\n  nested: 1\n  deeper:\n    x: 2\nother: 1\n---\nbody\n",
    ];
    for source in cases {
        let out = patched(source, "tags", PropertyPatch::Remove).unwrap();
        assert_eq!(out, "---\nother: 1\n---\nbody\n", "{source:?}");
    }
}

#[test]
fn multi_line_values_are_read_whole() {
    let source = "---\ntags:\n  - a\n  - b\n---\n";
    let analysis = analyze(source);
    let metadata = extract_properties(source, &analysis, &[]);
    assert_eq!(metadata.properties[0].value, serde_json::json!(["a", "b"]));
}

#[test]
fn set_on_a_blank_value_writes_after_the_colon() {
    let out = patched(
        "---\nfield_state:\nother: 1\n---\n",
        "field_state",
        PropertyPatch::Set(Value::String("done".into())),
    )
    .unwrap();
    assert_eq!(out, "---\nfield_state: done\nother: 1\n---\n");
    let out = patched(
        "---\nfield_state: # pending\n---\n",
        "field_state",
        PropertyPatch::Set(Value::String("done".into())),
    )
    .unwrap();
    assert_eq!(front_matter(&out)["field_state"].as_str(), Some("done"));
}

#[test]
fn strings_are_written_plain_unless_yaml_would_misread_them() {
    let note = |value: &str| {
        patched(
            "---\nk: old\n---\n",
            "k",
            PropertyPatch::Set(Value::String(value.into())),
        )
        .unwrap()
    };
    assert_eq!(note("done"), "---\nk: done\n---\n");
    assert_eq!(note("two words"), "---\nk: two words\n---\n");
    assert_eq!(note("2024-01-31"), "---\nk: 2024-01-31\n---\n");
    for tricky in [
        "",
        "true",
        "No",
        "null",
        "~",
        "42",
        "1.5",
        "0x1f",
        "a: b",
        "a #b",
        "[[Note]]",
        "- x",
        "@at",
        "# h",
        "trailing ",
        " leading",
        "multi\nline",
        "tab\there",
    ] {
        let out = note(tricky);
        assert_eq!(
            front_matter(&out)["k"].as_str(),
            Some(tricky),
            "{tricky:?} -> {out:?}"
        );
    }
}

#[test]
fn setting_the_value_it_already_has_changes_no_bytes() {
    for source in [
        "---\nk: \"quoted\"\n---\n",
        "---\nk: 'single'   # note\n---\n",
        "---\nk: 007\n---\n",
        "---\nk:\n  - a\n---\n",
    ] {
        let analysis = analyze(source);
        let metadata = extract_properties(source, &analysis, &[]);
        let value = metadata.properties[0].value.clone();
        assert_eq!(
            patched(source, "k", PropertyPatch::Set(value)).unwrap(),
            source
        );
    }
}

#[test]
fn setting_one_flow_list_item_preserves_every_other_byte_and_type() {
    let source = "---\nentries: [\"keep as written\", old, true] # keep list note\n---\nBody.\n";
    let changed = patched(
        source,
        "entries",
        PropertyPatch::SetListItem(ListItemPatch {
            index: 1,
            value: Value::from(3),
        }),
    )
    .expect("a flow-list scalar can be patched by its item span");
    assert_eq!(
        changed,
        "---\nentries: [\"keep as written\", 3, true] # keep list note\n---\nBody.\n"
    );
    assert_eq!(front_matter(&changed)["entries"][1].as_i64(), Some(3));
}

#[test]
fn setting_one_block_list_item_preserves_other_items_and_inline_comments() {
    let source = "---\nentries:\n  - \"[[Alpha]]\"\n  - old # keep item note\n---\nBody.\n";
    let changed = patched(
        source,
        "entries",
        PropertyPatch::SetListItem(ListItemPatch {
            index: 1,
            value: Value::String("[[Bravo]]".into()),
        }),
    )
    .expect("a block-list scalar can be patched by its item span");
    assert_eq!(
        changed,
        "---\nentries:\n  - \"[[Alpha]]\"\n  - \"[[Bravo]]\" # keep item note\n---\nBody.\n"
    );
    assert_eq!(
        front_matter(&changed)["entries"][1].as_str(),
        Some("[[Bravo]]")
    );
}

#[test]
fn list_item_patch_rejects_an_invalid_index_without_changing_the_source() {
    let source = "---\nentries: [one, two]\n---\nBody.\n";
    assert!(
        patched(
            source,
            "entries",
            PropertyPatch::SetListItem(ListItemPatch {
                index: 3,
                value: Value::String("three".into()),
            }),
        )
        .is_err()
    );
    assert_eq!(
        patched(
            source,
            "entries",
            PropertyPatch::SetListItem(ListItemPatch {
                index: 0,
                value: Value::String("one".into()),
            })
        )
        .unwrap(),
        source
    );
}

#[test]
fn list_item_patch_appends_to_a_flow_list_without_rewriting_existing_items() {
    let source = "---\nentries: [\"keep as written\", old] # keep list note\n---\nBody.\n";
    let changed = patched(
        source,
        "entries",
        PropertyPatch::SetListItem(ListItemPatch {
            index: 2,
            value: Value::String("next".into()),
        }),
    )
    .expect("an item at the list length is appended by its source span");
    assert_eq!(
        changed,
        "---\nentries: [\"keep as written\", old, next] # keep list note\n---\nBody.\n"
    );
    assert_eq!(
        front_matter(&changed)["entries"][0].as_str(),
        Some("keep as written")
    );
    assert_eq!(front_matter(&changed)["entries"][2].as_str(), Some("next"));
}

#[test]
fn list_item_patch_appends_when_a_quoted_item_contains_a_hash() {
    let source = "---\nentries: [\"keep # as text\", old]\n---\nBody.\n";
    let changed = patched(
        source,
        "entries",
        PropertyPatch::SetListItem(ListItemPatch {
            index: 2,
            value: Value::String("next".into()),
        }),
    )
    .expect("a hash inside a quoted item is not a YAML comment");
    assert_eq!(
        changed,
        "---\nentries: [\"keep # as text\", old, next]\n---\nBody.\n"
    );
}

#[test]
fn list_item_patch_appends_to_an_empty_flow_list() {
    let source = "---\nentries: []\n---\nBody.\n";
    let changed = patched(
        source,
        "entries",
        PropertyPatch::SetListItem(ListItemPatch {
            index: 0,
            value: Value::from(4),
        }),
    )
    .expect("the first list item can be added without replacing its property line");
    assert_eq!(changed, "---\nentries: [4]\n---\nBody.\n");
}

#[test]
fn list_item_patch_appends_to_a_block_list_and_preserves_existing_text() {
    let source = "---\nentries:\n  - \"keep as written\"\n  - old # keep item note\n---\nBody.\n";
    let changed = patched(
        source,
        "entries",
        PropertyPatch::SetListItem(ListItemPatch {
            index: 2,
            value: Value::from(4),
        }),
    )
    .expect("a block-list item is inserted after the last source line");
    assert_eq!(
        changed,
        "---\nentries:\n  - \"keep as written\"\n  - old # keep item note\n  - 4\n---\nBody.\n"
    );
}

#[test]
fn list_item_patch_uses_the_source_line_ending_when_appending_to_a_block_list() {
    let source = "---\r\nentries:\r\n  - old\r\n---\r\nBody.\r\n";
    let changed = patched(
        source,
        "entries",
        PropertyPatch::SetListItem(ListItemPatch {
            index: 1,
            value: Value::String("next".into()),
        }),
    )
    .expect("new block items use the file's dominant line ending");
    assert_eq!(
        changed,
        "---\r\nentries:\r\n  - old\r\n  - next\r\n---\r\nBody.\r\n"
    );
}

#[test]
fn list_item_patch_refuses_a_flow_list_with_comments_when_appending() {
    let source = "---\nentries: [one, # keep this note\n  two]\n---\nBody.\n";
    assert!(
        patched(
            source,
            "entries",
            PropertyPatch::SetListItem(ListItemPatch {
                index: 2,
                value: Value::String("next".into()),
            }),
        )
        .is_err()
    );
    assert_eq!(
        source,
        "---\nentries: [one, # keep this note\n  two]\n---\nBody.\n"
    );
}

#[test]
fn list_item_removal_preserves_other_flow_items_byte_for_byte() {
    let source = "---\nentries: [\"keep as written\", old, true] # keep list note\n---\nBody.\n";
    let changed = patched(source, "entries", PropertyPatch::RemoveListItem(1))
        .expect("one flow-list item can be removed by its source span");
    assert_eq!(
        changed,
        "---\nentries: [\"keep as written\", true] # keep list note\n---\nBody.\n"
    );
}

#[test]
fn list_item_removal_preserves_other_block_items_and_removes_its_inline_comment() {
    let source = "---\nentries:\n  - \"keep as written\"\n  - old # remove with this item\n  - true\n---\nBody.\n";
    let changed = patched(source, "entries", PropertyPatch::RemoveListItem(1))
        .expect("a block-list row and its inline comment are removed together");
    assert_eq!(
        changed,
        "---\nentries:\n  - \"keep as written\"\n  - true\n---\nBody.\n"
    );
}

#[test]
fn removing_the_last_block_item_keeps_an_empty_list_value() {
    let source = "---\nentries:\n  - old # remove this item\n---\nBody.\n";
    let changed = patched(source, "entries", PropertyPatch::RemoveListItem(0))
        .expect("the final block item becomes an explicit empty list");
    assert_eq!(changed, "---\nentries:\n  []\n---\nBody.\n");
    assert!(
        front_matter(&changed)["entries"]
            .as_vec()
            .is_some_and(Vec::is_empty)
    );
}

#[test]
fn removing_the_last_item_of_an_unindented_list_keeps_the_front_matter_valid() {
    for newline in ["\n", "\r\n"] {
        for bom in ["", "\u{feff}"] {
            for key in ["tags", "aliases", "group"] {
                let source = format!("---\n{key}:\n- x\nowner: me\n---\nbody\n");
                let source = format!("{bom}{}", source.replace('\n', newline));
                let output = patched(&source, key, PropertyPatch::RemoveListItem(0)).unwrap();
                let expected = format!("---\n{key}:\n  []\nowner: me\n---\nbody\n");
                assert_eq!(output, format!("{bom}{}", expected.replace('\n', newline)));
                let lf = output.trim_start_matches('\u{feff}').replace("\r\n", "\n");
                assert_eq!(front_matter(&lf)["owner"].as_str(), Some("me"));
                assert_eq!(front_matter(&lf)[key].as_vec().map(Vec::len), Some(0));
                // The emptied list is still a list that takes items.
                let item = ListItemPatch {
                    index: 0,
                    value: Value::String("y".into()),
                };
                let again = patched(&output, key, PropertyPatch::SetListItem(item)).unwrap();
                let again = again.trim_start_matches('\u{feff}').replace("\r\n", "\n");
                assert_eq!(front_matter(&again)[key][0].as_str(), Some("y"));
            }
        }
    }
}

#[test]
fn a_front_matter_patch_that_breaks_the_yaml_or_changes_another_property_is_refused() {
    let two = |value: &str| PropertyPatch::Set(Value::String(value.into()));
    for (source, key, patch) in [
        // The alias would be left without its anchor.
        ("---\na: &n 1\nb: *n\n---\n", "a", PropertyPatch::Remove),
        ("---\na: &n 1\nb: *n\n---\n", "a", two("2")),
        // Still valid YAML, but `c` would silently take the other anchor.
        (
            "---\na: &n 1\nb: &n 2\nc: *n\n---\n",
            "b",
            PropertyPatch::Remove,
        ),
        // A sequence cannot take a key.
        (
            "---\n- a\n---\nbody\n",
            "k",
            PropertyPatch::Add(Value::Bool(true)),
        ),
    ] {
        for source in [source.to_string(), source.replace('\n', "\r\n")] {
            let result = patched(&source, key, patch.clone());
            assert!(
                matches!(result, Err(Error::UnsafePatch(_))),
                "{source:?} {patch:?} gave {result:?}"
            );
        }
    }
    // Front matter that already does not parse can still be edited line by line.
    let broken = "---\na: [\nb: 1\n---\n";
    let output = patched(broken, "b", PropertyPatch::Set(Value::from(2))).unwrap();
    assert_eq!(output, "---\na: [\nb: 2\n---\n");
}

#[test]
fn a_front_matter_patch_is_accepted_when_the_body_holds_properties() {
    let source = "---\nowner: me\n---\n# Alpha\n\nstatus:: open\n\n- [due:: x] item\n";
    let analysis = analyze(source);
    let ids = (0..analysis.blocks.len())
        .map(|i| format!("b{i}"))
        .collect::<Vec<_>>();
    let metadata = extract_properties(source, &analysis, &ids);
    for patch in [
        PropertyPatch::Remove,
        PropertyPatch::Set(Value::String("you".into())),
    ] {
        let target = PropertyTarget::File;
        patch_source(source, &analysis, &ids, &metadata, &target, "owner", &patch).unwrap();
    }
}

#[test]
fn list_item_removal_refuses_flow_comments_and_anchored_items() {
    for (source, key) in [
        (
            "---\nentries: [one, # keep this note\n  two]\n---\n",
            "entries",
        ),
        ("---\nentries: [&base old, *base]\n---\n", "entries"),
    ] {
        assert!(patched(source, key, PropertyPatch::RemoveListItem(0)).is_err());
    }
}

#[test]
fn list_item_patch_refuses_to_remove_a_shared_anchor() {
    let source = "---\nentries: [&base old, *base]\n---\nBody.\n";
    assert!(
        patched(
            source,
            "entries",
            PropertyPatch::SetListItem(ListItemPatch {
                index: 0,
                value: Value::String("new".into()),
            }),
        )
        .is_err()
    );
}

#[test]
fn frontmatter_span_patching_preserves_the_d46_lossless_yaml_corpus() {
    let source = "---\n# keep this comment\ntarget: old # keep inline comment\nquoted: \"keep quoting\"\nflow: {first: one, second: two}\nbase: &base anchored\nalias: *base\ncustom: !custom tagged\n\nother: last\n---\nBody stays byte-for-byte.\n";
    let no_op = patched(
        source,
        "target",
        PropertyPatch::Set(Value::String("old".into())),
    )
    .expect("no-op patch remains safe");
    assert_eq!(no_op, source);

    let changed = patched(
        source,
        "target",
        PropertyPatch::Set(Value::String("replacement".into())),
    )
    .expect("a scalar value span can be patched without serializing the document");
    assert_eq!(
        changed,
        source.replacen("target: old", "target: replacement", 1)
    );
    for preserved in [
        "# keep this comment",
        "# keep inline comment",
        "quoted: \"keep quoting\"",
        "flow: {first: one, second: two}",
        "base: &base anchored",
        "alias: *base",
        "custom: !custom tagged",
        "\n\nother: last",
        "Body stays byte-for-byte.",
    ] {
        assert!(
            changed.contains(preserved),
            "lost corpus bytes: {preserved}"
        );
    }
}

#[test]
fn extracts_typed_values_and_flags_duplicate_scope_keys() {
    let source = "---\nfield_text: Example\nfield_count: 3\n---\n# H\nfield_state:: open\nfield_state:: done\nText [field_rank:: high]";
    let analysis = analyze(source);
    let metadata = extract_properties(
        source,
        &analysis,
        &["id1".into(), "id2".into(), "id3".into(), "id4".into()],
    );
    assert!(
        metadata
            .properties
            .iter()
            .any(|p| p.key == "field_count" && p.value_type == PropertyType::Number)
    );
    assert!(
        metadata
            .properties
            .iter()
            .filter(|p| p.key == "field_state")
            .all(|p| p.conflicted)
    );
    assert!(
        metadata
            .properties
            .iter()
            .any(|p| p.origin == PropertyOrigin::Span && p.key == "field_rank")
    );
}

#[test]
fn heading_property_paragraph_attachment_obeys_blank_and_block_boundaries() {
    let cases = [
        ("# Alpha\nstatus:: Alpha\nowner:: Bravo\n", true),
        ("# Alpha\n\nstatus:: Alpha\nowner:: Bravo\n", true),
        ("# Alpha\n\n\nstatus:: Alpha\n", false),
        ("# Alpha\n---\nstatus:: Alpha\n", false),
        ("# Alpha\n- item\n\nstatus:: Alpha\n", false),
        ("# Alpha\nText\n\nstatus:: Alpha\n", false),
    ];

    for (source, attaches_to_heading) in cases {
        let analysis = analyze(source);
        let ids: Vec<_> = analysis
            .blocks
            .iter()
            .map(|block| format!("block-{}", block.ordinal))
            .collect();
        let heading = analysis
            .blocks
            .iter()
            .find(|block| block.kind == "heading")
            .unwrap();
        let property_offset = source.find("status::").unwrap();
        let property_block = block_for_offset(&analysis, property_offset).unwrap();
        let metadata = extract_properties(source, &analysis, &ids);
        let expected_scope = if attaches_to_heading {
            heading.ordinal
        } else {
            property_block.ordinal
        };

        let properties: Vec<_> = metadata
            .properties
            .iter()
            .filter(|property| matches!(property.key.as_str(), "status" | "owner"))
            .collect();
        assert_eq!(
            properties.len(),
            if source.contains("owner::") { 2 } else { 1 }
        );
        assert!(
            properties
                .iter()
                .all(|property| { property.block_ordinal == Some(expected_scope) }),
            "unexpected property scope for {source:?}"
        );
    }
}

#[test]
fn schema_match_precedence_and_validation_are_stable() {
    let docs = vec![
        (
            "folder".into(),
            serde_json::json!({"$id":"folder","x-notes":{"match":[{"folder":"fixtures/**"}]},"properties":{"field_number":{"type":"integer","minimum":1,"maximum":5}}}),
        ),
        (
            "tag".into(),
            serde_json::json!({"$id":"tag","x-notes":{"match":[{"tag":"fixture_tag"}]},"properties":{"field_state":{"enum":["first"]}}}),
        ),
        (
            "property".into(),
            serde_json::json!({"$id":"property","x-notes":{"match":[{"property":"fixture_class","equals":"fixture_value"}]},"properties":{"field_state":{"enum":["second"]}}}),
        ),
    ];
    let registry = SchemaRegistry::from_json_documents(docs);
    let mut metadata = Metadata::default();
    metadata.properties.push(ExtractedProperty {
        block_id: None,
        block_ordinal: None,
        key: "fixture_class".into(),
        origin: PropertyOrigin::Frontmatter,
        value_type: PropertyType::Text,
        value: Value::String("fixture_value".into()),
        value_span: None,
        remove_span: ByteSpan { start: 0, end: 0 },
        conflicted: false,
    });
    metadata.properties.push(ExtractedProperty {
        block_id: None,
        block_ordinal: None,
        key: "tags".into(),
        origin: PropertyOrigin::Frontmatter,
        value_type: PropertyType::List,
        value: serde_json::json!(["fixture_tag"]),
        value_span: None,
        remove_span: ByteSpan { start: 0, end: 0 },
        conflicted: false,
    });
    metadata.properties.push(ExtractedProperty {
        block_id: None,
        block_ordinal: None,
        key: "field_number".into(),
        origin: PropertyOrigin::Frontmatter,
        value_type: PropertyType::Number,
        value: Value::from(8),
        value_span: None,
        remove_span: ByteSpan { start: 0, end: 0 },
        conflicted: false,
    });
    let schema = registry.resolve("fixtures/One.md", &metadata.properties);
    assert_eq!(schema.matched, vec!["property", "tag", "folder"]);
    assert!(
        registry
            .validate(&schema, &metadata)
            .iter()
            .any(|d| d.code == "property_range")
    );
}

#[test]
fn exclusive_numeric_bounds_reject_the_boundary_values() {
    let registry = SchemaRegistry::from_json_documents([(
        "Alpha".into(),
        serde_json::json!({
            "$id":"Alpha",
            "x-notes":{"match":[{"folder":"**"}]},
            "properties":{"item":{"type":"number","exclusiveMinimum":1,"exclusiveMaximum":5}}
        }),
    )]);

    for (value, invalid) in [(1, true), (2, false), (5, true)] {
        let metadata = Metadata {
            properties: vec![ExtractedProperty {
                block_id: None,
                block_ordinal: None,
                key: "item".into(),
                origin: PropertyOrigin::Frontmatter,
                value_type: PropertyType::Number,
                value: Value::from(value),
                value_span: None,
                remove_span: ByteSpan { start: 0, end: 0 },
                conflicted: false,
            }],
            diagnostics: Vec::new(),
        };
        let schema = registry.resolve("Alpha.md", &metadata.properties);
        let has_range_diagnostic = registry
            .validate(&schema, &metadata)
            .iter()
            .any(|diagnostic| diagnostic.code == "property_range");
        assert_eq!(has_range_diagnostic, invalid, "value {value}");
    }
}

#[test]
fn lone_cr_files_yield_the_same_properties_as_lf_files() {
    let lf = "---\nalpha: 1\n---\n# Topic\n\nbeta:: 2\ngamma:: 3\n\n## Entry\n\ndelta:: 4\nplain words\n";
    let read = |source: String| {
        extract_properties(&source, &analyze(&source), &[])
            .properties
            .into_iter()
            .map(|p| (p.key, p.value, p.block_ordinal))
            .collect::<Vec<_>>()
    };
    assert_eq!(read(lf.replace('\n', "\r")), read(lf.to_string()));
}

#[test]
fn pattern_and_format_report_values_that_do_not_match() {
    let registry = SchemaRegistry::from_json_documents([(
        "Alpha".into(),
        serde_json::json!({
            "$id":"Alpha",
            "x-notes":{"match":[{"folder":"**"}]},
            "properties":{
                "code":{"type":"string","pattern":"^a[0-9]+$"},
                "contact":{"type":"string","format":"email"},
                "link":{"type":"string","format":"uri"},
                "day":{"type":"string","format":"date"},
                "at":{"type":"string","format":"date-time"},
                "odd":{"type":"string","pattern":"(?=x)"}
            }
        }),
    )]);
    let check = |key: &str, value: &str| {
        let source = format!("---\n{key}: \"{value}\"\n---\n");
        let metadata = extract_properties(&source, &analyze(&source), &[]);
        let schema = registry.resolve("Alpha.md", &metadata.properties);
        registry
            .validate(&schema, &metadata)
            .into_iter()
            .map(|diagnostic| diagnostic.code)
            .filter(|code| code == "property_pattern" || code == "property_format")
            .collect::<Vec<_>>()
    };
    for (key, good, bad) in [
        ("code", "a12", "b12"),
        ("contact", "item@example.org", "item.example.org"),
        ("link", "https://example.org/a", "example.org/a"),
        ("day", "2026-02-28", "2026-02-30"),
        ("at", "2026-02-28T10:30", "2026-02-28T25:30"),
    ] {
        assert!(check(key, good).is_empty(), "{key} {good}");
        assert_eq!(check(key, bad).len(), 1, "{key} {bad}");
    }
    assert!(check("odd", "y").is_empty());
    assert!(registry.diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "unsupported_schema_keyword_info"
            && diagnostic.message.contains("pattern")
    }));
}

#[test]
fn string_length_bounds_count_unicode_code_points() {
    let registry = SchemaRegistry::from_json_documents([(
        "Alpha".into(),
        serde_json::json!({
            "$id":"Alpha",
            "x-notes":{"match":[{"folder":"**"}]},
            "properties":{"item":{"type":"string","minLength":2,"maxLength":3}}
        }),
    )]);

    for (value, invalid) in [
        ("A", true),
        ("AB", false),
        ("éé", false),
        ("😀😀", false),
        ("ABCD", true),
    ] {
        let metadata = Metadata {
            properties: vec![ExtractedProperty {
                block_id: None,
                block_ordinal: None,
                key: "item".into(),
                origin: PropertyOrigin::Frontmatter,
                value_type: PropertyType::Text,
                value: Value::String(value.into()),
                value_span: None,
                remove_span: ByteSpan { start: 0, end: 0 },
                conflicted: false,
            }],
            diagnostics: Vec::new(),
        };
        let schema = registry.resolve("Alpha.md", &metadata.properties);
        let has_length_diagnostic = registry
            .validate(&schema, &metadata)
            .iter()
            .any(|diagnostic| diagnostic.code == "property_length");
        assert_eq!(has_length_diagnostic, invalid, "value {value:?}");
    }
}

#[test]
fn schema_validation_reports_markdown_placements_that_do_not_fit_the_scope() {
    let registry = SchemaRegistry::from_json_documents([(
        "Alpha".into(),
        serde_json::json!({
            "$id":"Alpha",
            "x-notes":{"match":[{"folder":"**"}]},
            "properties":{
                "field_frontmatter":{"type":"string","x-notes":{"placement":"frontmatter"}},
                "field_inline":{"type":"string","x-notes":{"placement":"inline"}}
            }
        }),
    )]);
    let metadata = Metadata {
        properties: vec![
            ExtractedProperty {
                block_id: Some("block".into()),
                block_ordinal: Some(0),
                key: "field_frontmatter".into(),
                origin: PropertyOrigin::Line,
                value_type: PropertyType::Text,
                value: Value::String("value_a".into()),
                value_span: None,
                remove_span: ByteSpan { start: 0, end: 0 },
                conflicted: false,
            },
            ExtractedProperty {
                block_id: None,
                block_ordinal: None,
                key: "field_inline".into(),
                origin: PropertyOrigin::Frontmatter,
                value_type: PropertyType::Text,
                value: Value::String("value_b".into()),
                value_span: None,
                remove_span: ByteSpan { start: 0, end: 0 },
                conflicted: false,
            },
        ],
        diagnostics: Vec::new(),
    };
    let resolved = registry.resolve("item.md", &metadata.properties);
    let diagnostics = registry.validate(&resolved, &metadata);
    let invalid = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "placement_scope")
        .filter_map(|diagnostic| diagnostic.key.as_deref())
        .collect::<BTreeSet<_>>();
    assert_eq!(
        invalid,
        BTreeSet::from(["field_frontmatter", "field_inline"])
    );
}

#[test]
fn requires_if_shapes_evaluate_conditions_and_transitions_accept_object_form() {
    let registry = SchemaRegistry::from_json_documents([
        (
            "Alpha".into(),
            serde_json::json!({
                "$id":"Alpha",
                "x-notes":{
                    "match":[{"property":"fixture_class","equals":"value_item"}],
                    "shapes":[{
                        "requires_if":{
                            "when":"property(\"field_status\") == \"value_ready\"",
                            "require":["field_owner","field_source"]
                        }
                    },{
                        "exactly_one_of":["field_choice_a","field_choice_b"]
                    },{
                        "mutually_exclusive":["field_code_a","field_code_b"]
                    }],
                    "transitions":{
                        "field":"field_status",
                        "edges":[{
                            "from":"value_draft",
                            "to":"value_ready",
                            "guard":"property(\"field_owner\") != null",
                            "require_input":["field_source"]
                        }]
                    }
                },
                "properties":{"field_status":{"type":"string"}}
            }),
        ),
        (
            "Bravo".into(),
            serde_json::json!({
                "$id":"Bravo",
                "x-notes":{
                    "match":[{"property":"fixture_class","equals":"value_item"}],
                    "shapes":[{"disjoint_with":["Alpha"]}]
                }
            }),
        ),
    ]);
    let mut metadata = Metadata::default();
    metadata.properties.extend([
        ExtractedProperty {
            block_id: None,
            block_ordinal: None,
            key: "fixture_class".into(),
            origin: PropertyOrigin::Frontmatter,
            value_type: PropertyType::Text,
            value: Value::String("value_item".into()),
            value_span: None,
            remove_span: ByteSpan { start: 0, end: 0 },
            conflicted: false,
        },
        ExtractedProperty {
            block_id: None,
            block_ordinal: None,
            key: "field_status".into(),
            origin: PropertyOrigin::Frontmatter,
            value_type: PropertyType::Text,
            value: Value::String("value_ready".into()),
            value_span: Some(ByteSpan { start: 12, end: 23 }),
            remove_span: ByteSpan { start: 0, end: 0 },
            conflicted: false,
        },
        ExtractedProperty {
            block_id: None,
            block_ordinal: None,
            key: "field_code_a".into(),
            origin: PropertyOrigin::Frontmatter,
            value_type: PropertyType::Text,
            value: Value::String("value_a".into()),
            value_span: None,
            remove_span: ByteSpan { start: 0, end: 0 },
            conflicted: false,
        },
        ExtractedProperty {
            block_id: None,
            block_ordinal: None,
            key: "field_code_b".into(),
            origin: PropertyOrigin::Frontmatter,
            value_type: PropertyType::Text,
            value: Value::String("value_b".into()),
            value_span: None,
            remove_span: ByteSpan { start: 0, end: 0 },
            conflicted: false,
        },
    ]);

    let resolved = registry.resolve("item.md", &metadata.properties);
    assert_eq!(resolved.matched, ["Alpha", "Bravo"]);
    assert_eq!(resolved.transitions.len(), 1);
    let diagnostics = registry.validate(&resolved, &metadata);
    let missing = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "shape_requires_if")
        .collect::<Vec<_>>();
    assert_eq!(missing.len(), 2);
    assert_eq!(
        missing
            .iter()
            .filter_map(|diagnostic| diagnostic.key.as_deref())
            .collect::<BTreeSet<_>>(),
        BTreeSet::from(["field_owner", "field_source"])
    );
    assert!(diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "shape_exactly_one_of"
            && diagnostic.key.as_deref() == Some("field_choice_a")
    }));
    assert_eq!(
        diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "shape_mutually_exclusive")
            .count(),
        2
    );
    assert!(diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "shape_disjoint_with" && diagnostic.schema_id.as_deref() == Some("Bravo")
    }));
    assert!(
        diagnostics
            .iter()
            .all(|diagnostic| diagnostic.code != "transition_state")
    );
}

#[test]
fn shape_and_transition_expression_errors_are_reported_once_on_the_schema() {
    let registry = SchemaRegistry::from_json_documents([(
        "Alpha".into(),
        serde_json::json!({
            "$id":"Alpha",
            "x-notes":{
                "shapes":[{
                    "requires_if":{
                        "when":"missing_metric == 1",
                        "require":["field_owner"]
                    }
                }],
                "transitions":{
                    "field":"field_status",
                    "edges":[{
                        "from":"value_draft",
                        "to":"value_ready",
                        "guard":"unknown_count > 0"
                    }]
                }
            }
        }),
    )]);
    assert!(registry.diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "shape_condition_unavailable_name"
            && diagnostic.schema_id.as_deref() == Some("Alpha")
    }));
    assert!(registry.diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "transition_guard_unavailable_name"
            && diagnostic.schema_id.as_deref() == Some("Alpha")
    }));
    let resolved = registry.resolve("item.md", &[]);
    assert!(resolved.diagnostics.iter().all(|diagnostic| {
        diagnostic.code != "shape_condition_unavailable_name"
            && diagnostic.code != "transition_guard_unavailable_name"
    }));
}

#[test]
fn schema_selector_ties_are_broken_by_id_within_each_class() {
    let registry = SchemaRegistry::from_json_documents([
        (
            "z-folder".into(),
            serde_json::json!({"$id":"z-folder","x-notes":{"match":[{"folder":"fixtures/**"}]}}),
        ),
        (
            "z-tag".into(),
            serde_json::json!({"$id":"z-tag","x-notes":{"match":[{"tag":"fixture_tag"}]}}),
        ),
        (
            "z-property".into(),
            serde_json::json!({"$id":"z-property","x-notes":{"match":[{"property":"fixture_class","equals":"fixture_value"}]}}),
        ),
        (
            "a-folder".into(),
            serde_json::json!({"$id":"a-folder","x-notes":{"match":[{"folder":"**"}]}}),
        ),
        (
            "a-tag".into(),
            serde_json::json!({"$id":"a-tag","x-notes":{"match":[{"tag":"fixture_tag"}]}}),
        ),
        (
            "a-property".into(),
            serde_json::json!({"$id":"a-property","x-notes":{"match":[{"property":"fixture_class","equals":"fixture_value"}]}}),
        ),
    ]);
    let property = ExtractedProperty {
        block_id: None,
        block_ordinal: None,
        key: "fixture_class".into(),
        origin: PropertyOrigin::Frontmatter,
        value_type: PropertyType::Text,
        value: Value::String("fixture_value".into()),
        value_span: None,
        remove_span: ByteSpan { start: 0, end: 0 },
        conflicted: false,
    };
    let resolved =
        registry.resolve_with_tags("fixtures/One.md", &[property], &["fixture_tag".into()]);
    assert_eq!(
        resolved.matched,
        [
            "a-property",
            "z-property",
            "a-tag",
            "z-tag",
            "z-folder",
            "a-folder"
        ]
    );
}

#[test]
fn schema_link_annotations_keep_scalar_links_typed_as_links() {
    let registry = SchemaRegistry::from_json_documents([(
        "fixture".into(),
        serde_json::json!({
            "$id":"fixture",
            "x-notes":{"match":[{"property":"fixture_class","equals":"fixture_value"}]},
            "properties":{
                "edge":{"type":"string","x-notes":{"kind":"link"}},
                "edge_list":{"type":"array","items":{"type":"string","x-notes":{"kind":"link"}}}
            }
        }),
    )]);
    let mut metadata = Metadata::default();
    metadata.properties.extend([
        ExtractedProperty {
            block_id: None,
            block_ordinal: None,
            key: "fixture_class".into(),
            origin: PropertyOrigin::Frontmatter,
            value_type: PropertyType::Text,
            value: Value::String("fixture_value".into()),
            value_span: None,
            remove_span: ByteSpan { start: 0, end: 0 },
            conflicted: false,
        },
        ExtractedProperty {
            block_id: None,
            block_ordinal: None,
            key: "edge".into(),
            origin: PropertyOrigin::Frontmatter,
            value_type: PropertyType::Link,
            value: Value::String("[[Target]]".into()),
            value_span: None,
            remove_span: ByteSpan { start: 0, end: 0 },
            conflicted: false,
        },
    ]);
    let resolved = registry.resolve("A.md", &metadata.properties);
    assert_eq!(resolved.fields["edge"].value_type, Some(PropertyType::Link));
    assert_eq!(resolved.fields["edge"].items, None);
    assert_eq!(
        resolved.fields["edge"].relation_cardinality,
        Some(RelationCardinality::One)
    );
    assert_eq!(
        resolved.fields["edge_list"].value_type,
        Some(PropertyType::List)
    );
    assert_eq!(
        resolved.fields["edge_list"].relation_cardinality,
        Some(RelationCardinality::Many)
    );
    assert_eq!(
        resolved.fields["edge_list"].items,
        Some(serde_json::json!({
            "type":"string",
            "x-notes":{"kind":"link"}
        }))
    );
    assert!(
        registry
            .validate(&resolved, &metadata)
            .iter()
            .all(|diagnostic| diagnostic.code != "property_type")
    );
}

#[test]
fn property_match_selectors_support_operators_composition_and_no_default_match() {
    let registry = SchemaRegistry::from_json_documents([
        (
            "by-equality".into(),
            serde_json::json!({"$id":"by-equality","x-notes":{"match":[{"property":"fixture_class","equals":"fixture_value"}]},"properties":{"from_equality":{"type":"boolean"}}}),
        ),
        (
            "by-contains".into(),
            serde_json::json!({"$id":"by-contains","x-notes":{"match":[{"property":"fixture_labels","contains":"fixture_label"}]},"properties":{"from_contains":{"type":"boolean"}}}),
        ),
        (
            "by-membership".into(),
            serde_json::json!({"$id":"by-membership","x-notes":{"match":[{"property":"fixture_state","in":["value_a","value_b"]}]},"properties":{"from_membership":{"type":"boolean"}}}),
        ),
        (
            "missing-field".into(),
            serde_json::json!({"$id":"missing-field","x-notes":{"match":[{"property":"missing_field","exists":false}]},"properties":{"from_absence":{"type":"boolean"}}}),
        ),
        (
            "unmatched".into(),
            serde_json::json!({"$id":"unmatched","properties":{"should_not_apply":{"type":"boolean"}}}),
        ),
    ]);
    let properties = vec![
        ExtractedProperty {
            block_id: None,
            block_ordinal: None,
            key: "fixture_class".into(),
            origin: PropertyOrigin::Frontmatter,
            value_type: PropertyType::Text,
            value: Value::String("fixture_value".into()),
            value_span: None,
            remove_span: ByteSpan { start: 0, end: 0 },
            conflicted: false,
        },
        ExtractedProperty {
            block_id: None,
            block_ordinal: None,
            key: "fixture_labels".into(),
            origin: PropertyOrigin::Frontmatter,
            value_type: PropertyType::List,
            value: serde_json::json!(["fixture_label", "other_label"]),
            value_span: None,
            remove_span: ByteSpan { start: 0, end: 0 },
            conflicted: false,
        },
        ExtractedProperty {
            block_id: None,
            block_ordinal: None,
            key: "fixture_state".into(),
            origin: PropertyOrigin::Frontmatter,
            value_type: PropertyType::Text,
            value: Value::String("value_a".into()),
            value_span: None,
            remove_span: ByteSpan { start: 0, end: 0 },
            conflicted: false,
        },
    ];
    let resolved = registry.resolve("fixtures/One.md", &properties);
    assert_eq!(
        resolved.matched,
        [
            "by-equality",
            "by-contains",
            "by-membership",
            "missing-field"
        ]
    );
    assert!(resolved.fields.contains_key("from_equality"));
    assert!(resolved.fields.contains_key("from_membership"));
    assert!(resolved.fields.contains_key("from_absence"));
    assert!(resolved.fields.contains_key("from_contains"));
    assert!(!resolved.fields.contains_key("should_not_apply"));

    let body_tag = SchemaRegistry::from_json_documents([(
        "tagged".into(),
        serde_json::json!({"$id":"tagged","x-notes":{"match":[{"tag":"fixture_tag"}]},"properties":{"tagged_field":{"type":"boolean"}}}),
    )]);
    let resolved = body_tag.resolve_with_tags("One.md", &properties, &["Fixture_Tag".into()]);
    assert_eq!(resolved.matched, ["tagged"]);
}

#[test]
fn match_selectors_support_all_normalized_text_nested_tags_and_specificity() {
    assert!(glob_match("Group/Archive/**", "Group/Archive/One.md"));
    let registry = SchemaRegistry::from_json_documents([
        (
            "broad_property".into(),
            serde_json::json!({"$id":"broad_property","x-notes":{"match":[{"property":"fixture_class","equals":"café"}]},"properties":{"broad_field":{"type":"boolean"}}}),
        ),
        (
            "specific_property".into(),
            serde_json::json!({"$id":"specific_property","x-notes":{"match":[{"property":"fixture_class","equals":"café"}]},"properties":{"specific_field":{"type":"boolean"}}}),
        ),
        (
            "all".into(),
            serde_json::json!({"$id":"all","x-notes":{"match":[{"all":[{"property":"fixture_class","equals":"cafe\u{301}"},{"tag":"scope"}]}]},"properties":{"all_field":{"type":"boolean"}}}),
        ),
        (
            "tag".into(),
            serde_json::json!({"$id":"tag","x-notes":{"match":[{"tag":"scope"}]},"properties":{"tag_field":{"type":"boolean"}}}),
        ),
        (
            "broad_folder".into(),
            serde_json::json!({"$id":"broad_folder","x-notes":{"match":[{"folder":"Group/**"}]},"properties":{"folder_broad":{"type":"boolean"}}}),
        ),
        (
            "specific_folder".into(),
            serde_json::json!({"$id":"specific_folder","x-notes":{"match":[{"folder":"Group/Archive/**"}]},"properties":{"folder_specific":{"type":"boolean"}}}),
        ),
    ]);
    let properties = [extracted(
        None,
        "fixture_class",
        Value::String("cafe\u{301}".into()),
        PropertyType::Text,
    )];
    let resolved = registry.resolve_with_tags(
        "Group/Archive/One.md",
        &properties,
        &["scope/nested".into()],
    );
    assert_eq!(resolved.matched[0], "all");
    assert!(resolved.fields.contains_key("all_field"));
    assert!(resolved.fields.contains_key("tag_field"));
    assert!(resolved.fields.contains_key("folder_specific"));
    assert!(resolved.fields.contains_key("folder_broad"));

    let text_registry = SchemaRegistry::from_json_documents([(
        "by_key".into(),
        serde_json::json!({"$id":"by_key","x-notes":{"match":[{"property":"fixture_class","equals":"café"}]},"properties":{"matched":{"type":"boolean"}}}),
    )]);
    let normalized = [extracted(
        None,
        "fixture_class",
        Value::String(" cafe\u{301} ".into()),
        PropertyType::Text,
    )];
    assert_eq!(
        text_registry.resolve("One.md", &normalized).matched,
        ["by_key"]
    );
}

#[test]
fn schema_extends_orders_overrides_deduplicates_ancestors_and_reports_cycles() {
    let registry = SchemaRegistry::from_json_documents([
        (
            "base".into(),
            serde_json::json!({"$id":"base","properties":{"base_field":{"type":"string"},"shared":{"type":"string"}}}),
        ),
        (
            "left".into(),
            serde_json::json!({"$id":"left","extends":["base"],"properties":{"shared":{"type":"string","enum":["left"]}}}),
        ),
        (
            "right".into(),
            serde_json::json!({"$id":"right","extends":["base"],"properties":{"shared":{"type":"string","enum":["right"]}}}),
        ),
        (
            "root".into(),
            serde_json::json!({"$id":"root","extends":["left","right"],"x-notes":{"match":[{"property":"fixture_class","equals":"fixture_value"}]},"properties":{"own":{"type":"boolean"}}}),
        ),
        (
            "cycle-a".into(),
            serde_json::json!({"$id":"cycle-a","extends":["cycle-b"],"x-notes":{"match":[{"property":"fixture_class","equals":"cycle_value"}]},"properties":{"a":{"type":"boolean"}}}),
        ),
        (
            "cycle-b".into(),
            serde_json::json!({"$id":"cycle-b","extends":["cycle-a"],"properties":{"b":{"type":"boolean"}}}),
        ),
    ]);
    let item = [ExtractedProperty {
        block_id: None,
        block_ordinal: None,
        key: "fixture_class".into(),
        origin: PropertyOrigin::Frontmatter,
        value_type: PropertyType::Text,
        value: Value::String("fixture_value".into()),
        value_span: None,
        remove_span: ByteSpan { start: 0, end: 0 },
        conflicted: false,
    }];
    let resolved = registry.resolve("Item.md", &item);
    assert_eq!(
        resolved.fields["shared"].enum_values,
        [Value::String("right".into())]
    );
    assert_eq!(resolved.field_sources["base_field"], "base");
    assert_eq!(resolved.field_sources["own"], "root");
    assert_eq!(resolved.matched, ["base", "left", "right", "root"]);

    let cycle = [ExtractedProperty {
        value: Value::String("cycle_value".into()),
        ..item[0].clone()
    }];
    let resolved = registry.resolve("Cycle.md", &cycle);
    assert!(resolved.fields.contains_key("a"));
    assert!(resolved.fields.contains_key("b"));
    assert!(
        resolved
            .diagnostics
            .iter()
            .any(|diagnostic| { diagnostic.code == "schema_extends_cycle" })
    );
}

#[test]
fn merge_strategies_and_unset_resolve_structural_scopes_without_mutation() {
    let parents = HashMap::from([
        ("child".to_string(), Some("fixture_parent".to_string())),
        ("fixture_parent".to_string(), None),
    ]);
    let cases = [
        (
            "union",
            serde_json::json!(["near", "shared"]),
            serde_json::json!(["shared", "far"]),
            serde_json::json!(["near", "shared", "far"]),
        ),
        (
            "intersect",
            serde_json::json!(["near", "shared"]),
            serde_json::json!(["shared", "far"]),
            serde_json::json!(["shared"]),
        ),
        ("min", Value::from(8), Value::from(3), Value::from(3)),
        ("max", Value::from(8), Value::from(3), Value::from(8)),
    ];
    for (merge, child, parent, expected) in cases {
        let value_type = if matches!(merge, "union" | "intersect") {
            PropertyType::List
        } else {
            PropertyType::Number
        };
        let schema = schema_with_field(
            "field",
            serde_json::json!({
                "type": if value_type == PropertyType::List { "array" } else { "number" },
                "x-notes":{"merge":merge}
            }),
        );
        let properties = [
            extracted(Some("child"), "field", child, value_type),
            extracted(Some("fixture_parent"), "field", parent, value_type),
        ];
        let effective = resolve_effective_properties(Some("child"), &parents, &properties, &schema);
        assert_eq!(effective[0].value, Some(expected), "merge {merge}");
    }

    let schema = schema_with_field(
        "field",
        serde_json::json!({"type":"array","default":["seed"],"x-notes":{"merge":"union"}}),
    );
    let unset_child = [
        extracted(
            Some("child"),
            "field",
            Value::String("!unset".into()),
            PropertyType::Text,
        ),
        extracted(
            Some("fixture_parent"),
            "field",
            serde_json::json!(["fixture_parent"]),
            PropertyType::List,
        ),
    ];
    let effective = resolve_effective_properties(Some("child"), &parents, &unset_child, &schema);
    assert_eq!(effective[0].value, None);
    assert!(!effective[0].conflicted);

    let parent_unset = [
        extracted(
            Some("child"),
            "field",
            serde_json::json!(["child"]),
            PropertyType::List,
        ),
        extracted(
            Some("fixture_parent"),
            "field",
            Value::String("!unset".into()),
            PropertyType::Text,
        ),
    ];
    let effective = resolve_effective_properties(Some("child"), &parents, &parent_unset, &schema);
    assert_eq!(effective[0].value, Some(serde_json::json!(["child"])));
}

#[test]
fn combining_modes_skip_a_conflicted_scope() {
    let parents = HashMap::from([("child".to_string(), None)]);
    let schema = schema_with_field(
        "field",
        serde_json::json!({"type":"array","default":["seed"],"x-notes":{"merge":"union"}}),
    );
    let duplicate = |item: &str| ExtractedProperty {
        conflicted: true,
        ..extracted(
            Some("child"),
            "field",
            serde_json::json!([item]),
            PropertyType::List,
        )
    };
    let mut properties = vec![duplicate("a"), duplicate("b")];

    let alone = resolve_effective_properties(Some("child"), &parents, &properties, &schema);
    assert_eq!(alone[0].value, None, "no default behind a conflict");
    assert!(alone[0].conflicted);

    properties.push(extracted(
        None,
        "field",
        serde_json::json!(["root"]),
        PropertyType::List,
    ));
    let effective = resolve_effective_properties(Some("child"), &parents, &properties, &schema);
    assert_eq!(effective[0].value, Some(serde_json::json!(["root"])));
    assert!(!effective[0].conflicted);
    assert_eq!(effective[0].diagnostics[0].code, "property_conflict");
}

#[test]
fn a_store_conflict_belongs_to_the_scope_that_holds_it() {
    let parents = HashMap::from([("child".to_string(), None)]);
    let schema = schema_with_field(
        "field",
        serde_json::json!({"type":"string","x-notes":{"storage":"app"}}),
    );
    let root = ExtractedProperty {
        origin: PropertyOrigin::Catalog,
        ..extracted(None, "field", Value::from("app"), PropertyType::Text)
    };
    let child = extracted(
        Some("child"),
        "field",
        Value::from("note"),
        PropertyType::Text,
    );
    let properties = [root.clone(), child];

    let file = resolve_effective_properties(None, &parents, &properties, &schema);
    assert_eq!(file[0].value, Some(Value::from("app")));
    assert!(!file[0].conflicted);

    let block = resolve_effective_properties(Some("child"), &parents, &properties, &schema);
    assert!(block[0].conflicted);
    assert_eq!(block[0].source_block_id.as_deref(), Some("child"));
    assert_eq!(block[0].diagnostics[0].code, "storage_conflict");

    // A nearer clean value wins over a conflicted parent.
    let properties = [
        extracted(None, "field", Value::from("note"), PropertyType::Text),
        ExtractedProperty {
            block_id: Some("child".into()),
            ..root
        },
    ];
    let block = resolve_effective_properties(Some("child"), &parents, &properties, &schema);
    assert_eq!(block[0].value, Some(Value::from("app")));
    assert!(!block[0].conflicted);
}

#[test]
fn a_default_only_field_keeps_its_declared_spelling() {
    let schema = schema_with_field("myKey", serde_json::json!({"default":"v"}));
    let effective = resolve_effective_properties(None, &HashMap::new(), &[], &schema);
    assert_eq!(effective[0].key, "myKey");
}

#[test]
fn a_field_inherited_from_a_shared_parent_is_not_a_tie() {
    let schema = |id: &str, body: Value| (id.to_string(), body);
    let child = |id: &str| {
        schema(
            id,
            serde_json::json!({"$id":id,"x-notes":{"match":[{"folder":"**"}],"extends":["base"]}}),
        )
    };
    let registry = SchemaRegistry::from_json_documents([
        schema(
            "base",
            serde_json::json!({"$id":"base","properties":{"shared":{"type":"string"}}}),
        ),
        child("left"),
        child("right"),
    ]);
    let resolved = registry.resolve_with_tags("Alpha.md", &[], &[]);
    assert!(resolved.fields.contains_key("shared"));
    assert_eq!(resolved.diagnostics, []);
}

#[test]
fn effective_properties_report_the_structural_axis_and_defer_declared_axes() {
    let parents = HashMap::from([("child".to_string(), None)]);
    let root_property = extracted(
        None,
        "fixture_field",
        Value::from("root"),
        PropertyType::Text,
    );
    let inherited = resolve_effective_properties(
        Some("child"),
        &parents,
        &[root_property],
        &ResolvedSchema::default(),
    );
    assert_eq!(inherited[0].axis.as_deref(), Some("structural"));

    let registry = SchemaRegistry::from_json_documents([(
        "fixture_schema".into(),
        serde_json::json!({
            "$id":"fixture_schema",
            "x-notes":{
                "match":[{"property":"fixture_class","equals":"fixture_value"}],
                "inherit_from":["fixture_relation"]
            },
            "properties":{"fixture_field":{"type":"string"}}
        }),
    )]);
    let selected = [extracted(
        None,
        "fixture_class",
        Value::from("fixture_value"),
        PropertyType::Text,
    )];
    let resolved = registry.resolve("One.md", &selected);
    assert!(resolved.diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "inheritance_axis_deferred_info"
            && diagnostic.schema_id.as_deref() == Some("fixture_schema")
    }));
}

#[test]
fn seed_defaults_are_lowest_precedence_and_empty_or_null_are_not_unset() {
    let schema = schema_with_field(
        "field",
        serde_json::json!({"type":"string","default":"seed"}),
    );
    let default = resolve_effective_properties(None, &HashMap::new(), &[], &schema);
    assert_eq!(default[0].value, Some(Value::String("seed".into())));
    assert_eq!(default[0].origin, PropertyOrigin::Default);
    for value in [Value::Null, Value::String(String::new())] {
        let properties = [extracted(None, "field", value.clone(), PropertyType::Text)];
        let effective = resolve_effective_properties(None, &HashMap::new(), &properties, &schema);
        assert_eq!(effective[0].value, Some(value));
        assert_ne!(effective[0].origin, PropertyOrigin::Default);
    }
    assert_eq!(parse_value("!unset"), Value::String("!unset".into()));
    assert!(is_unset_value(&Value::String("!unset".into())));
    assert!(!is_unset_value(&Value::Null));
    assert!(!is_unset_value(&Value::String(String::new())));
}

#[test]
fn portable_anchor_format_and_collision_derivation_are_stable() {
    let source = "target\n\nother\n";
    let analysis = analyze(source);
    let fingerprint = block_fingerprints("A.md", source, &analysis)[0].clone();
    let first = portable_anchor(&fingerprint, 0).unwrap();
    assert_eq!(portable_anchor(&fingerprint, 0).unwrap(), first);
    assert_eq!(first.len(), 8);
    assert!(
        first
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ('2'..='7').contains(&ch))
    );

    let with_collision = format!("target\n\nother ^{first}\n");
    let collision_analysis = analyze(&with_collision);
    assert_eq!(
        unique_portable_anchor(&fingerprint, &collision_analysis, 0).unwrap(),
        portable_anchor(&fingerprint, 1).unwrap()
    );
}

#[test]
fn an_anchor_that_would_not_take_is_refused_not_written() {
    for source in [
        "- item\n\n  ```\n  code\n  ```\n\nafter\n",
        "- ```\n  code\n  ```\n",
        "> - ~~~\n>   code\n>   ~~~\n",
        "- ```\n  never closed\n",
    ] {
        let analysis = analyze(source);
        let block = analysis
            .blocks
            .iter()
            .find(|b| b.kind == "list_item")
            .unwrap();
        let offsets = SourceOffsetMap::new(source.as_bytes()).unwrap();
        let result = portable_anchor_edit(source, &offsets, &analysis, block, "id");
        assert!(
            matches!(result, Err(Error::BlockNotPortable(_))),
            "{source:?}: {result:?}"
        );
    }
}

#[test]
fn portable_anchor_placement_matches_block_kinds() {
    let cases = [
        ("A paragraph.\n", "paragraph", "A paragraph. ^id\n"),
        ("- [ ] work\n", "list_item", "- [ ] work ^id\n"),
    ];
    for (source, kind, expected) in cases {
        let analysis = analyze(source);
        let block = analysis.blocks.iter().find(|b| b.kind == kind).unwrap();
        let offsets = SourceOffsetMap::new(source.as_bytes()).unwrap();
        assert_eq!(
            portable_anchor_edit(source, &offsets, &analysis, block, "id").unwrap(),
            expected
        );
    }

    for (source, kind) in [
        ("> quote\n", "quote"),
        ("| A |\n| --- |\n| B |\n", "table"),
        ("```txt\nx\n```\n", "code"),
    ] {
        let analysis = analyze(source);
        let block = analysis.blocks.iter().find(|b| b.kind == kind).unwrap();
        let offsets = SourceOffsetMap::new(source.as_bytes()).unwrap();
        let edited = portable_anchor_edit(source, &offsets, &analysis, block, "id").unwrap();
        assert!(edited.contains("\n\n^id\n"), "{kind}: {edited:?}");
    }

    let source = "# Heading\n";
    let analysis = analyze(source);
    let block = analysis.blocks.first().unwrap();
    let offsets = SourceOffsetMap::new(source.as_bytes()).unwrap();
    let refused = portable_anchor_edit(source, &offsets, &analysis, block, "id").unwrap_err();
    assert_eq!(refused.code(), "block_not_portable");
}

#[test]
fn an_anchor_goes_on_the_items_own_line_and_adds_no_blank_lines() {
    // A parent item keeps its anchor off its nested child's line.
    let source = "- item\n  - nested\n- other\n";
    let analysis = analyze(source);
    let parent = analysis
        .blocks
        .iter()
        .find(|b| b.kind == "list_item")
        .unwrap();
    let offsets = SourceOffsetMap::new(source.as_bytes()).unwrap();
    assert_eq!(
        portable_anchor_edit(source, &offsets, &analysis, parent, "id").unwrap(),
        "- item ^id\n  - nested\n- other\n"
    );
    // Blank lines between an item's text and its child do not take the anchor.
    let source = "- item\n\n  - nested\n";
    let analysis = analyze(source);
    let parent = analysis
        .blocks
        .iter()
        .find(|b| b.kind == "list_item")
        .unwrap();
    let offsets = SourceOffsetMap::new(source.as_bytes()).unwrap();
    assert_eq!(
        portable_anchor_edit(source, &offsets, &analysis, parent, "id").unwrap(),
        "- item ^id\n\n  - nested\n"
    );
    // A standalone anchor line keeps the block's own terminator: no extra blank line.
    for (source, expected) in [
        ("> quote\n", "> quote\n\n^id\n"),
        ("> quote\n\nNext\n", "> quote\n\n^id\n\nNext\n"),
        ("> quote", "> quote\n\n^id"),
    ] {
        let analysis = analyze(source);
        let block = analysis.blocks.iter().find(|b| b.kind == "quote").unwrap();
        let offsets = SourceOffsetMap::new(source.as_bytes()).unwrap();
        assert_eq!(
            portable_anchor_edit(source, &offsets, &analysis, block, "id").unwrap(),
            expected
        );
    }
}

#[test]
fn an_anchor_after_a_fence_is_separated_from_the_text_below() {
    let source = "```\nx\n```\nNext\n";
    let analysis = analyze(source);
    let offsets = SourceOffsetMap::new(source.as_bytes()).unwrap();
    let edited =
        portable_anchor_edit(source, &offsets, &analysis, &analysis.blocks[0], "id").unwrap();
    assert_eq!(edited, "```\nx\n```\n\n^id\n\nNext\n");
    assert_eq!(analyze(&edited).blocks[0].anchor.as_deref(), Some("id"));
}

#[test]
fn an_added_property_goes_before_the_blocks_anchor() {
    for (source, kind, expected) in [
        (
            "A paragraph ^id\n",
            "paragraph",
            "A paragraph\nkey:: v ^id\n",
        ),
        (
            "- item ^id\n- other\n",
            "list_item",
            "- item\nkey:: v ^id\n- other\n",
        ),
        (
            "## Title ^id\n\nText\n",
            "heading",
            "## Title ^id\nkey:: v\n\nText\n",
        ),
        (
            "Caf\u{e9} ^id\r\nmore ^id\r\n",
            "paragraph",
            "Caf\u{e9} ^id\r\nmore\r\nkey:: v ^id\r\n",
        ),
    ] {
        let analysis = analyze(source);
        let ids = (0..analysis.blocks.len())
            .map(|i| format!("b{i}"))
            .collect::<Vec<_>>();
        let block = analysis.blocks.iter().find(|b| b.kind == kind).unwrap();
        let id = &ids[block.ordinal as usize];
        let edited = patch_source(
            source,
            &analysis,
            &ids,
            &extract_properties(source, &analysis, &ids),
            &PropertyTarget::Block(id.clone()),
            "key",
            &PropertyPatch::Add(Value::String("v".into())),
        )
        .unwrap();
        assert_eq!(edited, expected);

        let after = analyze(&edited);
        assert!(
            after
                .blocks
                .iter()
                .any(|b| b.kind == kind && b.anchor.as_deref() == Some("id")),
            "{kind}: the anchor no longer resolves in {edited:?}"
        );
        let properties = extract_properties(&edited, &after, &ids).properties;
        let added = properties.iter().find(|p| p.key == "key").unwrap();
        assert_eq!(added.value, Value::String("v".into()), "{kind}");

        // Removing it again leaves the anchor on the block.
        let removed = patch_source(
            &edited,
            &after,
            &ids,
            &extract_properties(&edited, &after, &ids),
            &PropertyTarget::Block(id.clone()),
            "key",
            &PropertyPatch::Remove,
        )
        .unwrap();
        assert_eq!(removed, source, "{kind}");
    }

    // Setting an empty value keeps it apart from the anchor.
    let source = "key:: ^id\n";
    let analysis = analyze(source);
    let ids = vec!["block-1".to_string(); analysis.blocks.len()];
    let edited = patch_source(
        source,
        &analysis,
        &ids,
        &extract_properties(source, &analysis, &ids),
        &PropertyTarget::Block("block-1".into()),
        "key",
        &PropertyPatch::Set(Value::String("v".into())),
    )
    .unwrap();
    assert_eq!(edited, "key:: v ^id\n");
}

#[test]
fn a_block_property_is_refused_where_the_line_would_leave_the_block() {
    let add = |source: &str, kind: &str| {
        let analysis = analyze(source);
        let ids = (0..analysis.blocks.len())
            .map(|i| format!("b{i}"))
            .collect::<Vec<_>>();
        let block = analysis.blocks.iter().find(|b| b.kind == kind).unwrap();
        patch_source(
            source,
            &analysis,
            &ids,
            &extract_properties(source, &analysis, &ids),
            &PropertyTarget::Block(ids[block.ordinal as usize].clone()),
            "key",
            &PropertyPatch::Add(Value::String("v".into())),
        )
    };
    for (source, kind) in [
        ("| a |\n| - |\n| b |\n", "table"),
        ("```\nx\n```\n", "code"),
        ("<div>x</div>\n", "html"),
        ("- a\n- b\n", "list"),
        ("- a\n\n  ```\n  x\n  ```\n", "list_item"),
        ("> ```\n> x\n> ```\n", "quote"),
    ] {
        assert!(add(source, kind).is_err(), "{kind}: {source:?}");
    }
    assert_eq!(add("Text\n", "paragraph").unwrap(), "Text\nkey:: v\n");
    assert_eq!(add("- a\n", "list_item").unwrap(), "- a\nkey:: v\n");
    assert_eq!(add("> a\n", "quote").unwrap(), "> a\nkey:: v\n");
    assert_eq!(add("# A\n", "heading").unwrap(), "# A\nkey:: v\n");
}

#[test]
fn making_a_block_portable_is_revision_checked_and_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("A.md"), "A paragraph.\n").unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let local = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path(), &local.path().join("device.json")).unwrap();
    let base = vault.read_note("A.md").unwrap();
    let analysis = analyze(base.text().unwrap());
    let fingerprint = block_fingerprints("A.md", base.text().unwrap(), &analysis)[0].clone();
    let block_id = catalog
        .identities_or_provisional(std::slice::from_ref(&fingerprint), base.text().unwrap())
        .unwrap()[0]
        .clone();

    let first = make_block_portable(&vault, &catalog, "A.md", &base.revision, &block_id).unwrap();
    let PortableEdit::Saved {
        anchor,
        already_portable,
        ..
    } = first
    else {
        panic!("the current revision should save");
    };
    assert!(!already_portable);
    assert_eq!(
        fs::read_to_string(dir.path().join("A.md")).unwrap(),
        format!("A paragraph. ^{anchor}\n")
    );
    let after_first_events = catalog.events().len();
    let current = vault.read_note("A.md").unwrap();
    // The handle was read from the text before the anchor was written.
    assert!(make_block_portable(&vault, &catalog, "A.md", &current.revision, &block_id).is_err());
    let block_id = catalog.identity_for(&fingerprint).unwrap().unwrap();
    let again =
        make_block_portable(&vault, &catalog, "A.md", &current.revision, &block_id).unwrap();
    assert!(matches!(
        again,
        PortableEdit::Saved {
            already_portable: true,
            anchor: ref found,
            ..
        } if found == &anchor
    ));
    assert_eq!(catalog.events().len(), after_first_events);

    let stale = make_block_portable(&vault, &catalog, "A.md", &base.revision, &block_id).unwrap();
    assert!(matches!(stale, PortableEdit::Conflict { .. }));
    assert_eq!(catalog.events().len(), after_first_events);
    assert_eq!(
        fs::read_to_string(dir.path().join("A.md")).unwrap(),
        format!("A paragraph. ^{anchor}\n")
    );
}

#[test]
fn indexing_recovery_mints_the_identity_of_a_saved_deterministic_anchor() {
    let dir = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path(), &local.path().join("device.json")).unwrap();
    let original = "A paragraph.\n";
    let original_analysis = analyze(original);
    let fingerprint = block_fingerprints("A.md", original, &original_analysis)[0].clone();
    let anchor = portable_anchor(&fingerprint, 0).unwrap();
    let anchored = format!("A paragraph. ^{anchor}\n");
    let analysis = analyze(&anchored);
    let fingerprints = block_fingerprints("A.md", &anchored, &analysis);
    assert_eq!(fingerprints[0], fingerprint);
    let mut ids = vec![Catalog::provisional_id(&fingerprint, &anchored).unwrap()];

    recover_portable_identities(&catalog, &analysis, &fingerprints, &mut ids).unwrap();

    assert!(!ids[0].starts_with(crate::catalog::PROVISIONAL_PREFIX));
    assert_eq!(
        catalog.identity_for(&fingerprint).unwrap().as_ref(),
        Some(&ids[0])
    );
}

#[test]
fn line_ending_normalization_is_revision_checked_and_keeps_bom() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("A.md"),
        b"\xef\xbb\xbffirst\r\nsecond\rthird\n",
    )
    .unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let base = vault.read_note("A.md").unwrap();
    let edit = normalize_line_endings(&vault, "A.md", &base.revision).unwrap();
    assert!(matches!(edit.outcome, SaveOutcome::Saved { .. }));
    assert_eq!(
        fs::read(dir.path().join("A.md")).unwrap(),
        b"\xef\xbb\xbffirst\nsecond\nthird\n"
    );
    let stale = normalize_line_endings(&vault, "A.md", &base.revision).unwrap();
    assert!(matches!(stale.outcome, SaveOutcome::Conflict { .. }));
}

#[test]
fn patch_changes_only_the_yaml_value_and_rejects_stale_revision() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("A.md"),
        "---\nfield_text: 'Old' # keep\n---\nBody",
    )
    .unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let file = vault.read_note("A.md").unwrap();
    let local = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path(), &local.path().join("device.json")).unwrap();
    let outcome = patch_property(
        &vault,
        &catalog,
        "A.md",
        &file.revision,
        PropertyTarget::File,
        "field_text",
        PropertyPatch::Set(Value::String("New".into())),
    )
    .unwrap()
    .outcome;
    assert!(matches!(outcome, SaveOutcome::Saved { .. }));
    assert_eq!(
        fs::read_to_string(dir.path().join("A.md")).unwrap(),
        "---\nfield_text: 'New' # keep\n---\nBody"
    );
    let stale = patch_property(
        &vault,
        &catalog,
        "A.md",
        &file.revision,
        PropertyTarget::File,
        "field_text",
        PropertyPatch::Set(Value::String("Again".into())),
    )
    .unwrap()
    .outcome;
    assert!(matches!(stale, SaveOutcome::Conflict { .. }));
}

#[test]
fn property_batch_saves_all_values_under_one_revision_check() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join(".notes-app/schemas")).unwrap();
    fs::write(
        dir.path().join("item.md"),
        "---\nstatus: Alpha # keep\n---\nBody\n",
    )
    .unwrap();
    fs::write(
        dir.path().join(".notes-app/schemas/schema.json"),
        serde_json::to_vec(&serde_json::json!({
            "$id": "schema",
            "x-notes": {"match": [{"folder": "**"}]},
            "properties": {
                "status": {"type": "string"},
                "owner": {"type": "string"}
            }
        }))
        .unwrap(),
    )
    .unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let file = vault.read_note("item.md").unwrap();
    let local = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path(), &local.path().join("device.json")).unwrap();
    let patch = PropertyPatch::Batch(vec![
        PropertyPatchEntry {
            key: "status".into(),
            operation: PropertyPatchOperation::Set(Value::String("Bravo".into())),
        },
        PropertyPatchEntry {
            key: "owner".into(),
            operation: PropertyPatchOperation::Add(Value::String("Alpha".into())),
        },
    ]);

    let saved = patch_property(
        &vault,
        &catalog,
        "item.md",
        &file.revision,
        PropertyTarget::File,
        "status",
        patch.clone(),
    )
    .unwrap();
    assert!(matches!(saved.outcome, SaveOutcome::Saved { .. }));
    assert_eq!(
        fs::read_to_string(dir.path().join("item.md")).unwrap(),
        "---\nstatus: Bravo # keep\nowner: Alpha\n---\nBody\n"
    );

    let stale = patch_property(
        &vault,
        &catalog,
        "item.md",
        &file.revision,
        PropertyTarget::File,
        "status",
        patch,
    )
    .unwrap();
    assert!(matches!(stale.outcome, SaveOutcome::Conflict { .. }));
    assert_eq!(
        fs::read_to_string(dir.path().join("item.md")).unwrap(),
        "---\nstatus: Bravo # keep\nowner: Alpha\n---\nBody\n"
    );
}

#[test]
fn preview_property_patch_targets_the_open_draft_and_returns_utf16_edits_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("A.md"),
        "---\ntitle: \"🛰️\"\nfield_text: 'Old' # keep\n---\nBody",
    )
    .unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let file = vault.read_note("A.md").unwrap();
    let local = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path(), &local.path().join("device.json")).unwrap();
    let draft = file.text().unwrap().replace("Body", "😀 draft");

    let edits = preview_property_patch(
        &vault,
        &catalog,
        "A.md",
        &file.revision,
        &draft,
        PropertyTarget::File,
        "field_text",
        PropertyPatch::Set(Value::String("New".into())),
    )
    .unwrap()
    .unwrap();
    assert_eq!(edits.len(), 1);
    assert_eq!(
        edits[0].from,
        "---\ntitle: \"🛰️\"\nfield_text: '".encode_utf16().count() as u32
    );
    let updated = crate::source_offset::apply_editor_batches(&draft, &[edits]).unwrap();
    assert!(updated.contains("field_text: 'New' # keep"));
    assert!(updated.ends_with("😀 draft"));
    assert_eq!(
        fs::read_to_string(dir.path().join("A.md")).unwrap(),
        file.text().unwrap()
    );

    fs::write(dir.path().join("A.md"), "changed on disk").unwrap();
    assert!(
        preview_property_patch(
            &vault,
            &catalog,
            "A.md",
            &file.revision,
            &draft,
            PropertyTarget::File,
            "field_text",
            PropertyPatch::Set(Value::String("Other".into())),
        )
        .unwrap()
        .is_none()
    );
}

#[test]
fn property_edits_mint_only_the_block_they_target() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("A.md"),
        "---\nfield_text: Old\n---\n# One\n\nfirst\n\n## Two\n\nsecond\n",
    )
    .unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let local = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path(), &local.path().join("device.json")).unwrap();
    let minted = |catalog: &Catalog| {
        catalog
            .events()
            .iter()
            .filter(|e| e.kind == "identity.mint")
            .map(|e| e.payload["identities"].as_array().unwrap().len())
            .sum::<usize>()
    };

    let base = vault.read_note("A.md").unwrap().revision;
    patch_property(
        &vault,
        &catalog,
        "A.md",
        &base,
        PropertyTarget::File,
        "field_text",
        PropertyPatch::Set(Value::String("New".into())),
    )
    .unwrap();
    assert_eq!(minted(&catalog), 0, "a note-level edit needs no block IDs");

    let file = vault.read_note("A.md").unwrap();
    let source = file.text().unwrap();
    let analysis = analyze(source);
    let fingerprints = block_fingerprints("A.md", source, &analysis);
    let ids = catalog
        .identities_or_provisional(&fingerprints, source)
        .unwrap();
    assert!(ids.iter().all(|id| id.starts_with("provisional:")));
    let second = analysis
        .blocks
        .iter()
        .position(|b| b.kind == "heading" && source[b.byte_start as usize..].starts_with("## Two"))
        .unwrap();
    patch_property(
        &vault,
        &catalog,
        "A.md",
        &file.revision,
        PropertyTarget::Block(ids[second].clone()),
        "field_state",
        PropertyPatch::Add(Value::String("open".into())),
    )
    .unwrap();
    assert_eq!(minted(&catalog), 1, "only the targeted block is minted");
    let stored = catalog
        .identity_for(&fingerprints[second])
        .unwrap()
        .unwrap();
    assert!(uuid::Uuid::parse_str(&stored).is_ok());
}

fn fingerprints_of(path: &str, source: &str) -> Vec<BlockFingerprint> {
    block_fingerprints(path, source, &analyze(source))
}

#[test]
fn fingerprints_ignore_position_but_not_the_section_a_block_sits_in() {
    let source = "# One\n\nshared\n\n## Two\n\nshared\n";
    let before = fingerprints_of("A.md", source);
    let shifted = fingerprints_of("A.md", &format!("intro line\n\nanother line\n\n{source}"));
    // Unrelated lines above move every byte offset but change no existing identity.
    assert_eq!(&shifted[2..], &before[..]);

    let shared = before
        .iter()
        .filter(|f| f.kind == "paragraph")
        .collect::<Vec<_>>();
    assert_eq!(shared.len(), 2);
    assert_eq!(shared[0].content_hash, shared[1].content_hash);
    assert_ne!(shared[0].heading_path, shared[1].heading_path);
    assert_eq!(shared[0].heading_path, ["One"]);
    assert_eq!(shared[1].heading_path, ["One", "Two"]);
    // The sections differ, so neither needs a rank to tell them apart.
    assert_eq!(
        (shared[0].occurrence_rank, shared[1].occurrence_rank),
        (0, 0)
    );
}

#[test]
fn task_status_changes_do_not_change_block_identity() {
    let open = fingerprints_of("A.md", "- [?] Entry\n")
        .into_iter()
        .find(|fingerprint| fingerprint.kind == "task")
        .unwrap();
    let complete = fingerprints_of("A.md", "- [!] Entry\n")
        .into_iter()
        .find(|fingerprint| fingerprint.kind == "task")
        .unwrap();
    assert_eq!(open.kind, "task");
    assert_eq!(complete.kind, "task");
    assert_eq!(open.content_hash, complete.content_hash);
}

#[test]
fn deleting_one_of_two_identical_blocks_does_not_pass_its_identity_to_the_other() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path(), &dir.path().join("local-device.json")).unwrap();
    let both = "# A\n\nTODO\n\n# B\n\nTODO\n";
    let fingerprints = fingerprints_of("N.md", both);
    let ids = fingerprints
        .iter()
        .map(|f| catalog.mint_identity(f).unwrap())
        .collect::<Vec<_>>();
    let (in_a, in_b) = (ids[1].clone(), ids[3].clone());
    assert_ne!(in_a, in_b);

    // Section A is deleted outside the app: B's block keeps B's identity.
    let remaining = fingerprints_of("N.md", "# B\n\nTODO\n");
    let found = catalog
        .identities_or_provisional(&remaining, "# B\n\nTODO\n")
        .unwrap();
    assert_eq!(found[1], in_b);
    assert_ne!(found[1], in_a);
}

#[test]
fn a_hash_in_a_heading_does_not_split_its_path() {
    let fingerprints = fingerprints_of("N.md", "# C# and F#\n\ntext\n");
    assert_eq!(fingerprints[1].heading_path, ["C# and F#"]);
}

/// Patches `key` in whichever block holds it, or adds it to the first block.
fn patched_inline(source: &str, key: &str, patch: PropertyPatch) -> Result<String> {
    let analysis = analyze(source);
    let ids = (0..analysis.blocks.len())
        .map(|i| format!("b{i}"))
        .collect::<Vec<_>>();
    let metadata = extract_properties(source, &analysis, &ids);
    let id = metadata
        .properties
        .iter()
        .find(|p| p.key == key)
        .and_then(|p| p.block_id.clone())
        .unwrap_or_else(|| "b0".into());
    let target = PropertyTarget::Block(id);
    patch_source(source, &analysis, &ids, &metadata, &target, key, &patch)
}

fn assert_refused(source: &str, key: &str, patch: PropertyPatch) {
    match patched_inline(source, key, patch.clone()) {
        Err(Error::UnsafePatch(message)) => assert!(
            message.contains(&format!("'{key}'")) && message.contains("edit the note's source"),
            "{source:?} {patch:?}: {message}"
        ),
        other => panic!("{source:?} {patch:?} gave {other:?}"),
    }
}

#[test]
fn an_inline_value_that_would_not_read_back_is_refused() {
    let values = [
        "item #3",
        "see # notes",
        "#topic",
        "",
        "true",
        "null",
        "007",
        "12",
        "[a]",
        "one\n# injected heading",
        "one\rtwo",
    ];
    for newline in ["\n", "\r\n"] {
        for value in values {
            let value = Value::String(value.into());
            for source in ["status:: open\n", "x [status:: open] tail\n"] {
                let source = source.replace('\n', newline);
                assert_refused(&source, "status", PropertyPatch::Set(value.clone()));
            }
            let source = format!("text{newline}");
            assert_refused(&source, "status", PropertyPatch::Add(value.clone()));
        }
        // `]` and `)` end a span; `^x` ending a line is the block's anchor.
        for (source, value) in [
            ("x [status:: open] tail\n", "a]b"),
            ("x (status:: open) tail\n", "a)b"),
            ("status:: open\n", "^x"),
            ("status:: open\n", "item ^x"),
        ] {
            let patch = PropertyPatch::Set(Value::String(value.into()));
            assert_refused(&source.replace('\n', newline), "status", patch);
        }
    }
}

#[test]
fn spaces_around_an_inline_value_are_trimmed_not_refused() {
    let patch = PropertyPatch::Set(Value::String(" Alpha \t".into()));
    let source = "x [status:: open] tail\n";
    assert_eq!(
        patched_inline(source, "status", patch).unwrap(),
        "x [status:: Alpha] tail\n"
    );
}

#[test]
fn an_inline_value_that_reaches_past_its_own_text_is_refused() {
    for (source, value) in [
        // A comment closed further down hides the text between.
        ("status:: open\nmore --> text\n", "<!--"),
        // Backticks pair up and turn the next line, with its property, into code.
        ("status:: open\nother:: ` end\n", "`"),
        // Math swallows a tag.
        ("status:: open\nfoo #topic\n$$\n", "$$"),
        // A link that closes on a later line.
        ("status:: open\nAlpha]] text\n", "[["),
        // A pipe adds a table cell, and the last one is dropped.
        (
            "| h | i |\n|---|---|\n| [status:: open] | #topic |\n",
            "a|b",
        ),
        ("| h |\n|---|\n| [status:: open] |\n", "[[Alpha|Beta]]"),
        // The line turns into the header of a table.
        ("status:: open\n|---|\n", "|"),
    ] {
        for source in [source.to_string(), source.replace('\n', "\r\n")] {
            let patch = PropertyPatch::Set(Value::String(value.into()));
            assert_refused(&source, "status", patch);
        }
    }
}

#[test]
fn inline_values_that_read_back_are_written() {
    use serde_json::json;
    let text = |value: &str| Value::String(value.into());
    let cases = [
        (json!(5), "5"),
        (json!(-3), "-3"),
        (json!(1.5), "1.5"),
        (json!(1e300), "1e+300"),
        (json!(i64::MIN), "-9223372036854775808"),
        (json!(true), "true"),
        (json!(false), "false"),
        (Value::Null, "null"),
        // The inspector sends an integer beyond 2^53 as a string.
        (text("9007199254740993"), "9007199254740993"),
    ]
    .map(|(value, written)| (value, written.to_string()))
    .into_iter()
    .chain(
        [
            "Alpha",
            "item C#",
            "issue#3",
            "don't",
            "a: b",
            "a, b",
            "2026-12-22",
            "é 😀",
            "**bold** text",
            "5*3",
            "a|b",
            "C:\\folder",
            "https://example.org/a#b",
            "see https://example.org",
            "[[Beta]]",
            "[[Beta|shown]] and [[Gamma]]",
            "[site](https://example.org)",
            "[local](Beta.md)",
        ]
        .into_iter()
        .map(|value| (text(value), value.to_string())),
    );
    for (value, written) in cases {
        for newline in ["\n", "\r\n"] {
            for bom in ["", "\u{feff}"] {
                for template in [
                    "status:: VALUE\nother:: 2*2\n",
                    "- item [status:: VALUE] tail #topic [[Alpha]]\n",
                    "# Title\nstatus:: VALUE\n\ntext\n",
                ] {
                    let note = |value: &str| {
                        let body = template.replace("VALUE", value).replace('\n', newline);
                        // A `key::` line right after a BOM is not read as a property.
                        format!("{bom}{newline}{body}")
                    };
                    let patch = PropertyPatch::Set(value.clone());
                    let output = patched_inline(&note("open"), "status", patch.clone())
                        .unwrap_or_else(|e| panic!("{template:?} {value:?}: {e}"));
                    assert_eq!(output, note(&written));
                }
            }
        }
        let added = patched_inline("text\n", "status", PropertyPatch::Add(value.clone()))
            .unwrap_or_else(|e| panic!("add {value:?}: {e}"));
        assert_eq!(added, format!("text\nstatus:: {written}\n"));
    }
    let caret = PropertyPatch::Set(text("^x"));
    let output = patched_inline("x [status:: open] tail\n", "status", caret);
    assert_eq!(output.unwrap(), "x [status:: ^x] tail\n");
    // Lists quote their items, so what a bare value cannot hold, an item can.
    let item = ListItemPatch {
        index: 1,
        value: text("item #3"),
    };
    let output = patched_inline("tags:: [a]\n", "tags", PropertyPatch::SetListItem(item));
    assert_eq!(output.unwrap(), "tags:: [a, \"item #3\"]\n");
    let output = patched_inline("tags:: [a]\n", "tags", PropertyPatch::RemoveListItem(0));
    assert_eq!(output.unwrap(), "tags:: []\n");
    let output = patched_inline("a:: 1\n\nb:: 2\n", "a", PropertyPatch::Remove);
    assert_eq!(output.unwrap(), "\nb:: 2\n");
}

#[test]
fn a_refused_property_edit_leaves_the_file_and_the_draft_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let source = "\u{feff}# Title\r\nstatus:: open\r\ntext\r\n";
    fs::write(dir.path().join("item.md"), source).unwrap();
    let vault = Vault::open(dir.path()).unwrap();
    let base = vault.read_note("item.md").unwrap().revision;
    let local = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path(), &local.path().join("device.json")).unwrap();
    let analysis = analyze(source);
    let fingerprints = block_fingerprints("item.md", source, &analysis);
    let id = catalog
        .identities_or_provisional(&fingerprints, source)
        .unwrap()[0]
        .clone();
    let target = PropertyTarget::Block(id);
    let patch = PropertyPatch::Set(Value::String("item #3".into()));
    let saved = patch_property(
        &vault,
        &catalog,
        "item.md",
        &base,
        target.clone(),
        "status",
        patch.clone(),
    );
    assert!(matches!(saved, Err(Error::UnsafePatch(_))), "{saved:?}");
    let previewed = preview_property_patch(
        &vault, &catalog, "item.md", &base, source, target, "status", patch,
    );
    assert!(matches!(previewed, Err(Error::UnsafePatch(_))));
    assert_eq!(
        fs::read_to_string(dir.path().join("item.md")).unwrap(),
        source
    );
}

#[test]
fn setting_an_empty_list_item_keeps_its_comment_apart() {
    for newline in ["\n", "\r\n"] {
        for bom in ["", "\u{feff}"] {
            for (value, written) in [
                (Value::String("a".into()), "a"),
                (Value::String("br]acket".into()), "\"br]acket\""),
                (Value::from(5), "5"),
                (Value::Bool(true), "true"),
            ] {
                for (before, after) in [
                    ("-  # fill in", "-  VALUE # fill in"),
                    ("  - # fill in", "  - VALUE # fill in"),
                ] {
                    let note = |item: &str| {
                        let text = format!("---\nlist:\n{item}\nowner: me\n---\nbody\n");
                        format!("{bom}{}", text.replace('\n', newline))
                    };
                    let item = ListItemPatch {
                        index: 0,
                        value: value.clone(),
                    };
                    let output = patched(&note(before), "list", PropertyPatch::SetListItem(item))
                        .unwrap_or_else(|e| panic!("{before:?} {value:?}: {e}"));
                    assert_eq!(output, note(&after.replace("VALUE", written)));
                }
            }
        }
    }
}

#[test]
fn a_note_schema_matches_notes_only_and_a_block_schema_blocks_only() {
    let schema = |id: &str, applies_to: &str| {
        (
            id.to_string(),
            serde_json::json!({
                "$id": id,
                "required": ["owner"],
                "x-notes": {
                    "applies_to": applies_to,
                    "match": [{"tag": "fixture_tag"}, {"folder": "**"}]
                }
            }),
        )
    };
    let registry = SchemaRegistry::from_json_documents([
        schema("for-note", "note"),
        schema("for-block", "block"),
        schema("for-both", "both"),
    ]);
    let tags = ["fixture_tag".to_string()];
    assert_eq!(
        registry.resolve_with_tags("Alpha.md", &[], &tags).matched,
        ["for-both", "for-note"]
    );
    assert_eq!(
        registry.resolve_block(&[], &tags).matched,
        ["for-block", "for-both"]
    );
    // A folder selector never matches a block.
    assert!(registry.resolve_block(&[], &[]).matched.is_empty());
}

#[test]
fn removing_the_last_block_list_item_leaves_no_blank_line() {
    for newline in ["\n", "\r\n"] {
        let source =
            "---\nentries:\n  - one\n  - two\nowner: Alpha\n---\nBody.\n".replace('\n', newline);
        let changed = patched(&source, "entries", PropertyPatch::RemoveListItem(1)).unwrap();
        assert_eq!(
            changed,
            "---\nentries:\n  - one\nowner: Alpha\n---\nBody.\n".replace('\n', newline)
        );
    }
}
