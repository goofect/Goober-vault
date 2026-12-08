//! Syntax census: counts which Obsidian-flavoured Markdown a vault actually uses, so the
//! editor builds only what is needed. Line-based and fence-aware: nothing inside a fenced
//! code block is counted except the fence's language.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use crate::vault::{EntryKind, Vault};

#[derive(Debug, Default, Clone, Serialize)]
pub struct Feature {
    /// How many times it appears in the vault.
    pub occurrences: u64,
    /// How many notes use it at least once.
    pub notes: u64,
}

#[derive(Debug, Default, Serialize)]
pub struct Census {
    pub notes: u64,
    pub note_bytes: u64,
    pub largest_note: Option<(String, u64)>,
    pub notes_over_50k_words: Vec<String>,
    pub features: BTreeMap<&'static str, Feature>,
    pub code_languages: BTreeMap<String, u64>,
    pub callout_types: BTreeMap<String, u64>,
    pub frontmatter_keys: BTreeMap<String, u64>,
    pub attachment_types: BTreeMap<String, u64>,
}

macro_rules! re {
    ($name:ident, $pat:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pat).unwrap());
    };
}

re!(CALLOUT, r"^\s*(?:>\s*)+\[!([A-Za-z0-9_-]+)\]");
re!(EMBED, r"!\[\[[^\]]+\]\]");
re!(WIKILINK, r"(?:^|[^!])\[\[[^\]]+\]\]");
re!(BLOCK_ID, r"\s\^[A-Za-z0-9-]+\s*$");
re!(FOOTNOTE_REF, r"\[\^[^\]\s]+\](?:[^:]|$)");
re!(FOOTNOTE_INLINE, r"\^\[[^\]]+\]");
re!(
    INLINE_MATH,
    r"(?:^|[^$\\])\$[^\s$](?:[^$]*[^\s$])?\$(?:[^$\d]|$)"
);
re!(
    TABLE_DELIM,
    r"^\s*\|?\s*:?-{3,}:?\s*(?:\|\s*:?-{3,}:?\s*)+\|?\s*$"
);
re!(HIGHLIGHT, r"==[^=\s](?:[^=]*[^=\s])?==");
re!(TAG, r"(?:^|\s)#[A-Za-z_][\w/-]*");
re!(TASK, r"^\s*[-*+]\s+\[[ xX]\]\s");
re!(
    HTML_TAG,
    r"<(?:div|span|details|summary|iframe|img|br|sup|sub|u|font|center|table)\b"
);
re!(FM_KEY, r"^([A-Za-z0-9_][A-Za-z0-9 _-]*):");

/// Counts for one note before they are merged into the vault's totals.
#[derive(Default)]
struct Tally(BTreeMap<&'static str, u64>);

impl Tally {
    fn add(&mut self, name: &'static str, n: usize) {
        if n > 0 {
            *self.0.entry(name).or_default() += n as u64;
        }
    }
}

pub fn census(vault: &Vault) -> Census {
    let mut c = Census::default();

    for e in vault.entries() {
        if e.kind == EntryKind::Attachment {
            let ext = e
                .name
                .rsplit_once('.')
                .map(|(_, x)| x.to_lowercase())
                .unwrap_or_default();
            *c.attachment_types.entry(ext).or_default() += 1;
        }
    }

    for note in vault.notes() {
        let path = note.path.clone();
        // A census is a read-only pass and keeps only one note body in memory at a time.
        // Failures are already recorded on the vault as diagnostics.
        let Ok((file, _lossy)) = vault.read_note_lossy(&path) else {
            continue;
        };
        let text = file.text_lossy();
        c.notes += 1;
        c.note_bytes += file.revision.size;
        if c.largest_note
            .as_ref()
            .is_none_or(|(_, b)| file.revision.size > *b)
        {
            c.largest_note = Some((path.clone(), file.revision.size));
        }
        if text.split_whitespace().count() > 50_000 {
            c.notes_over_50k_words.push(path.clone());
        }

        let mut t = Tally::default();
        let mut lines = text.lines().peekable();

        // Front matter: only at the very top, between two `---` lines.
        if lines.peek().is_some_and(|l| l.trim_end() == "---") {
            lines.next();
            t.add("frontmatter", 1);
            for l in lines.by_ref() {
                if l.trim_end() == "---" {
                    break;
                }
                if let Some(k) = FM_KEY.captures(l) {
                    *c.frontmatter_keys
                        .entry(k[1].trim().to_string())
                        .or_default() += 1;
                }
            }
        }

        let mut fence: Option<String> = None; // the opening fence, while inside a code block
        let mut in_math_block = false;
        let mut in_comment_block = false;
        for line in lines {
            let trimmed = line.trim_start();
            if let Some(open) = &fence {
                if trimmed.starts_with(open.as_str())
                    && trimmed
                        .trim_end()
                        .chars()
                        .all(|ch| ch == open.chars().next().unwrap())
                {
                    fence = None;
                }
                continue;
            }
            if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                let marker: String = trimmed
                    .chars()
                    .take_while(|ch| *ch == '`' || *ch == '~')
                    .collect();
                let lang = trimmed[marker.len()..]
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_lowercase();
                *c.code_languages
                    .entry(if lang.is_empty() {
                        "(none)".into()
                    } else {
                        lang
                    })
                    .or_default() += 1;
                t.add("code_blocks", 1);
                fence = Some(marker);
                continue;
            }
            if trimmed.trim_end() == "$$" {
                if !in_math_block {
                    t.add("math_blocks", 1);
                }
                in_math_block = !in_math_block;
                continue;
            }
            if in_math_block {
                continue;
            }
            // Keep only the parts of the line outside `%% comments %%`, which may span lines.
            let mut visible = String::with_capacity(line.len());
            for (i, part) in line.split("%%").enumerate() {
                if i > 0 {
                    in_comment_block = !in_comment_block;
                    if in_comment_block {
                        t.add("comments", 1);
                    }
                }
                if !in_comment_block {
                    visible.push_str(part);
                }
            }
            let line = visible.as_str();
            let trimmed = line.trim_start();

            if let Some(cap) = CALLOUT.captures(line) {
                t.add("callouts", 1);
                *c.callout_types.entry(cap[1].to_lowercase()).or_default() += 1;
            }
            t.add("embeds", EMBED.find_iter(line).count());
            t.add("wikilinks", WIKILINK.find_iter(line).count());
            t.add("block_ids", usize::from(BLOCK_ID.is_match(line)));
            if trimmed.starts_with("[^") && trimmed.contains("]:") {
                t.add("footnote_definitions", 1);
            } else {
                t.add("footnote_refs", FOOTNOTE_REF.find_iter(line).count());
            }
            t.add("inline_footnotes", FOOTNOTE_INLINE.find_iter(line).count());
            t.add("inline_math", INLINE_MATH.find_iter(line).count());
            t.add("tables", usize::from(TABLE_DELIM.is_match(line)));
            t.add("highlights", HIGHLIGHT.find_iter(line).count());
            t.add("tags", TAG.find_iter(line).count());
            t.add("tasks", usize::from(TASK.is_match(line)));
            t.add("raw_html", HTML_TAG.find_iter(line).count());
        }

        for (name, n) in t.0 {
            let f = c.features.entry(name).or_default();
            f.occurrences += n;
            f.notes += 1;
        }
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn counts_syntax_outside_code() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("a.md"),
            "---\ntags: [x]\naliases: []\n---\n\
             > [!warning] Careful\n> body\n\n\
             See [[B]] and ![[img.png]] and ==this== #fixture ^blk1\n\
             Footnote[^1] and $x^2$ inline.\n\n\
             [^1]: the note\n\n\
             | a | b |\n| --- | --- |\n| 1 | 2 |\n\n\
             %% hidden [[NotALink]] %%\n\n\
             ```dataview\nTABLE [[ignored]]\n```\n\
             $$\nE = mc^2\n$$\n\
             - [ ] task\n",
        )
        .unwrap();
        fs::write(dir.path().join("img.png"), [0u8]).unwrap();
        let v = Vault::open(dir.path()).unwrap();
        let c = census(&v);
        let n = |k: &str| c.features.get(k).map(|f| f.occurrences).unwrap_or(0);
        assert_eq!(n("frontmatter"), 1);
        assert_eq!(n("callouts"), 1);
        assert_eq!(n("wikilinks"), 1, "link in comment and code is not counted");
        assert_eq!(n("embeds"), 1);
        assert_eq!(n("highlights"), 1);
        assert_eq!(n("tags"), 1);
        assert_eq!(n("block_ids"), 1);
        assert_eq!(n("footnote_refs"), 1);
        assert_eq!(n("footnote_definitions"), 1);
        assert_eq!(n("inline_math"), 1);
        assert_eq!(n("math_blocks"), 1);
        assert_eq!(n("tables"), 1);
        assert_eq!(n("comments"), 1);
        assert_eq!(n("code_blocks"), 1);
        assert_eq!(n("tasks"), 1);
        assert_eq!(c.code_languages.get("dataview"), Some(&1));
        assert_eq!(c.callout_types.get("warning"), Some(&1));
        assert_eq!(c.frontmatter_keys.get("aliases"), Some(&1));
        assert_eq!(c.attachment_types.get("png"), Some(&1));
    }
}
