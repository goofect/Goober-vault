//! Re-reading a patched note, so a patch that reaches further than its property is refused
//! before anything is written.

use super::*;

/// A front matter patch must leave YAML that parses and change no other property.
pub(super) fn check_front_matter_patch(before: &str, after: &str, key: &str) -> Result<()> {
    let refused = |what: &str| {
        Err(Error::UnsafePatch(format!(
            "editing '{key}' here would {what}; edit the note's source instead"
        )))
    };
    // Front matter that already does not parse is still editable line by line.
    if let Some(old) = front_matter_without(before, key) {
        match front_matter_without(after, key) {
            None => return refused("leave front matter that is not valid YAML"),
            Some(new) if new != old => return refused("change another front matter property"),
            Some(_) => {}
        }
    }
    if other_properties(before, key) != other_properties(after, key) {
        return refused("change another property");
    }
    Ok(())
}

/// The front matter's YAML documents without `key`, or `None` when it does not parse.
fn front_matter_without(source: &str, key: &str) -> Option<Vec<Yaml>> {
    let lines = line_table(source);
    let text = frontmatter_bounds(source, &lines).map_or("", |(start, end)| &source[start..end]);
    let mut documents = YamlLoader::load_from_str(text).ok()?;
    if documents.is_empty() {
        documents.push(Yaml::Null);
    }
    for document in &mut documents {
        match document {
            // No front matter and an empty one both hold no keys.
            Yaml::Null => *document = Yaml::Hash(Default::default()),
            Yaml::Hash(map) => {
                *map = std::mem::take(map)
                    .into_iter()
                    .filter(|(name, _)| {
                        let name = match name {
                            Yaml::String(s) | Yaml::Real(s) => s.clone(),
                            other => json_from_yaml(other).to_string(),
                        };
                        !name.eq_ignore_ascii_case(key)
                    })
                    .collect();
            }
            _ => {}
        }
    }
    Some(documents)
}

/// Every property but the front matter `key`, without block identities: a front matter patch
/// leaves the body's bytes alone.
fn other_properties(source: &str, key: &str) -> Vec<(PropertyOrigin, String, Value)> {
    extract_properties(source, &analyze(source), &[])
        .properties
        .into_iter()
        .filter(|p| !(p.origin == PropertyOrigin::Frontmatter && p.key.eq_ignore_ascii_case(key)))
        .map(|p| (p.origin, p.key, p.value))
        .collect()
}
