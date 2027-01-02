use super::*;

fn set(property: &str, value: &str) -> LookChange {
    LookChange {
        property: property.into(),
        value: Some(value.into()),
        dark: false,
    }
}

fn unset(property: &str) -> LookChange {
    LookChange {
        property: property.into(),
        value: None,
        dark: false,
    }
}

fn in_dark(change: LookChange) -> LookChange {
    LookChange {
        dark: true,
        ..change
    }
}

fn values(values: &[LookValue]) -> Vec<(&str, &str)> {
    values
        .iter()
        .map(|value| (value.property.as_str(), value.value.as_str()))
        .collect()
}

fn block(id: &str, selector: &str, body: &str) -> String {
    format!("/* style-maker:begin {id} */\n{selector} {{\n{body}}}\n/* style-maker:end {id} */\n")
}

#[test]
fn a_look_is_kept_with_colors_for_dark_and_leaves_when_empty() {
    let one = change_looks(
        None,
        LookTarget::Note,
        "alpha",
        &[set("color", "#102030"), in_dark(set("color", "#e0e0e0"))],
    )
    .unwrap();
    let two = change_looks(
        Some(&one),
        LookTarget::Space,
        "alpha",
        &[set("--text-size", "17px")],
    )
    .unwrap();
    let looks = parse_looks(&two).looks;
    assert_eq!(looks.len(), 2);
    assert_eq!(values(&looks[0].values), [("color", "#102030")]);
    assert_eq!(values(&looks[0].dark), [("color", "#e0e0e0")]);
    assert_eq!(looks[1].target, LookTarget::Space);

    let light_only = change_looks(
        Some(&two),
        LookTarget::Note,
        "alpha",
        &[in_dark(unset("color"))],
    )
    .unwrap();
    assert!(!light_only.contains("\"dark\""));
    let gone = change_looks(
        Some(&light_only),
        LookTarget::Note,
        "alpha",
        &[unset("color")],
    )
    .unwrap();
    assert_eq!(parse_looks(&gone).looks.len(), 1);
    assert!(!gone.contains("\"notes\""));
}

#[test]
fn a_change_keeps_what_the_file_holds_that_this_version_does_not_know() {
    let source = "\u{feff}{\"later\":1,\"version\":1,\"notes\":{\"alpha\":{\"values\":{\"opacity\":\"0\",\"color\":\"red\"},\"why\":\"x\"}}}";
    let read = parse_looks(source);
    assert_eq!(values(&read.looks[0].values), [("color", "red")]);
    assert_eq!(read.problems.len(), 1, "{:?}", read.problems);
    let next = change_looks(Some(source), LookTarget::Note, "alpha", &[unset("color")]).unwrap();
    assert!(next.starts_with('\u{feff}'));
    for kept in ["\"later\": 1", "\"opacity\": \"0\"", "\"why\": \"x\""] {
        assert!(next.contains(kept), "{kept}: {next}");
    }
    for broken in ["not json", "[]", "{\"version\":2}"] {
        assert!(!parse_looks(broken).problems.is_empty(), "{broken}");
        assert!(
            change_looks(
                Some(broken),
                LookTarget::Note,
                "alpha",
                &[set("color", "red")]
            )
            .is_err()
        );
    }
}

#[test]
fn a_look_cannot_hide_what_it_is_on_or_name_an_address() {
    for (property, value) in [
        ("display", "none"),
        ("opacity", "0"),
        ("margin", "-4000px"),
        ("position", "fixed"),
        ("font-size", "0"),
        ("font-size", "1px"),
        ("--text-size", "0px"),
        ("--measure", "1px"),
        ("--measure", "url(x)"),
        ("padding", "9000px"),
        ("border-width", "900px"),
        ("--editor-line-height", "0em"),
        ("--graphic-burst", "-4px"),
        ("color", "nope("),
        ("--other", "1px"),
    ] {
        assert!(
            validate_look_value(property, value).is_err(),
            "{property}: {value}"
        );
    }
    for (property, value) in [
        ("font-size", "18px"),
        ("--measure", "60ch"),
        ("padding", "0 12px"),
        ("border-width", "thin"),
        ("--editor-h1-line-height", "2.08em"),
        ("color", "var(--accent)"),
        ("--font-heading", "\"Alpha Serif\", var(--font-ui)"),
    ] {
        assert_eq!(
            validate_look_value(property, value),
            Ok(()),
            "{property}: {value}"
        );
    }
    assert!(change_looks(None, LookTarget::Note, "Not a tag", &[set("color", "red")]).is_err());
}

#[test]
fn only_a_note_can_name_a_theme_and_not_for_dark_alone() {
    let change = |target, change| change_looks(None, target, "alpha", &[change]);
    let json = change(LookTarget::Note, set("theme", "paper")).unwrap();
    assert_eq!(
        values(&parse_looks(&json).looks[0].values),
        [("theme", "paper")]
    );
    assert!(change(LookTarget::Space, set("theme", "paper")).is_err());
    assert!(change(LookTarget::Note, in_dark(set("theme", "paper"))).is_err());
    for id in ["", "../paper", "a b", "\"]{}"] {
        assert!(change(LookTarget::Note, set("theme", id)).is_err(), "{id}");
    }
    let by_hand = "{\"version\":1,\"spaces\":{\"alpha\":{\"values\":{\"theme\":\"paper\"}}}}";
    assert_eq!(parse_looks(by_hand).problems.len(), 1);
}

#[test]
fn the_app_writes_the_css_and_dark_replaces_light() {
    let json = change_looks(
        None,
        LookTarget::Space,
        "alpha",
        &[
            set("background-color", "#ffffff"),
            in_dark(set("background-color", "#101010")),
        ],
    )
    .unwrap();
    let css = looks_css(&parse_looks(&json).looks);
    let selector = "[data-part=\"space\"][data-style~=\"alpha\"]";
    assert!(css.contains(&format!(
        "{selector} {{\n  background-color: #ffffff;\n  --space-surface: #ffffff;\n}}"
    )));
    assert!(css.contains(&format!(
        ":root[data-theme=\"dark\"] {selector} {{\n  background-color: #101010;"
    )));
    assert!(css.contains("@media (prefers-color-scheme: dark)"));
    // A name the theme files use works in a look as it does in CSS.
    let named = change_looks(
        None,
        LookTarget::Note,
        "beta",
        &[set("color", "var(--color-accent)")],
    )
    .unwrap();
    assert!(looks_css(&parse_looks(&named).looks).contains("--color-accent"));
}

#[test]
fn blocks_are_read_until_the_first_change_moves_them() {
    let note = block(
        "look-alpha",
        "[data-part=\"editor\"][data-style~=\"alpha\"]",
        "  color: red;\n",
    );
    let space = block(
        "space-beta",
        "[data-part=\"space\"][data-style~=\"beta\"]",
        "  --text-size: 17px;\n",
    );
    let tabs = block("tabs", "[data-part=\"tab\"]", "  color: blue;\n");
    let hidden = block(
        "look-gone",
        "[data-part=\"editor\"][data-look~=\"gone\"]",
        "  opacity: 0;\n",
    );
    let css = format!("/* mine */\n.thing {{ color: red; }}\n\n{note}\n{space}\n{tabs}\n{hidden}");
    let looks = read_looks(None, &css);
    assert_eq!(
        looks
            .iter()
            .map(|look| (look.target, look.name.as_str(), look.by_hand.is_none()))
            .collect::<Vec<_>>(),
        [
            (LookTarget::Note, "alpha", true),
            (LookTarget::Space, "beta", true),
            (LookTarget::Note, "gone", false),
            (LookTarget::Space, "gone", false),
        ]
    );
    assert!(!looks_css(&looks).contains("gone"));

    let (json, rest) = move_blocks(&css).unwrap().unwrap();
    assert_eq!(parse_looks(&json).looks.len(), 2);
    assert!(!rest.contains("look-alpha") && !rest.contains("space-beta"));
    // What was not moved, and everything written by hand, stays.
    for kept in ["/* mine */", ".thing", &tabs, &hidden] {
        assert!(rest.contains(kept), "{kept}");
    }
    assert!(move_blocks(&rest).unwrap().is_none());
    // Once there is a file, it is the looks, and a block left behind is hand-written CSS.
    let after = read_looks(Some("{\"version\":1}"), &css);
    assert!(after.iter().all(|look| look.by_hand.is_some()));
}

#[test]
fn a_hard_to_read_look_is_reported_and_still_applies() {
    let vault = tempfile::tempdir().unwrap();
    assert!(problems(vault.path()).is_empty());
    let json = change_looks(
        None,
        LookTarget::Note,
        "alpha",
        &[
            set("color", "#111111"),
            set("background-color", "#ffffff"),
            in_dark(set("background-color", "#000000")),
        ],
    )
    .unwrap();
    std::fs::create_dir_all(vault.path().join(".notes-app")).unwrap();
    std::fs::write(vault.path().join(LOOKS_PATH), &json).unwrap();
    let found = problems(vault.path());
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("hard to read"));
    assert!(looks_css(&parse_looks(&json).looks).contains("#000000"));
}

#[test]
fn a_name_only_the_stylesheet_styles_can_be_given() {
    let source = "/* [data-style~=\"in-a-comment\"] */\n[data-style~=\"alpha\"] em, [data-style~=beta] { color: red; }\n";
    assert_eq!(
        read_looks(None, source)
            .iter()
            .map(|look| (look.name.as_str(), look.by_hand.is_some()))
            .collect::<Vec<_>>(),
        [
            ("alpha", true),
            ("alpha", true),
            ("beta", true),
            ("beta", true)
        ],
        "each for notes and for spaces"
    );
}

#[test]
fn a_note_can_have_its_own_headings_and_graphics() {
    let json = change_looks(
        None,
        LookTarget::Note,
        "alpha",
        &[
            set("--font-heading", "\"Alpha Serif\", var(--font-ui)"),
            set("--graphic-burst", "64px"),
            set("--graphic-curl", "0px"),
            set("--ornament", "#336699"),
        ],
    )
    .unwrap();
    assert_eq!(parse_looks(&json).looks[0].values.len(), 4);
    for (property, value) in [
        ("--font-heading", "url(a)"),
        ("--graphic-burst", "-4px"),
        ("--graphic-curl", "big"),
        ("--ornament", "12px"),
    ] {
        assert!(change_looks(None, LookTarget::Note, "alpha", &[set(property, value)]).is_err());
    }
}
