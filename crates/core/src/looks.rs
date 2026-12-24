//! Looks for single notes, for spaces and for parts of the window (REQ-WRK-30, REQ-WRK-31, REQ-WRK-35). A look is one style-maker block in the vault's own
//! stylesheet, whose selector is the note with that style tag:
//!
//! ```css
//! /* style-maker:begin look-alpha */
//! [data-part="editor"][data-look~="alpha"] {
//!   font-size: 18px;
//! }
//! /* style-maker:end look-alpha */
//! ```
//!
//! The catalog says which note has which look, so nothing is written into a note. A layout file
//! says which space has which look. The look of every space, of the tabs, of the status bar and
//! of the menus needs no name, since there is one of each.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::css::MAX_FREE_FORM_CSS_BYTES;
use crate::free_form::STYLESHEET_PATH;
use crate::style_maker::{
    BlockStatus, MakerWriteError, StyleBlockModel, StyleDeclaration, read_blocks, remove_block,
    valid_style_tag, write_block,
};
use crate::{Error, Result};

/// What a look is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum LookTarget {
    Note,
    Space,
    /// Every space at once. Like the ones below, its look has no name.
    AllSpaces,
    Tabs,
    StatusBar,
    Menus,
}

impl LookTarget {
    const ALL: [Self; 6] = [
        Self::Note,
        Self::Space,
        Self::AllSpaces,
        Self::Tabs,
        Self::StatusBar,
        Self::Menus,
    ];

    /// The block id and the part, for a look there is only one of.
    fn only(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Note | Self::Space => None,
            Self::AllSpaces => Some(("all-spaces", "space")),
            Self::Tabs => Some(("tabs", "tab")),
            Self::StatusBar => Some(("status-bar", "statusbar")),
            Self::Menus => Some(("menus", "menu")),
        }
    }

    /// What a block id starts with, for a look with a name.
    fn prefix(self) -> &'static str {
        if self == Self::Note {
            "look-"
        } else {
            "space-"
        }
    }

    /// The look's name in a block id, when the block is for this target.
    fn name_in(self, id: &str) -> Option<&str> {
        match self.only() {
            Some((only, _)) => (id == only).then_some(""),
            None => id
                .strip_prefix(self.prefix())
                .filter(|name| valid_style_tag(name)),
        }
    }

    fn takes(self, name: &str) -> bool {
        match self.only() {
            Some(_) => name.is_empty(),
            None => valid_style_tag(name),
        }
    }

    fn block_id(self, name: &str) -> String {
        self.only().map_or_else(
            || format!("{}{name}", self.prefix()),
            |(id, _)| id.to_owned(),
        )
    }

    fn selector(self, name: &str) -> String {
        match self.only() {
            Some((_, part)) => format!("[data-part=\"{part}\"]"),
            None if self == Self::Note => {
                format!("[data-part=\"editor\"][data-look~=\"{name}\"]")
            }
            None => format!("[data-part=\"space\"][data-style~=\"{name}\"]"),
        }
    }

    /// Whether a block's one selector is this look's. A note's look made before it had an
    /// attribute of its own names `data-style`, and is written the new way at its next change.
    fn is_selector(self, selector: &str, name: &str) -> bool {
        selector == self.selector(name)
            || (self == Self::Note
                && selector == format!("[data-part=\"editor\"][data-style~=\"{name}\"]"))
    }
}

/// One property of a look and its CSS value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct LookValue {
    pub property: String,
    pub value: String,
}

/// One change to a look: a new value, or none to take the property out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct LookChange {
    pub property: String,
    pub value: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct NoteLook {
    pub target: LookTarget,
    /// The style tag, which is also the look's name. Empty for a look there is only one of.
    pub name: String,
    pub values: Vec<LookValue>,
    /// Why only the stylesheet itself can change this look. Absent when the controls can.
    pub by_hand: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, TS)]
pub struct NoteLooks {
    pub looks: Vec<NoteLook>,
    /// The look of each note that has one, by path.
    pub notes: BTreeMap<String, String>,
}

/// The style tags the text of a stylesheet names, in order and once each.
fn tags_named(css: &str) -> Vec<String> {
    let mut tags = Vec::<String>::new();
    let named = ["data-style", "data-look"]
        .into_iter()
        .flat_map(|attribute| css.split(attribute).skip(1));
    for rest in named {
        let tag = rest
            .trim_start_matches([' ', '~', '|', '^', '$', '*', '=', '"', '\''])
            .split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'))
            .next()
            .unwrap_or_default();
        if valid_style_tag(tag) && !tags.iter().any(|known| known == tag) {
            tags.push(tag.to_owned());
        }
    }
    tags
}

/// The looks of a stylesheet: first the ones the controls made, then every other style tag
/// it names, which a note or a space can have too.
pub fn read_looks(source: &str) -> Vec<NoteLook> {
    let blocks = read_blocks(source);
    let mut looks = Vec::<NoteLook>::new();
    for block in &blocks.blocks {
        let Some((target, name)) = LookTarget::ALL
            .into_iter()
            .find_map(|target| Some((target, target.name_in(&block.id)?)))
        else {
            continue;
        };
        if looks
            .iter()
            .any(|look| look.target == target && look.name == name)
        {
            continue;
        }
        let (values, by_hand) = match &block.status {
            BlockStatus::Recognized(model) if matches!(&model.selectors[..], [one] if target.is_selector(one, name)) => {
                (
                    model
                        .declarations
                        .iter()
                        .map(|declaration| LookValue {
                            property: declaration.property.clone(),
                            value: declaration.value.clone(),
                        })
                        .collect(),
                    None,
                )
            }
            BlockStatus::Recognized(_) => (Vec::new(), Some("its selector was changed".to_owned())),
            BlockStatus::Custom { reason } => (Vec::new(), Some(reason.clone())),
        };
        looks.push(NoteLook {
            target,
            name: name.to_owned(),
            values,
            by_hand,
        });
    }
    // The filtered text has no comments, so a tag named in one is not a look.
    for name in tags_named(&crate::css::read_free_form_css(source).css) {
        if !looks.iter().any(|look| look.name == name) {
            looks.extend(
                [LookTarget::Note, LookTarget::Space].map(|target| NoteLook {
                    target,
                    name: name.clone(),
                    values: Vec::new(),
                    by_hand: Some("it is written by hand".to_owned()),
                }),
            );
        }
    }
    looks
}

fn refused(error: MakerWriteError) -> Error {
    Error::InvalidQuery(error.to_string())
}

fn hand_written(name: &str, reason: &str) -> Error {
    Error::InvalidQuery(format!(
        "The look \"{name}\" can only be changed in the CSS file: {reason}."
    ))
}

/// The stylesheet with `changes` made to one look and every other byte as it was. A look
/// that is not there is added, and one left with no property is taken out.
pub fn change_look(
    source: &str,
    target: LookTarget,
    name: &str,
    changes: &[LookChange],
) -> Result<String> {
    if !target.takes(name) {
        return Err(Error::InvalidQuery(format!(
            "\"{name}\" cannot name a look. Use a lowercase letter first, then up to 31 lowercase letters, digits and hyphens."
        )));
    }
    let id = target.block_id(name);
    let looks = read_looks(source);
    let current = looks
        .iter()
        .find(|look| look.target == target && look.name == name);
    if let Some(NoteLook {
        by_hand: Some(reason),
        ..
    }) = current
    {
        return Err(hand_written(name, reason));
    }
    let mut declarations = current.map_or_else(Vec::new, |look| {
        look.values
            .iter()
            .map(|value| StyleDeclaration {
                property: value.property.clone(),
                value: value.value.clone(),
            })
            .collect()
    });
    for change in changes {
        let place = declarations
            .iter()
            .position(|declaration| declaration.property == change.property);
        match (&change.value, place) {
            (Some(value), Some(place)) => declarations[place].value.clone_from(value),
            (Some(value), None) => declarations.push(StyleDeclaration {
                property: change.property.clone(),
                value: value.clone(),
            }),
            (None, Some(place)) => {
                declarations.remove(place);
            }
            (None, None) => {}
        }
    }
    let next = if declarations.is_empty() {
        remove_block(source, &id)
    } else {
        write_block(
            source,
            &id,
            &StyleBlockModel {
                selectors: vec![target.selector(name)],
                declarations,
            },
        )
    }
    .map_err(refused)?;
    if next.len() > MAX_FREE_FORM_CSS_BYTES {
        return Err(Error::InvalidQuery(
            "The CSS file would grow past its largest size, so this change was not kept.".into(),
        ));
    }
    Ok(next)
}

/// The stylesheet's text as it is on disk, or nothing when there is no file.
pub(crate) fn read_stylesheet(root: &Path) -> Result<Option<String>> {
    let path = root.join(STYLESHEET_PATH);
    let bytes = match crate::free_form::read_bounded(&path, MAX_FREE_FORM_CSS_BYTES as u64) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(Error::Io { path, source }),
    };
    if bytes.len() > MAX_FREE_FORM_CSS_BYTES {
        return Err(Error::InvalidQuery(
            "The CSS file is past its largest size.".into(),
        ));
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| Error::InvalidEncoding(STYLESHEET_PATH.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(property: &str, value: &str) -> LookChange {
        LookChange {
            property: property.into(),
            value: Some(value.into()),
        }
    }

    fn unset(property: &str) -> LookChange {
        LookChange {
            property: property.into(),
            value: None,
        }
    }

    #[test]
    fn a_look_is_one_block_and_the_rest_of_the_file_stays() {
        let mine = "/* mine */\n.thing { color: red; }\n";
        let one =
            change_look(mine, LookTarget::Note, "alpha", &[set("font-size", "18px")]).unwrap();
        assert_eq!(
            one,
            format!(
                "{mine}\n/* style-maker:begin look-alpha */\n[data-part=\"editor\"][data-look~=\"alpha\"] {{\n  font-size: 18px;\n}}\n/* style-maker:end look-alpha */\n"
            )
        );
        let two = change_look(
            &one,
            LookTarget::Note,
            "alpha",
            &[set("color", "#102030"), set("--measure", "60ch")],
        )
        .unwrap();
        let looks = read_looks(&two);
        assert_eq!(looks.len(), 1);
        assert_eq!(
            looks[0]
                .values
                .iter()
                .map(|value| (value.property.as_str(), value.value.as_str()))
                .collect::<Vec<_>>(),
            [
                ("font-size", "18px"),
                ("color", "#102030"),
                ("--measure", "60ch")
            ]
        );
        let back = change_look(
            &two,
            LookTarget::Note,
            "alpha",
            &[unset("font-size"), unset("color"), unset("--measure")],
        )
        .unwrap();
        assert_eq!(back, mine, "a look with nothing in it leaves the file");
    }

    #[test]
    fn a_value_that_is_not_css_and_a_name_that_is_not_a_tag_are_refused() {
        for (name, change) in [
            ("alpha", set("color", "nope(")),
            ("alpha", set("position", "fixed")),
            ("alpha", set("--measure", "url(x)")),
            ("alpha", set("--other", "1px")),
            ("Not a tag", set("color", "red")),
        ] {
            assert!(
                change_look("", LookTarget::Note, name, std::slice::from_ref(&change)).is_err(),
                "{name} {change:?}"
            );
        }
    }

    #[test]
    fn tags_written_by_hand_can_be_given_to_a_note_but_not_changed_here() {
        let source = "/* [data-style~=\"in-a-comment\"] */\n[data-style~=\"alpha\"] em, [data-style~=beta] { color: red; }\n";
        let looks = read_looks(source);
        assert_eq!(
            looks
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
        assert!(change_look(source, LookTarget::Note, "alpha", &[set("color", "blue")]).is_err());
    }

    #[test]
    fn a_look_made_before_data_look_is_read_and_rewritten_at_its_next_change() {
        let new = change_look("", LookTarget::Note, "alpha", &[set("color", "red")]).unwrap();
        let old = new.replace("data-look", "data-style");
        let looks = read_looks(&old);
        assert_eq!(looks.len(), 1);
        assert_eq!(looks[0].by_hand, None);
        let changed =
            change_look(&old, LookTarget::Note, "alpha", &[set("color", "blue")]).unwrap();
        assert_eq!(changed, new.replace("red", "blue"));
    }

    #[test]
    fn a_block_changed_by_hand_is_listed_and_left_alone() {
        let made = change_look("", LookTarget::Note, "alpha", &[set("color", "red")]).unwrap();
        for changed in [
            made.replace("  color: red;", "  color: red; /* why */"),
            made.replace("[data-part=\"editor\"][data-look", "[data-look"),
        ] {
            assert!(read_looks(&changed)[0].by_hand.is_some(), "{changed}");
            assert!(
                change_look(&changed, LookTarget::Note, "alpha", &[set("color", "blue")]).is_err()
            );
        }
    }

    #[test]
    fn a_space_and_every_space_have_looks_of_their_own() {
        let note = change_look("", LookTarget::Note, "alpha", &[set("color", "red")]).unwrap();
        let space = change_look(
            &note,
            LookTarget::Space,
            "alpha",
            &[set("--text-size", "17px")],
        )
        .unwrap();
        let all = change_look(&space, LookTarget::AllSpaces, "", &[set("color", "blue")]).unwrap();
        assert!(
            all.contains("[data-part=\"space\"][data-style~=\"alpha\"] {\n  --text-size: 17px;")
        );
        assert!(all.contains("begin all-spaces */\n[data-part=\"space\"] {\n  color: blue;"));
        assert_eq!(
            read_looks(&all)
                .iter()
                .map(|look| (
                    look.target,
                    look.name.as_str(),
                    look.values[0].value.as_str()
                ))
                .collect::<Vec<_>>(),
            [
                (LookTarget::Note, "alpha", "red"),
                (LookTarget::Space, "alpha", "17px"),
                (LookTarget::AllSpaces, "", "blue"),
            ]
        );
        assert!(change_look("", LookTarget::AllSpaces, "alpha", &[set("color", "red")]).is_err());
        assert!(change_look("", LookTarget::Space, "", &[set("color", "red")]).is_err());
    }

    #[test]
    fn each_part_of_the_window_has_one_look_without_a_name() {
        let mut css = String::new();
        for (target, id, part) in [
            (LookTarget::Tabs, "tabs", "tab"),
            (LookTarget::StatusBar, "status-bar", "statusbar"),
            (LookTarget::Menus, "menus", "menu"),
        ] {
            css = change_look(&css, target, "", &[set("color", "red")]).unwrap();
            assert!(css.contains(&format!(
                "begin {id} */\n[data-part=\"{part}\"] {{\n  color: red;"
            )));
            assert!(change_look("", target, "alpha", &[set("color", "red")]).is_err());
        }
        assert_eq!(
            read_looks(&css)
                .iter()
                .map(|look| (look.target, look.name.as_str(), look.by_hand.is_none()))
                .collect::<Vec<_>>(),
            [
                (LookTarget::Tabs, "", true),
                (LookTarget::StatusBar, "", true),
                (LookTarget::Menus, "", true),
            ]
        );
        // A block of the same name that a person made for something else is theirs.
        let mine = css.replace("[data-part=\"tab\"]", "[data-part=\"tab\"]:hover");
        assert!(change_look(&mine, LookTarget::Tabs, "", &[set("color", "blue")]).is_err());
    }

    #[test]
    fn a_note_can_have_its_own_headings_and_graphics() {
        let css = change_look(
            "",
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
        assert_eq!(read_looks(&css)[0].values.len(), 4);
        for (property, value) in [
            ("--font-heading", "url(a)"),
            ("--graphic-burst", "-4px"),
            ("--graphic-curl", "big"),
            ("--ornament", "12px"),
        ] {
            assert!(change_look("", LookTarget::Note, "alpha", &[set(property, value)]).is_err());
        }
    }
}
