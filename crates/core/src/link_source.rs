//! Where the pieces of a link sit in a note's text, for the code that rewrites them. The
//! links themselves are comrak's (`markdown`): this only finds their parts, so that a
//! rewrite replaces exactly a name or a fragment and leaves every other byte alone.

use std::ops::Range;

use yaml_rust2::{Yaml, YamlLoader};

use crate::markdown::{link_spans, split_relation};
use crate::metadata::{frontmatter_bounds, line_table};

/// The parts of one link, as byte ranges of its source text.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LinkParts {
    /// The note or file name, without its fragment.
    pub path: Range<usize>,
    /// What follows the `#`, without it.
    pub fragment: Option<Range<usize>>,
}

/// The parts of the link whose whole source text is `raw` and whose target comrak read as
/// `target`. `None` when they cannot be found for certain, as for a `[text][reference]` link.
pub(crate) fn link_parts(raw: &str, wiki: bool, target: &str) -> Option<LinkParts> {
    if wiki {
        let open = raw.find("[[")? + 2;
        let close = raw.rfind("]]")?;
        return Some(wiki_parts(raw.get(open..close)?, open));
    }
    // From the end: a label may hold links and images of its own, and a title may hold `](`.
    raw.rmatch_indices("](").find_map(|(at, _)| {
        let start = after_blank(raw, at + 2);
        let (url, source) = destination_at(raw, start)?;
        // comrak decides what this destination names, escapes and entities included.
        let read = link_spans(&format!("[x]({})", &raw[source]));
        if read.first().is_none_or(|span| span.target != target) {
            return None;
        }
        let text = &raw[url.clone()];
        // The `#` of `&#38;` is part of an entity, not the start of a fragment.
        let hash = text
            .match_indices('#')
            .map(|(i, _)| i)
            .find(|&i| !text[..i].ends_with('&'));
        Some(LinkParts {
            path: url.start..url.start + hash.unwrap_or(text.len()),
            fragment: hash.map(|i| url.start + i + 1..url.end),
        })
    })
}

/// The parts of what stands between `[[` and `]]`, which starts at `offset`.
fn wiki_parts(inner: &str, offset: usize) -> LinkParts {
    let end = match inner.find('|') {
        // In a table cell the alias bar is written `\|`, and the backslash is the table's.
        Some(bar) if inner[..bar].ends_with('\\') => bar - 1,
        Some(bar) => bar,
        None => inner.len(),
    };
    // A relation written before the name stays where it is when the name is rewritten.
    let start = inner.len() - split_relation(inner).1.len();
    let hash = inner[start..end].find('#').map(|i| start + i);
    LinkParts {
        path: offset + start..offset + hash.unwrap_or(end),
        fragment: hash.map(|i| offset + i + 1..offset + end),
    }
}

/// Past the spaces and line breaks that may stand before a destination, and past the `>`
/// that continues a quote on a new line.
fn after_blank(raw: &str, mut at: usize) -> usize {
    let bytes = raw.as_bytes();
    let mut new_line = false;
    while let Some(&byte) = bytes.get(at) {
        match byte {
            b'\n' | b'\r' => new_line = true,
            b' ' | b'\t' => {}
            b'>' if new_line => {}
            _ => break,
        }
        at += 1;
    }
    at
}

/// The CommonMark destination that starts at `start`: the URL, and the URL with its `<…>`.
fn destination_at(raw: &str, start: usize) -> Option<(Range<usize>, Range<usize>)> {
    let bytes = raw.as_bytes();
    let angle = bytes.get(start) == Some(&b'<');
    let mut at = start + usize::from(angle);
    let mut depth = 0usize;
    while let Some(&byte) = bytes.get(at) {
        match byte {
            b'\\' if bytes.get(at + 1).is_some_and(u8::is_ascii_punctuation) => at += 1,
            b'>' if angle => return Some((start + 1..at, start..at + 1)),
            b'\n' | b'\r' if angle => return None,
            _ if angle => {}
            b'(' => depth += 1,
            b')' if depth == 0 => break,
            b')' => depth -= 1,
            _ if byte.is_ascii_whitespace() => break,
            _ => {}
        }
        at += 1;
    }
    (!angle && at > start).then_some((start..at, start..at))
}

/// A `[[link]]` that is a whole quoted front matter value, which a relation reads as a link
/// (REQ-ONT-01). An unquoted `[[x]]` is a YAML list, not a link.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PropertyLink {
    /// What stands between the brackets, with the quoting undone.
    pub target: String,
    /// The note or file name as written, in the text that was searched.
    pub path: Range<usize>,
    /// The relation written before the name, if the link states one.
    pub relation: Option<Range<usize>>,
    quote: char,
}

impl PropertyLink {
    /// `name` as it must be written inside this value's quotes.
    pub(crate) fn quoted(&self, name: &str) -> String {
        if self.quote == '\'' {
            name.replace('\'', "''")
        } else {
            name.replace('\\', "\\\\").replace('"', "\\\"")
        }
    }
}

/// The property links of a note's front matter, with ranges into `source`.
pub(crate) fn note_property_links(source: &str) -> Vec<PropertyLink> {
    let Some((start, end)) = frontmatter_bounds(source, &line_table(source)) else {
        return Vec::new();
    };
    let mut links = property_links(source.get(start..end).unwrap_or_default());
    for link in &mut links {
        link.path = link.path.start + start..link.path.end + start;
        link.relation = link
            .relation
            .take()
            .map(|range| range.start + start..range.end + start);
    }
    links
}

/// The property links written in `yaml`.
pub(crate) fn property_links(yaml: &str) -> Vec<PropertyLink> {
    if !yaml.contains("[[") {
        return Vec::new();
    }
    let Ok(before) = YamlLoader::load_from_str(yaml) else {
        return Vec::new();
    };
    let mut links = Vec::new();
    for (open, _) in yaml.match_indices("[[") {
        let inner_at = open + 2;
        let Some(length) = yaml[inner_at..].find("]]") else {
            break;
        };
        let inner = &yaml[inner_at..inner_at + length];
        if inner.contains(['\n', '\r']) || inner.contains("[[") {
            continue;
        }
        let quote = yaml[..open]
            .trim_end_matches([' ', '\t'])
            .chars()
            .next_back();
        let Some(quote @ ('"' | '\'')) = quote else {
            continue;
        };
        let after = yaml[inner_at + length + 2..].trim_start_matches([' ', '\t']);
        if !after.starts_with(quote) {
            continue;
        }
        let path = wiki_parts(inner, inner_at).path;
        // Not in a comment, a key or a longer text: changing this name must change the
        // value of one or more whole links and nothing else.
        let probe = format!("{}link-probe{}", &yaml[..path.start], &yaml[path.end..]);
        let mut changed = 0;
        let same_shape = YamlLoader::load_from_str(&probe).is_ok_and(|probe| {
            probe.len() == before.len()
                && before
                    .iter()
                    .zip(&probe)
                    .all(|(a, b)| only_links_differ(a, b, &mut changed))
        });
        if !same_shape || changed == 0 {
            continue;
        }
        let target = if quote == '\'' {
            inner.replace("''", "'")
        } else {
            inner.replace("\\\"", "\"").replace("\\\\", "\\")
        };
        let target = split_relation(&target).1.to_string();
        // A relation name needs no quoting, so it stands in the text as it reads.
        let relation = split_relation(inner).0.and_then(|name| {
            let start = inner_at + inner.find(name)?;
            Some(start..start + name.len())
        });
        links.push(PropertyLink {
            target,
            path,
            relation,
            quote,
        });
    }
    links
}

fn only_links_differ(a: &Yaml, b: &Yaml, changed: &mut usize) -> bool {
    match (a, b) {
        (Yaml::Array(a), Yaml::Array(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|(a, b)| only_links_differ(a, b, changed))
        }
        (Yaml::Hash(a), Yaml::Hash(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|((ka, a), (kb, b))| ka == kb && only_links_differ(a, b, changed))
        }
        (Yaml::String(a), Yaml::String(b)) if a != b => {
            *changed += 1;
            let a = a.trim();
            a.starts_with("[[") && a.ends_with("]]")
        }
        _ => a == b,
    }
}
