//! The core's parser (comrak) against the syntax spec it shares with the editor's parser
//! (Lezer, tested by app/src/features/editor/syntaxFacts.test.ts).

use notes_core::{LinkKind, syntax_facts};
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
