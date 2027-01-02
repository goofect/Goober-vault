use super::*;
use serde_json::json;

#[test]
fn fenced_code_blocks_match_only_the_first_info_word_of_fenced_blocks() {
    let source = "---\nkey: value\n---\n```view\nalpha\n```\r\n\r\n    ```view\n    indented\n    ```\n\n- item\n\n  ~~~view extra\r\n  {\"id\":\"beta\"}\r\n  ~~~\n\n```viewer\nno\n```\n\n```\nview\n```\n";
    let blocks = fenced_code_blocks(source, "view");
    assert_eq!(
        blocks.iter().map(|b| b.body.as_str()).collect::<Vec<_>>(),
        ["alpha\n", "{\"id\":\"beta\"}\n"]
    );
    assert_eq!((blocks[0].line, blocks[1].line), (4, 14));
    assert!(source[blocks[0].byte_start as usize..].starts_with("```view"));
    assert!(source[blocks[1].byte_start as usize..].starts_with("~~~view"));
    // The rendered HTML carries the same start line, which static views use.
    let html = render_markdown(source).html;
    assert!(html.contains("data-sourcepos=\"14:3-"), "{html}");
    assert!(html.contains("language-view"), "{html}");
}

#[test]
fn sanitizer_keeps_styling() {
    let out = sanitize_html(
        r#"<span style="color: red; font-weight: bold" class="x" data-k="v">hi</span><font color="blue">b</font><details open><summary>s</summary><kbd>K</kbd></details><mark>m</mark><table><tr><td style="background-color: #eee">c</td></tr></table>"#,
    );
    assert!(
        out.contains("color:red") || out.contains("color: red"),
        "{out}"
    );
    assert!(out.contains("font-weight"), "{out}");
    assert!(
        out.contains(r#"class="x""#) && out.contains(r#"data-k="v""#),
        "{out}"
    );
    assert!(out.contains(r#"<font color="blue">"#), "{out}");
    assert!(
        out.contains("<details open") && out.contains("<summary>") && out.contains("<kbd>"),
        "{out}"
    );
    assert!(
        out.contains("<mark>") && out.contains("background-color"),
        "{out}"
    );
}

#[test]
fn sanitizer_drops_only_the_classes_that_cover_the_window() {
    let out = sanitize_html(
        r#"<div class="cm-link-preview-rect-fallback&#32;mine&#9;editor-block-drag-ghost cm-mine query-x">a</div><span class="look-panel">b</span>"#,
    );
    assert_eq!(
        out,
        r#"<div class="mine cm-mine query-x">a</div><span class="">b</span>"#
    );
}

#[test]
fn sanitizer_drops_the_names_the_app_styles_itself_by() {
    let out = sanitize_html(
        r#"<div data-part="palette" data-layer="overlay" DATA-HOOK="alpha" data-panel-kind="editor" data-dock-id="left" data-dialog="palette" data-floating data-space-id="a" data-note-path="Alpha.md" data-scope-id="b" data-style="alpha" data-k="v">x</div>"#,
    );
    for name in [
        "data-part",
        "data-layer",
        "data-hook",
        "data-panel-kind",
        "data-dock-id",
        "data-dialog",
        "data-floating",
        "data-space-id",
        "data-note-path",
        "data-scope-id",
    ] {
        assert!(!out.to_ascii_lowercase().contains(name), "{name}: {out}");
    }
    assert!(
        out.contains(r#"data-style="alpha""#) && out.contains(r#"data-k="v""#),
        "{out}"
    );
}

#[test]
fn sanitizer_removes_active_content() {
    let out = sanitize_html(
        r#"<img src="x.png" onerror="alert(1)"><a href="javascript:alert(1)">a</a><script>alert(1)</script><style>body{display:none}</style><iframe src="https://e.com"></iframe><form><button>b</button></form><span style="position: fixed; inset: 0; z-index: 9; color: red">o</span><input type="checkbox" checked>"#,
    );
    for bad in [
        "onerror",
        "javascript:",
        "<script",
        "alert(1)</",
        "<style",
        "display:none",
        "<iframe",
        "<form",
        "position",
        "inset",
        "z-index",
    ] {
        assert!(!out.contains(bad), "{bad} survived: {out}");
    }
    assert!(out.contains("color"), "{out}");
    assert!(out.contains("disabled"), "{out}");
}

#[test]
fn renders_obsidian_syntax() {
    let r = render_markdown(
        "---\ntags: [a]\n---\n> [!note] Title\n> body\n\nSee [[Entry|the details]] and ==this==.\n",
    );
    assert!(
        !r.html.contains("tags:"),
        "front matter is not shown: {}",
        r.html
    );
    assert!(r.html.contains("data-callout=\"note\""), "{}", r.html);
    assert!(r.html.contains("data-wikilink=\"true\""), "{}", r.html);
    // Source positions are on, so tags carry attributes: `<mark data-sourcepos=…>`.
    assert!(r.html.contains("<mark"), "{}", r.html);
    assert!(r.html.contains("data-sourcepos"), "{}", r.html);
}

#[test]
fn strips_scripts_and_handlers() {
    let r = render_markdown(
        "<script>alert(1)</script><img src=x onerror=alert(1)><a href=\"javascript:alert(1)\">x</a>",
    );
    assert!(!r.html.contains("<script"), "{}", r.html);
    assert!(!r.html.contains("onerror"), "{}", r.html);
    assert!(!r.html.contains("javascript:"), "{}", r.html);
}

#[test]
fn frontmatter_keeps_lists_and_nesting() {
    let a = analyze(
        "---\nfield_text: sample\ntags: [a, b]\nobject_field:\n  nested_field: value\n  list_field: [x]\nnumber_field: 3\nratio_field: 0.5\nboolean_field: false\n---\nbody\n",
    );
    let fm = a.frontmatter.unwrap();
    assert_eq!(
        fm.raw,
        "field_text: sample\ntags: [a, b]\nobject_field:\n  nested_field: value\n  list_field: [x]\nnumber_field: 3\nratio_field: 0.5\nboolean_field: false"
    );
    assert_eq!(
        fm.value.unwrap(),
        json!({"field_text": "sample", "tags": ["a", "b"], "object_field": {"nested_field": "value", "list_field": ["x"]}, "number_field": 3, "ratio_field": 0.5, "boolean_field": false})
    );
    assert!(a.diagnostics.is_empty());
}

#[test]
fn an_empty_front_matter_block_does_not_swallow_the_body() {
    let body = "first part #topic [[Alpha]]\n\n---\n\nsecond part\n";
    let source = format!("---\n---\n{body}");
    for newline in ["\n", "\r\n", "\r"] {
        for bom in ["", "\u{feff}"] {
            let source = format!("{bom}{}", source.replace('\n', newline));
            let a = analyze(&source);
            let fm = a.frontmatter.as_ref().unwrap();
            assert_eq!(
                (fm.raw.as_str(), fm.value.as_ref()),
                ("", Some(&Value::Null))
            );
            assert_eq!(a.tags.len(), 1, "{source:?}");
            assert_eq!(a.links.len(), 1, "{source:?}");
            assert!(a.text.contains("first part"), "{source:?} {:?}", a.text);
            let first = &a.blocks[0];
            assert_eq!(
                (first.kind, first.line_start),
                ("paragraph", 3),
                "{source:?}"
            );
            let text = &source[first.byte_start as usize..first.byte_end as usize];
            assert!(text.starts_with("first part"), "{text:?}");
            assert!(render_markdown(&source).html.contains("first part"));
            let link = &link_spans(&source)[0];
            assert_eq!(&source[link.start..link.end], "[[Alpha]]");
        }
    }
    // Nothing follows, or a third fence: still an empty block and then the body.
    for source in ["---\n---", "---\n---\n"] {
        let a = analyze(source);
        assert!(a.frontmatter.is_some() && a.blocks.is_empty(), "{source:?}");
    }
    let a = analyze("---\n---\n---\nkey: value\n---\n");
    assert_eq!(a.frontmatter.unwrap().raw, "");
}

#[test]
fn invalid_frontmatter_keeps_raw_and_reports() {
    let a = analyze("---\ntags: [a, b\n---\nbody\n");
    let fm = a.frontmatter.unwrap();
    assert_eq!(fm.raw, "tags: [a, b");
    assert!(fm.value.is_none() && fm.error.is_some());
    assert_eq!(a.diagnostics[0].0, DiagnosticKind::InvalidFrontmatter);
}

#[test]
fn blocks_separate_identity_from_location() {
    let a = analyze(
        "# Intro\n\nFirst para ^keep\n\n## Details\n\n- item one ^li\n- item two\n\nAgain ^KEEP\n",
    );
    let kinds: Vec<_> = a.blocks.iter().map(|b| b.kind).collect();
    assert_eq!(
        kinds,
        [
            "heading",
            "paragraph",
            "heading",
            "list",
            "list_item",
            "list_item",
            "paragraph"
        ]
    );
    assert_eq!(a.blocks[2].heading_path.as_deref(), Some("Intro#Details"));
    assert_eq!(a.blocks[1].anchor.as_deref(), Some("keep"));
    assert_eq!(a.blocks[1].anchor_status, Some(AnchorStatus::Primary));
    assert_eq!(a.blocks[4].anchor.as_deref(), Some("li"));
    assert_eq!(
        a.blocks[5].anchor, None,
        "a block without an authored ID has no identity"
    );
    assert_eq!(
        a.blocks[6].anchor_status,
        Some(AnchorStatus::Duplicate),
        "IDs compare case-insensitively"
    );
    assert_eq!(a.diagnostics[0].0, DiagnosticKind::DuplicateBlockId);
    assert_eq!(a.blocks[1].line_start, 3);
}

#[test]
fn byte_ranges_cover_the_exact_source() {
    let src = "---\nk: v\n---\n# Café\n\nPara one\nstill one ^p1\n\n- a\n- b\n";
    let a = analyze(src);
    let text = |i: usize| &src[a.blocks[i].byte_start as usize..a.blocks[i].byte_end as usize];
    assert_eq!(text(0), "# Café");
    assert_eq!(text(1), "Para one\nstill one ^p1");
    assert_eq!(text(3), "- a");
}

#[test]
fn links_and_text_come_from_the_same_parse() {
    let source = "Café 😀: [[Entry#Section|details]], ![[img.png]], [doc](Docs/Spec.md) and [web](https://x.y).\n";
    let a = analyze(source);
    let got: Vec<_> = a
        .links
        .iter()
        .map(|l| (l.target.as_str(), l.kind))
        .collect();
    assert_eq!(
        got,
        [
            ("Entry#Section", LinkKind::Wikilink),
            ("img.png", LinkKind::Embed),
            ("Docs/Spec.md", LinkKind::Markdown)
        ]
    );
    assert!(
        a.text.contains("Café") && !a.text.contains("[["),
        "{}",
        a.text
    );
    let spans = link_spans(source);
    assert_eq!(a.links.len(), spans.len());
    for (link, span) in a.links.iter().zip(spans) {
        assert_eq!(link.kind, span.kind);
        assert_eq!(link.target, span.target);
        assert_eq!(link.wiki, span.wiki);
        assert_eq!(link.start as usize, span.start);
        assert_eq!(link.end as usize, span.end);
        assert_eq!(
            &source[link.start as usize..link.end as usize],
            &source[span.start..span.end]
        );
    }
}

#[test]
fn note_ids_are_prefixed() {
    let r = render_markdown(
        "Ref[^1].\n\nPara ^blk\n\n- item ^item\n\n<div id=\"root\"><span id=\"app\">a</span><b id=\"user-content-own\">b</b></div>\n\n[^1]: one\n",
    );
    let ids: Vec<&str> = attribute_values(&r.html, "id");
    assert_eq!(
        ids,
        [
            "user-content-fnref-1",
            "user-content-^blk",
            "user-content-^item",
            "user-content-root",
            "user-content-app",
            "user-content-own",
            "user-content-fn-1",
        ],
        "{}",
        r.html
    );
}

#[test]
fn in_note_anchor_links_follow_the_prefixed_ids() {
    let r = render_markdown("Ref[^1] and again[^1].\n\n[^1]: one\n");
    let ids = attribute_values(&r.html, "id");
    let hrefs = attribute_values(&r.html, "href");
    assert_eq!(hrefs.len(), 4, "{}", r.html);
    for href in hrefs {
        let target = href.strip_prefix('#').unwrap_or_default();
        assert!(ids.contains(&target), "{href} has no target in {}", r.html);
    }

    // Raw HTML, including a fragment a browser would trim before following it.
    let out = sanitize_html(
        "<div id=\"root\">t</div><a href=\"#root\">a</a><a href=\"&#9; #root\">b</a><a href=\"#user-content-root\">c</a><a href=\"#\">d</a><a href=\"Other.md#root\">e</a><a href=\"https://example.org/#root\">f</a>",
    );
    assert_eq!(
        attribute_values(&out, "href"),
        [
            "#user-content-root",
            "#user-content-root",
            "#user-content-root",
            "#",
            "Other.md#root",
            "https://example.org/#root",
        ],
        "{out}"
    );
    assert_eq!(sanitize_html(&out), out, "sanitizing twice changes nothing");
}

#[test]
fn attributes_that_name_an_id_are_prefixed_with_it() {
    let out = sanitize_html(
        r#"<div aria-labelledby="root  app" aria-describedby="root" aria-controls="root" aria-owns="root" aria-activedescendant="root" aria-details="root" aria-errormessage="root" aria-flowto="root" aria-label="root"><table><tr><td headers="h i">c</td></tr></table></div>"#,
    );
    for name in [
        "aria-describedby",
        "aria-controls",
        "aria-owns",
        "aria-activedescendant",
        "aria-details",
        "aria-errormessage",
        "aria-flowto",
    ] {
        assert_eq!(attribute_values(&out, name), ["user-content-root"], "{out}");
    }
    assert_eq!(
        attribute_values(&out, "aria-labelledby"),
        ["user-content-root user-content-app"],
        "{out}"
    );
    assert_eq!(
        attribute_values(&out, "headers"),
        ["user-content-h user-content-i"],
        "{out}"
    );
    assert_eq!(attribute_values(&out, "aria-label"), ["root"], "{out}");
}

#[test]
fn a_wikilink_to_a_heading_of_the_same_note_keeps_its_target() {
    // A wikilink's `href` names a note or heading, not an element.
    let r =
        render_markdown("See [[#Sub Title]] and [[Other#Head]] and [md](#x).\n\n## Sub Title\n");
    assert_eq!(
        attribute_values(&r.html, "href"),
        ["#Sub%20Title", "Other#Head", "#user-content-x"],
        "{}",
        r.html
    );
}

/// The values of every ` name="…"` attribute, in order.
fn attribute_values<'a>(html: &'a str, name: &str) -> Vec<&'a str> {
    html.split(&format!(" {name}=\""))
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .collect()
}

// REQ-PAT-11: the three Comrak cases the dialect depends on.
#[test]
fn a_link_in_a_padded_table_cell_keeps_its_own_byte_range() {
    let source = "| a | b |\n| --- | --- |\n|    x    |  see [[Alpha\\|shown]] here  |\n";
    let links = analyze(source).links;
    assert_eq!(links.len(), 1);
    let link = &links[0];
    assert_eq!(
        &source[link.start as usize..link.end as usize],
        "[[Alpha\\|shown]]"
    );
}

#[test]
fn a_wikilink_after_same_line_display_math_is_still_a_link() {
    let source = "$$a_1 + [b]$$ then [[Alpha]] and [[Beta]]\n";
    let links = analyze(source).links;
    let targets = links
        .iter()
        .map(|link| link.target.as_str())
        .collect::<Vec<_>>();
    assert_eq!(targets, ["Alpha", "Beta"]);
    for link in &links {
        assert!(source[link.start as usize..link.end as usize].starts_with("[["));
    }
}

#[test]
fn every_wikilink_in_a_front_matter_list_is_a_link() {
    let source = "---\nrelated:\n  - \"[[Alpha]]\"\n  - \"[[Beta]]\"\nmore: [\"[[Gamma]]\", \"[[Delta]]\"]\n---\nbody\n";
    let spelled = crate::link_source::note_property_links(source)
        .iter()
        .map(|link| &source[link.path.clone()])
        .collect::<Vec<_>>();
    assert_eq!(spelled, ["Alpha", "Beta", "Gamma", "Delta"]);
}

#[test]
fn a_block_id_is_not_shown() {
    let html = render_markdown(
        "One item ^abc123\n\n- Two ^d-4\n\n| a |\n|---|\n\n^table\n\nx^2 and `^code`\n",
    )
    .html;
    // The ID stays on the element, so links to it still land; it is not in the text.
    for shown in ["^abc123<", "^d-4<", ">^table<"] {
        assert!(!html.contains(shown), "{html}");
    }
    assert!(
        html.contains("One item") && html.contains("x^2") && html.contains("^code"),
        "{html}"
    );
}

#[test]
fn a_note_nested_past_the_limit_is_shown_as_text() {
    let deep = format!("{}<b>\n", ">".repeat(40_000));
    let started = std::time::Instant::now();
    let html = render_markdown(&deep).html;
    assert!(html.contains("shown as text") && html.contains("&lt;b&gt;"));
    assert!(started.elapsed().as_secs() < 2);
    assert!(!render_markdown("> > a\n").html.contains("shown as text"));
}

#[test]
fn percent_escapes_round_trip_and_a_bad_one_is_refused_or_kept() {
    for value in ["topics/alpha", "a b(c)", "Ἄλφα/β", "100%"] {
        let encoded = percent_encode(value);
        assert!(!encoded.contains([' ', '(', ')']));
        assert_eq!(percent_decode_strict(&encoded).as_deref(), Some(value));
        assert_eq!(percent_decode(&encoded), value);
    }
    for bad in ["%zz", "%+1", "%4", "%FF"] {
        assert_eq!(percent_decode_strict(bad), None);
        assert_eq!(percent_decode(bad), bad);
    }
}

#[test]
fn a_library_link_is_a_citation_in_any_case_and_with_a_bare_percent() {
    let note = "[Alpha](Ref:work/alpha) and [Beta](<ref:work/100% of%20beta>)\n";
    let cited: Vec<_> = analyze(note)
        .citations
        .into_iter()
        .map(|citation| citation.article_id)
        .collect();
    assert_eq!(cited, ["alpha", "100% of beta"]);
}
