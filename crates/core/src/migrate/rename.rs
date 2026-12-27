//! What renaming a relation adds to the migration engine (REQ-ONT-42): the typed links and
//! declarations `rename_predicate` rewrites, and a preview of a spec not yet written.

use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use super::{
    MAX_MIGRATION_CONFIG_BYTES, MigrationReport, SchemaFile, build_journal, data_dir,
    ensure_real_directory, io_error, parse_spec, read_app_file, rename_object_key, safe_dir,
};
use crate::catalog::Catalog;
use crate::markdown::{Analysis, split_relation};
use crate::metadata::ExtractedProperty;
use crate::vault::Vault;
use crate::{Error, Result};

/// The members of a relation declaration that name other relations, as a name or a list.
pub(crate) const NAME_LISTS: [&str; 3] = ["extends", "disjoint_with", "sub_property_of"];
/// The members that name one.
pub(crate) const NAMES: [&str; 2] = ["inverse", "replaced_by"];

/// The edits that turn every `[[from:: target]]` of a note, in its text and in quoted front
/// matter values, into `[[to:: target]]`. Relation names compare as property keys do.
pub(super) fn typed_link_edits(
    source: &str,
    analysis: &Analysis,
    from: &str,
    to: &str,
) -> Result<Vec<(Range<usize>, String)>> {
    let mut edits = Vec::new();
    for link in &analysis.links {
        if !link
            .relation
            .as_deref()
            .is_some_and(|relation| relation.eq_ignore_ascii_case(from))
        {
            continue;
        }
        let range = relation_range(source, link.start as usize..link.end as usize, from)
            .ok_or_else(|| {
                Error::UnsafePatch("a typed link's relation could not be located".into())
            })?;
        edits.push((range, to.to_string()));
    }
    for link in crate::link_source::note_property_links(source) {
        if let Some(range) = link.relation
            && source
                .get(range.clone())
                .is_some_and(|name| name.eq_ignore_ascii_case(from))
        {
            edits.push((range, to.to_string()));
        }
    }
    Ok(edits)
}

/// Where the relation name stands inside the link at `link`.
fn relation_range(source: &str, link: Range<usize>, from: &str) -> Option<Range<usize>> {
    let raw = source.get(link.clone())?;
    let open = raw.find("[[")? + 2;
    let close = raw.rfind("]]")?;
    let inner = raw.get(open..close)?;
    let name = split_relation(inner).0?;
    if !name.eq_ignore_ascii_case(from) {
        return None;
    }
    let start = link.start + open + inner.find(name)?;
    Some(start..start + name.len())
}

/// Renames `from` wherever one declaration names another relation.
pub(super) fn rename_references(entry: &mut Map<String, Value>, from: &str, to: &str) -> bool {
    let mut changed = false;
    let mut rename = |value: &mut Value| {
        if value.as_str() == Some(from) {
            *value = Value::String(to.to_string());
            changed = true;
        }
    };
    for key in NAME_LISTS {
        match entry.get_mut(key) {
            Some(Value::Array(all)) => all.iter_mut().for_each(&mut rename),
            Some(one) => rename(one),
            None => {}
        }
    }
    for key in NAMES {
        if let Some(one) = entry.get_mut(key) {
            rename(one);
        }
    }
    if let Some(rules) = entry.get_mut("qualifiers").and_then(Value::as_object_mut) {
        for rule in rules.values_mut() {
            if let Some(one) = rule.get_mut("relation") {
                rename(one);
            }
        }
    }
    changed
}

/// The relation a schema requires or draws its children from. Its field is renamed apart.
pub(super) fn rename_in_schema(value: &mut Value, from: &str, to: &str) -> bool {
    let mut changed = false;
    if let Some(required) = value.get_mut("required").and_then(Value::as_array_mut) {
        for name in required {
            if name
                .as_str()
                .is_some_and(|name| name.eq_ignore_ascii_case(from))
            {
                *name = Value::String(to.to_string());
                changed = true;
            }
        }
    }
    if let Some(children) = value.pointer_mut("/x-notes/children")
        && children.as_str() == Some(from)
    {
        *children = Value::String(to.to_string());
        changed = true;
    }
    changed
}

/// A relation may be written many times in one scope, so only a `to` already there is refused:
/// renaming over it would merge the two.
pub(super) fn validate_relation_rename(
    properties: &[ExtractedProperty],
    from: &str,
    to: &str,
) -> Result<()> {
    let has = |name: &str, block: &Option<String>| {
        properties
            .iter()
            .any(|p| p.key.eq_ignore_ascii_case(name) && &p.block_id == block)
    };
    if !from.eq_ignore_ascii_case(to)
        && properties
            .iter()
            .any(|p| p.key.eq_ignore_ascii_case(from) && has(to, &p.block_id))
    {
        return Err(Error::UnsafePatch(format!(
            "cannot safely rename '{from}' to '{to}' in one property scope"
        )));
    }
    Ok(())
}

/// The JSON files that give a relation an IRI by its name: `mapping.json` under `properties`,
/// and each scheme under `rdf_map`. One that is not JSON is left as it is.
pub(super) fn rename_mapped_terms(
    root: &Path,
    from: &str,
    to: &str,
    docs: &mut Vec<SchemaFile>,
) -> Result<()> {
    if !safe_dir(root, ".notes-app")? {
        return Ok(());
    }
    let mut paths = vec![(crate::mapping::MAPPING_PATH.to_string(), "properties")];
    if safe_dir(root, ".notes-app/schemes")? {
        let dir = root.join(".notes-app/schemes");
        for entry in fs::read_dir(&dir).map_err(|source| io_error(&dir, source))? {
            let entry = entry.map_err(|source| io_error(&dir, source))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.ends_with(".json") && entry.file_type().is_ok_and(|kind| kind.is_file()) {
                paths.push((format!(".notes-app/schemes/{name}"), "rdf_map"));
            }
        }
    }
    paths.sort();
    for (path, member) in paths {
        if !docs.iter().any(|(known, ..)| known == &path) {
            let Some((bytes, revision)) =
                read_app_file(root, &path, Some(MAX_MIGRATION_CONFIG_BYTES))?
            else {
                continue;
            };
            let json = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
            let Ok(value) = serde_json::from_slice::<Value>(json) else {
                continue;
            };
            docs.push((path.clone(), value, bytes, revision, false));
        }
        if let Some((_, value, _, _, modified)) = docs.iter_mut().find(|(known, ..)| known == &path)
            && let Some(terms) = value.get_mut(member).and_then(Value::as_object_mut)
        {
            *modified |= rename_object_key(terms, from, to)?;
        }
    }
    Ok(())
}

/// A file a plan would change: its path, its text now, and its text after.
pub(crate) type PlannedText = (String, String, String);

/// Plans a spec that is not yet a file, as `plan` would once it is, with each file's text.
pub(crate) fn preview(
    vault: &Vault,
    migration_id: &str,
    spec: &[u8],
    data_path: &Path,
) -> Result<(MigrationReport, Vec<PlannedText>)> {
    let data_dir = data_dir(vault, data_path)?;
    let (spec, spec_hash) = parse_spec(migration_id, spec)?;
    let catalog = Catalog::open_read_only(vault.root())?;
    let journal = build_journal(vault, &data_dir, &catalog, &spec, &spec_hash)?;
    let texts = journal
        .changes
        .into_iter()
        .map(|change| (change.path, change.before, change.after))
        .collect();
    Ok((journal.report, texts))
}

/// The folder migration specs are written in, made if it is missing.
pub(crate) fn spec_directory(root: &Path) -> Result<PathBuf> {
    let mut directory = root.to_path_buf();
    for name in [".notes-app", "migrations"] {
        directory.push(name);
        ensure_real_directory(&directory, true)?;
    }
    Ok(directory)
}
