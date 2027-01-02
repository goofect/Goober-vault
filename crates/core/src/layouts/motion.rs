//! How a heading, a text, a picture, a line or an ornament moves (REQ-WRK-71). A motion is made of
//! small parts that combine: what moves, when, and how it differs from the way it rests.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use ts_rs::TS;

use super::LayoutDiagnostic;
use super::arrange::valid_line_color;

const MAX_STEPS: usize = 12;
const MAX_WORDS: usize = 50;
const MAX_WORDS_LENGTH: usize = 500;
const MAX_COPIES: u32 = 60;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct LayoutMotion {
    /// What moves one after another. Absent means the whole piece at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub parts: Option<LayoutMotionParts>,
    #[serde(default)]
    pub steps: Vec<LayoutMotionStep>,
    /// Each part shows only inside its own place, as if it came out of a slot.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub cut: bool,
    /// A blinking bar after the last part that shows, as where one types.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub caret: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub mark: Option<LayoutMotionMark>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub swap: Option<LayoutMotionSwap>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub path: Option<LayoutMotionPath>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum LayoutMotionParts {
    Whole,
    /// The lines as they are written.
    Lines,
    Words,
    Letters,
}

/// One reason to move, and what is then different. Steps add up.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct LayoutMotionStep {
    pub on: LayoutMotionWhen,
    pub change: LayoutMotionChange,
    /// How long one part takes, in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub time: Option<f64>,
    /// Seconds before the first part starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub wait: Option<f64>,
    /// Seconds from one part to the next.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub gap: Option<f64>,
    /// Which part starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub order: Option<LayoutMotionOrder>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub ease: Option<LayoutMotionEase>,
    /// How it goes on, for `always`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub play: Option<LayoutMotionPlay>,
    /// How far away the pointer is felt, in pixels, for `near`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reach: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum LayoutMotionWhen {
    /// When it comes on screen: it starts different and comes to rest.
    Show,
    /// While the pointer is over the piece.
    Hover,
    /// The more, the closer the pointer is to a part.
    Near,
    /// With the pointer, wherever in the window it is.
    Pointer,
    /// The more, the further the note is scrolled.
    Scroll,
    Always,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum LayoutMotionOrder {
    First,
    Last,
    Center,
    Random,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum LayoutMotionEase {
    Linear,
    In,
    Out,
    InOut,
    Spring,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum LayoutMotionPlay {
    /// There and back.
    Back,
    /// From rest to the change, then from rest again.
    Loop,
    /// Around its place, never the same twice.
    Wander,
}

/// What is different from rest. What it does not say stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(default, deny_unknown_fields)]
pub struct LayoutMotionChange {
    /// Pixels to the right.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub x: Option<f64>,
    /// Pixels down.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub y: Option<f64>,
    /// Percent of the part's own width, to the right.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub across: Option<f64>,
    /// Percent of the part's own height, down.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub down: Option<f64>,
    /// Percent of the whole path, along it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub along: Option<f64>,
    /// Degrees.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub turn: Option<f64>,
    /// Degrees, as a page tips back.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub turn_x: Option<f64>,
    /// Degrees, as a door opens.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub turn_y: Option<f64>,
    /// Degrees.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub slant: Option<f64>,
    /// Times its size.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub size: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub opacity: Option<f64>,
    /// Pixels.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub blur: Option<f64>,
    /// The weight of the letters, which a font without that weight shows as its nearest.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub weight: Option<f64>,
    /// `#rrggbb`.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub color: Option<String>,
    /// How much of the mark is drawn.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub mark: Option<f64>,
    /// How many of the letters are other letters.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub scramble: Option<f64>,
    /// What a number in the text counts from.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub count: Option<f64>,
}

/// A line under the words or a color behind them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct LayoutMotionMark {
    pub place: LayoutMotionMarkPlace,
    /// `#rrggbb`. Absent means the theme's accent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub color: Option<String>,
    /// Not drawn while at rest, so that a step can draw it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub hidden: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum LayoutMotionMarkPlace {
    Under,
    Behind,
}

/// Other words that take the place of these. They come and go by the steps for `show`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct LayoutMotionSwap {
    pub words: Vec<String>,
    /// Seconds that each shows. Absent means only while the pointer is over the piece.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub every: Option<f64>,
}

/// The parts stand on a path instead of in their text. `along` takes them round it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct LayoutMotionPath {
    pub shape: LayoutMotionPathShape,
    /// How many times the piece is there. Absent means once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub copies: Option<u32>,
    /// Pixels between one part and the next, at least.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub gap: Option<f64>,
    /// Each part keeps upright instead of turning with the path.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub upright: bool,
}

/// Each is as large as the piece.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum LayoutMotionPathShape {
    Row,
    Column,
    Circle,
    Arch,
    Wave,
    Box,
}

/// Reads how a panel moves. One that cannot be used is reported, and the panel shows at rest.
pub(super) fn parse_motion(
    object: &Map<String, Value>,
    path: &str,
    diagnostics: &mut Vec<LayoutDiagnostic>,
) -> Option<LayoutMotion> {
    let value = object.get("motion")?;
    let problem = match LayoutMotion::deserialize(value) {
        Ok(motion) => match out_of_range(&motion) {
            None => return Some(motion),
            Some(problem) => problem.to_string(),
        },
        Err(error) => error.to_string(),
    };
    diagnostics.push(LayoutDiagnostic {
        path: format!("{path}/motion"),
        code: "layout_motion_invalid".into(),
        message: format!("This motion can't be used, so the piece shows without it: {problem}."),
    });
    None
}

fn out_of_range(motion: &LayoutMotion) -> Option<&'static str> {
    if motion.steps.len() > MAX_STEPS {
        return Some("it has more than 12 steps");
    }
    let within = |value: Option<f64>, low: f64, high: f64| {
        value.is_none_or(|value| (low..=high).contains(&value))
    };
    let color = |value: &Option<String>| value.as_deref().is_none_or(valid_line_color);
    for step in &motion.steps {
        if !within(step.time, 0.01, 120.0)
            || !within(step.wait, 0.0, 60.0)
            || !within(step.gap, 0.0, 10.0)
            || !within(step.reach, 1.0, 4000.0)
        {
            return Some("a time, a wait, a gap or a reach is out of range");
        }
        let change = &step.change;
        if ![change.x, change.y]
            .iter()
            .all(|each| within(*each, -4000.0, 4000.0))
            || ![change.across, change.down, change.along]
                .iter()
                .all(|each| within(*each, -1000.0, 1000.0))
            || ![change.turn, change.turn_x, change.turn_y]
                .iter()
                .all(|each| within(*each, -3600.0, 3600.0))
            || !within(change.slant, -60.0, 60.0)
            || !within(change.size, 0.0, 10.0)
            || !within(change.blur, 0.0, 60.0)
            || !within(change.weight, 1.0, 1000.0)
            || !within(change.count, -1e12, 1e12)
            || ![change.opacity, change.mark, change.scramble]
                .iter()
                .all(|each| within(*each, 0.0, 1.0))
            || !color(&change.color)
        {
            return Some(
                "a step changes something by more than it can, or to a color that is not like #336699",
            );
        }
    }
    if !motion.mark.as_ref().is_none_or(|mark| color(&mark.color)) {
        return Some("the mark's color is not like #336699");
    }
    if motion.path.as_ref().is_some_and(|path| {
        !(1..=MAX_COPIES).contains(&path.copies.unwrap_or(1)) || !within(path.gap, 0.0, 1000.0)
    }) {
        return Some("the path has no copies, more than 60, or a gap that is out of range");
    }
    if motion.swap.as_ref().is_some_and(|swap| {
        swap.words.is_empty()
            || swap.words.len() > MAX_WORDS
            || swap
                .words
                .iter()
                .any(|words| words.chars().count() > MAX_WORDS_LENGTH)
            || !within(swap.every, 0.2, 3600.0)
    }) {
        return Some("the words to swap in are none, too many or too long, or change too often");
    }
    None
}
