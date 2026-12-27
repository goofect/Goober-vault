use super::{read_free_form_css, with_theme_names};

fn codes(css: &str) -> Vec<String> {
    read_free_form_css(css)
        .diagnostics
        .into_iter()
        .map(|diagnostic| diagnostic.code)
        .collect()
}

#[test]
fn skips_an_oversized_stylesheet_whole() {
    let css = format!(".item {{ color: red; }}{}", " ".repeat(256 * 1024));
    let loaded = read_free_form_css(&css);

    assert!(loaded.css.is_empty());
    assert_eq!(codes(&css), ["css.too_large"]);
}

#[test]
fn accepts_a_stylesheet_at_the_byte_limit() {
    let mut css = String::from(".item { color: red; }");
    css.push_str(&" ".repeat(256 * 1024 - css.len()));

    let loaded = read_free_form_css(&css);

    assert_eq!(css.len(), 256 * 1024);
    assert!(loaded.css.contains(".item"));
    assert!(loaded.diagnostics.is_empty());
}

#[test]
fn handles_empty_input_and_a_utf8_bom() {
    let empty = read_free_form_css("");
    assert!(empty.css.is_empty());
    assert!(empty.diagnostics.is_empty());

    let with_bom = read_free_form_css("\u{feff}.item { color: red; }");
    assert!(with_bom.css.contains(".item"));
    assert!(!with_bom.css.contains('\u{feff}'));
    assert!(with_bom.diagnostics.is_empty());
}

#[test]
fn preserves_unicode_and_reports_crlf_lines() {
    let loaded = read_free_form_css(
        ".item { content: \"café 雪\"; }\r\n@media (min-width: 1px);\r\n.entry { color: blue; }",
    );

    assert!(loaded.css.contains("café 雪"));
    assert!(loaded.css.contains(".entry"));
    let malformed = loaded
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "css.parse_error")
        .expect("malformed rule diagnostic");
    assert_eq!(malformed.line, Some(2));
}

#[test]
fn drops_blocked_at_rules_and_keeps_allowed_rules() {
    let loaded = read_free_form_css(
        r#"@import url("https://example.test/theme.css");
@namespace svg url("https://example.test/svg");
@media (min-width: 1px) { .item { color: red; } }
@supports (display: grid) { .entry { display: grid; } }
@starting-style { .topic { opacity: 0; } }"#,
    );

    assert!(!loaded.css.contains("@import"));
    assert!(!loaded.css.contains("@namespace"));
    assert!(loaded.css.contains("@starting-style"));
    assert!(loaded.css.contains(".item"));
    assert!(loaded.css.contains(".entry"));
    assert_eq!(
        loaded
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "css.blocked_at_rule")
            .count(),
        2
    );
}

#[test]
fn permits_data_and_theme_asset_urls_but_drops_other_addresses() {
    let loaded = read_free_form_css(
        r#".data { background-image: url("data:image/png;base64,AA=="); }
.asset { background-image: url("free-form/texture.png"); }
.remote { background-image: url("https://example.test/image.png"); }
.parent { background-image: url("../image.png"); }
.absolute { background-image: url("//example.test/image.png"); }
.file { background-image: url("file:///tmp/image.png"); }
.windows { background-image: url("C:/private.png"); }
.unc { background-image: url("\\\\server\\share.png"); }
.rooted { background-image: url("/tmp/image.png"); }
.encoded-parent { background-image: url("free-form/%2e%2e/private.png"); }
.wrong-data { background-image: url("data:text/plain,not-an-image"); }
:root { --external-image: url("https://example.test/custom-property.png"); }"#,
    );

    assert!(loaded.css.contains("data:image/png"));
    assert!(loaded.css.contains("free-form/texture.png"));
    for blocked in [
        "https://example.test/image.png",
        "../image.png",
        "//example.test/image.png",
        "file:///tmp/image.png",
        "C:/private.png",
        r"\\\\server\\share.png",
        "/tmp/image.png",
        "free-form/%2e%2e/private.png",
        "data:text/plain,not-an-image",
        "https://example.test/custom-property.png",
    ] {
        assert!(
            !loaded.css.contains(blocked),
            "serialized CSS retained {blocked}"
        );
    }
    assert_eq!(
        loaded
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "css.blocked_url")
            .count(),
        10
    );
}

#[test]
fn decodes_escaped_url_functions_and_rejects_dynamic_addresses() {
    let loaded = read_free_form_css(
        r#".escaped { background-image: u\72l("https://example.test/a.png"); }
.variable { background-image: url(var(--asset)); }
.variable-set { background-image: image-set(var(--asset) 1x); }
.environment { background-image: image-set(env(asset) 1x); }
.attribute { background-image: image-set(attr(data-source) 1x); }
.cross-fade { background-image: cross-fade(env(asset), url("free-form/safe.png")); }
.image-function { background-image: image(attr(data-source)); }
.remote-set { background-image: image-set("https://example.test/image.png" 1x); }
.literal { background-image: image-set("free-form/a.png" 1x); }"#,
    );

    assert!(!loaded.css.contains("https://example.test/a.png"));
    assert!(!loaded.css.contains("url(var(--asset))"));
    assert!(!loaded.css.contains("image-set(var(--asset)"));
    assert!(!loaded.css.contains("env(asset)"));
    assert!(!loaded.css.contains("attr(data-source)"));
    assert!(!loaded.css.contains("https://example.test/image.png"));
    assert!(loaded.css.contains("free-form/a.png"));
    assert_eq!(
        loaded
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "css.blocked_url")
            .count(),
        8
    );
}

#[test]
fn validates_every_font_face_source() {
    let loaded = read_free_form_css(
        r#"@font-face { font-family: item; src: local("Alpha"); }
@font-face { font-family: entry; src: url("data:font/woff2;base64,AA=="); }
@font-face { font-family: topic; src: url("free-form/font.woff2") format("woff2"); }
@font-face { font-family: owner; src: url("https://example.test/font.woff2"); }
@font-face { font-family: group; src: local("Alpha"), url("../font.woff2"); }
@font-face { font-family: status; src: url("data:image/png;base64,AA=="); }
@font-face { font-family: owner; src: url(var(--font-source)); }"#,
    );

    assert_eq!(
        loaded.css.matches("@font-face").count(),
        3,
        "CSS: {}; diagnostics: {:?}",
        loaded.css,
        loaded.diagnostics
    );
    assert!(loaded.css.contains("local(\"Alpha\")"));
    assert!(loaded.css.contains("data:font/woff2"));
    assert!(loaded.css.contains("free-form/font.woff2"));
    assert_eq!(
        loaded
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "css.blocked_at_rule")
            .count(),
        4,
        "diagnostics: {:?}",
        loaded.diagnostics
    );
}

#[test]
fn drops_a_malformed_rule_and_reports_its_line() {
    let loaded = read_free_form_css("@media (min-width: 1px);\n.valid { color: blue; }");

    assert!(!loaded.css.contains("@media"));
    assert!(loaded.css.contains(".valid"));
    let diagnostic = loaded
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "css.parse_error")
        .expect("malformed rule diagnostic");
    assert_eq!(diagnostic.line, Some(1));
}

#[test]
fn drops_a_malformed_font_face_with_a_parse_diagnostic() {
    let loaded = read_free_form_css(
        "@font-face { font-family: item; src: url(\"free-form/font.woff2\"); invalid declaration; }\n.valid { color: blue; }",
    );

    assert!(!loaded.css.contains("@font-face"));
    assert!(loaded.css.contains(".valid"));
    assert!(
        loaded
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "css.parse_error")
    );
}

#[test]
fn ignores_charset_without_a_diagnostic() {
    let loaded = read_free_form_css("@charset \"UTF-8\"; .item { color: red; }");

    assert!(!loaded.css.contains("@charset"));
    assert!(loaded.css.contains(".item"));
    assert!(loaded.diagnostics.is_empty());
}

#[test]
fn keeps_declarations_in_nested_at_rules() {
    let loaded =
        read_free_form_css(".item { @media (min-width: 1px) { color: red; } color: blue; }");

    assert!(loaded.css.contains("@media (min-width: 1px)"));
    assert!(loaded.css.contains("color: red"));
    assert!(loaded.css.contains("color: blue"));
    assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
}

#[test]
fn keeps_other_at_rules_but_scans_their_addresses() {
    let loaded = read_free_form_css(
        "@page { margin: 1in; }\n@view-transition { navigation: auto; }\n@counter-style item { symbols: url(\"https://example.test/a.png\"); system: cyclic; }\n@supports (background: url(https://example.test/a.png)) { .entry { color: red; } }",
    );

    assert!(loaded.css.contains("@page"));
    assert!(loaded.css.contains("@view-transition"));
    assert!(!loaded.css.contains("example.test"));
    assert!(loaded.css.contains("system: cyclic"));
    assert_eq!(
        codes_of(&loaded),
        ["css.blocked_url", "css.blocked_at_rule"]
    );
}

#[test]
fn a_rule_that_does_not_parse_drops_alone() {
    let loaded = read_free_form_css(
        ".one { color: red; }\n@media (min-width: 1px);\n.two { color: blue; }\n.three { color: green; ??? }\n.four { color: black; }",
    );

    for kept in [".one", ".two", ".three", ".four"] {
        assert!(loaded.css.contains(kept), "dropped {kept}: {}", loaded.css);
    }
    assert!(!loaded.css.contains("@media"));
}

fn codes_of(loaded: &super::FreeFormCss) -> Vec<&str> {
    loaded.diagnostics.iter().map(|d| d.code.as_str()).collect()
}

#[test]
fn a_theme_file_name_sets_and_reads_the_pages_value() {
    let set = read_free_form_css(
        ":root { --color-accent: #2b5b84; }\n[data-part=\"sidebar\"] { --surface-sidebar: #17161a !important; }",
    )
    .css;
    assert!(
        set.contains("--color-accent: #2b5b84;--accent: #2b5b84;"),
        "{set}"
    );
    assert!(
        set.contains("--surface-elevated: #17161a !important;"),
        "{set}"
    );

    // The page's own name, said in the same rule, wins whichever comes first.
    for css in [
        ":root { --accent: red; --color-accent: blue; }",
        ":root { --color-accent: blue; --accent: red; }",
    ] {
        let read = read_free_form_css(css).css;
        assert!(
            read.rfind("--accent: red") > read.rfind("--accent: blue"),
            "{read}"
        );
    }
    // A value made from the page's name would refer to itself.
    let own =
        read_free_form_css(":root { --color-accent: color-mix(in srgb, var(--accent), red); }").css;
    assert!(!own.contains(";--accent:"), "{own}");

    let read = with_theme_names(".item { color: var(--color-accent); }".into());
    assert!(
        read.starts_with(":where(:root){--color-accent:var(--accent);}"),
        "{read}"
    );
    let unread = ".item { color: var(--accent); }".to_string();
    assert_eq!(with_theme_names(unread.clone()), unread);
}

#[test]
fn each_theme_file_color_name_is_the_one_a_theme_sets() {
    for (theme, page) in super::THEME_NAMES {
        let file = serde_json::json!({
            "id": "alpha", "name": "Alpha",
            "tokens": { theme: "#808080" }, "dark": {}
        });
        let document = serde_json::from_value::<crate::theme::ThemeDocument>(file).unwrap();
        // A gray may fail contrast; then only the name itself has to be accepted.
        match crate::theme::preview_theme(&document) {
            Ok(drawn) => assert!(
                drawn
                    .light_css_variables
                    .is_some_and(|light| light.contains_key(page)),
                "{theme} {page}"
            ),
            Err(message) => assert!(!message.contains("not a supported"), "{theme}: {message}"),
        }
    }
}
