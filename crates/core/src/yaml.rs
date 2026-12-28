//! The one YAML loader. Aliases are copied in full by the parser, so their expanded size is
//! checked first: a few hundred bytes of nested aliases would otherwise exhaust memory.

use std::collections::HashMap;

use yaml_rust2::parser::{Event, Parser};
use yaml_rust2::{Yaml, YamlLoader};

/// Nodes plus scalar bytes that aliases may add to a document.
const MAX_ALIAS_EXPANSION: u64 = 1_000_000;

pub(crate) fn load(text: &str) -> Result<Vec<Yaml>, String> {
    check_aliases(text)?;
    YamlLoader::load_from_str(text).map_err(|error| error.to_string())
}

fn check_aliases(text: &str) -> Result<(), String> {
    if !text.contains('*') {
        return Ok(());
    }
    let mut parser = Parser::new_from_str(text);
    let mut sizes: HashMap<usize, u64> = HashMap::new();
    // Open collections: (anchor id, expanded size so far).
    let mut open: Vec<(usize, u64)> = Vec::new();
    let mut added = 0u64;
    loop {
        let (event, _) = parser.next_token().map_err(|error| error.to_string())?;
        let (anchor, size) = match event {
            Event::StreamEnd => return Ok(()),
            Event::SequenceStart(anchor, _) | Event::MappingStart(anchor, _) => {
                open.push((anchor, 1));
                continue;
            }
            Event::SequenceEnd | Event::MappingEnd => open.pop().unwrap_or((0, 1)),
            Event::Scalar(value, _, anchor, _) => (anchor, 1 + value.len() as u64),
            Event::Alias(id) => {
                let size = sizes.get(&id).copied().unwrap_or(1);
                added = added.saturating_add(size);
                if added > MAX_ALIAS_EXPANSION {
                    return Err("YAML aliases expand past the limit".to_owned());
                }
                (0, size)
            }
            _ => continue,
        };
        if anchor != 0 {
            sizes.insert(anchor, size);
        }
        if let Some(parent) = open.last_mut() {
            parent.1 = parent.1.saturating_add(size);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::load;

    #[test]
    fn nested_aliases_are_refused_before_they_expand() {
        let mut bomb = String::from("a0: &a0 [x,x,x,x,x,x,x,x,x]\n");
        for i in 1..12 {
            let prev = vec![format!("*a{}", i - 1); 9].join(",");
            bomb.push_str(&format!("a{i}: &a{i} [{prev}]\n"));
        }
        assert!(load(&bomb).unwrap_err().contains("limit"));
        assert!(load("a: &a [1, 2]\nb: *a\nc: \"*not an alias\"\n").is_ok());
    }
}
