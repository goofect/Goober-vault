//! The core's parser (comrak) against the syntax spec it shares with the editor's parser
//! (Lezer, tested by app/src/features/editor/syntaxFacts.test.ts).

use notes_core::{LinkKind, render_markdown, syntax_facts};
use serde_json::Value;

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| a.iter().map(|s| s.as_str().unwrap().to_string()).collect())
        .unwrap_or_default()
}

fn pairs(v: &Value) -> Vec<(String, String)> {
    v.as_array()
        .map(|a| {
            a.iter()
                .map(|p| {
                    (
                        p[0].as_str().unwrap().to_string(),
                        p[1].as_str().unwrap().to_string(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn comrak_meets_the_shared_syntax_spec() {
    let spec: Value =
        serde_json::from_str(include_str!("../../../spec/obsidian-syntax.json")).unwrap();
    let mut failures = Vec::new();
    for case in spec["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let f = syntax_facts(case["markdown"].as_str().unwrap());
        let links: Vec<(String, String)> = f
            .links
            .iter()
            .map(|(k, t)| {
                let k = match k {
                    LinkKind::Wikilink => "wikilink",
                    LinkKind::Embed => "embed",
                    LinkKind::Markdown => "markdown",
                };
                (k.to_string(), t.clone())
            })
            .collect();
        let headings: Vec<(String, String)> = f
            .headings
            .iter()
            .map(|(l, t)| (l.to_string(), t.clone()))
            .collect();
        let want_headings: Vec<(String, String)> = case["headings"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|h| (h[0].to_string(), h[1].as_str().unwrap().to_string()))
                    .collect()
            })
            .unwrap_or_default();
        let checks = [
            (
                "links",
                format!("{links:?}"),
                format!("{:?}", pairs(&case["links"])),
            ),
            (
                "relations",
                format!("{:?}", f.relations),
                format!("{:?}", pairs(&case["relations"])),
            ),
            (
                "tags",
                format!("{:?}", f.tags),
                format!("{:?}", strings(&case["tags"])),
            ),
            (
                "block_ids",
                format!("{:?}", f.block_ids),
                format!("{:?}", pairs(&case["block_ids"])),
            ),
            (
                "headings",
                format!("{headings:?}"),
                format!("{want_headings:?}"),
            ),
            (
                "callouts",
                format!("{:?}", f.callouts),
                format!("{:?}", strings(&case["callouts"])),
            ),
        ];
        for (what, got, want) in checks {
            if got != want {
                failures.push(format!("{name}: {what}\n   got {got}\n  want {want}"));
            }
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

/// The text of some HTML, without its tags.
fn shown(html: &str) -> String {
    html.split('<')
        .map(|part| part.split_once('>').map_or(part, |(_, text)| text))
        .collect::<String>()
        .trim()
        .to_string()
}

/// A table edited in place writes to the cells the core reads (REQ-EDT-23). The editor's side
/// is app/src/features/editor/tableEdit.test.ts.
#[test]
fn comrak_splits_table_rows_as_the_editor_does() {
    let spec: Value = serde_json::from_str(include_str!("../../../spec/table-cells.json")).unwrap();
    for case in spec["cases"].as_array().unwrap() {
        let html = render_markdown(case["markdown"].as_str().unwrap()).html;
        let got: Vec<Vec<String>> = html
            .split("<tr")
            .skip(1)
            .map(|row| {
                let cells = row.replace("<th ", "<td ");
                cells
                    .split("<td ")
                    .skip(1)
                    .map(|cell| shown(&format!("<td {cell}")))
                    .collect()
            })
            .collect();
        // A cell's Markdown is drawn as the same words in a paragraph.
        let want: Vec<Vec<String>> = case["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                strings(row)
                    .iter()
                    .map(|cell| shown(&render_markdown(cell).html))
                    .collect()
            })
            .collect();
        assert_eq!(got, want, "{}: {html}", case["name"]);
    }
}
