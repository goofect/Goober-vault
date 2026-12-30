//! What a theme says about one part of the window: every space, the tabs, the status bar and
//! the menus (REQ-WRK-35). Each name is also the page's name, so CSS can read it.

use std::collections::BTreeMap;

use serde_json::Value;

use super::{ThemeColor, ThemeError, base_palette, contrast_ratio};
use super::{flat_font_family_css, flat_pixels, flat_word};

/// The text color and the line color of each part. They belong to light or dark.
const COLORS: [&str; 8] = [
    "--space-ink",
    "--space-border-color",
    "--tab-ink",
    "--tab-border-color",
    "--bar-ink",
    "--bar-border-color",
    "--menu-ink",
    "--menu-border-color",
];

/// Each part's own text color and what that text lies on.
const INKS: [(&str, &str, &str); 4] = [
    ("--space-ink", "--surface-base", "a space"),
    ("--tab-ink", "--surface-base", "a tab"),
    ("--bar-ink", "--surface-elevated", "the status bar"),
    ("--menu-ink", "--surface-overlay", "a menu"),
];

const PARTS: [&str; 4] = ["space", "tab", "bar", "menu"];
const WEIGHTS: [&str; 9] = [
    "100", "200", "300", "400", "500", "600", "700", "800", "900",
];
const LINES: [&str; 4] = ["solid", "dashed", "dotted", "double"];
const MIN_SIZE_PX: f64 = 10.0;
const MAX_SIZE_PX: f64 = 24.0;
const MAX_PAD_PX: f64 = 60.0;

pub(super) fn color(name: &str) -> Option<&'static &'static str> {
    COLORS.iter().find(|color| **color == name)
}

/// The CSS of a part's setting that is not a color. None when `name` is not one.
pub(super) fn setting(name: &str, value: &Value) -> Result<Option<String>, ThemeError> {
    let Some((part, what)) = name
        .strip_prefix("--")
        .and_then(|rest| rest.split_once('-'))
        .filter(|(part, _)| PARTS.contains(part))
    else {
        return Ok(None);
    };
    let pixels = |minimum, maximum| {
        flat_pixels(name, value, minimum, maximum).map(|pixels| format!("{pixels}px"))
    };
    let css = match what {
        "font" => flat_font_family_css(value)?,
        // Text in a space follows `--text-size`, which keeps lines their fixed height.
        "size" if part != "space" => pixels(MIN_SIZE_PX, MAX_SIZE_PX)?,
        "weight" => flat_word(name, value, &WEIGHTS)?.into(),
        "radius" => pixels(0.0, super::MAX_RADIUS_PX)?,
        "pad" => pixels(0.0, MAX_PAD_PX)?,
        "border" => pixels(0.0, super::MAX_BORDER_WIDTH_PX)?,
        "border-style" => flat_word(name, value, &LINES)?.into(),
        _ => return Ok(None),
    };
    Ok(Some(css))
}

/// How the frame is drawn where the plain look has its own way: heights, small corners, lines and
/// marks. The page reads the words as they are (themeMaterials.css). None when `name` is not one.
pub(super) fn frame(name: &str, value: &Value) -> Result<Option<String>, ThemeError> {
    let height = |minimum, maximum| {
        flat_pixels(name, value, minimum, maximum)
            .map(|height| format!("calc({height}px * var(--density-scale))"))
    };
    let word = |words: &[&str]| flat_word(name, value, words).map(String::from);
    let css = match name {
        "--radius-small" => format!("{}px", flat_pixels(name, value, 0.0, super::MAX_RADIUS_PX)?),
        "--row-height" => height(22.0, 44.0)?,
        "--bar-height" => height(32.0, 72.0)?,
        "--lines" => word(&["none", "ruled"])?,
        "--chosen-mark" => word(&["fill", "underline"])?,
        "--link-style" => word(&["accent", "text"])?,
        _ => return Ok(None),
    };
    Ok(Some(css))
}

/// A part's text that may be hard to read. The theme still applies.
pub(super) fn warnings(colors: &BTreeMap<String, ThemeColor>, dark: bool) -> Vec<String> {
    let mut palette = base_palette(dark);
    palette.extend(
        colors
            .iter()
            .map(|(name, color)| (name.clone(), color.clone())),
    );
    INKS.iter()
        .filter(|(ink, _, _)| colors.contains_key(*ink))
        .filter_map(|(ink, under, part)| {
            let ratio = contrast_ratio(&palette[*ink], &palette[*under]);
            (ratio < 4.5).then(|| {
                format!(
                    "The text of {part} may be hard to read in {}: {ratio:.1} to 1.",
                    if dark { "dark" } else { "light" }
                )
            })
        })
        .collect()
}
