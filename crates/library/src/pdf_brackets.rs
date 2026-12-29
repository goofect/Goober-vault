//! Domain layer: tall brackets, drawn as stacked pieces. Around one line they become
//! ordinary brackets; around several, each row keeps its own line, so a matrix or a set
//! of cases reads as one. Nothing is said about what the rows mean.

use crate::pdf_text::{Glyph, LINE, layout};

/// The top, middle, extension and bottom piece of each side, and the plain brackets.
struct Family {
    left: [char; 4],
    right: [char; 4],
    plain: (char, char),
}

const FAMILIES: [Family; 3] = [
    Family {
        left: ['⎛', '⎜', '⎜', '⎝'],
        right: ['⎞', '⎟', '⎟', '⎠'],
        plain: ('(', ')'),
    },
    Family {
        left: ['⎡', '⎢', '⎢', '⎣'],
        right: ['⎤', '⎥', '⎥', '⎦'],
        plain: ('[', ']'),
    },
    Family {
        left: ['⎧', '⎨', '⎪', '⎩'],
        right: ['⎫', '⎬', '⎪', '⎭'],
        plain: ('{', '}'),
    },
];

/// More than this between two brackets is not a matrix.
const MAX_INSIDE: usize = 2000;

/// One side of a bracket: its pieces from the top down.
struct Side {
    pieces: Vec<usize>,
    x: f64,
    end: f64,
    top: f64,
    bottom: f64,
    size: f64,
}

fn is(glyph: &Glyph, piece: char) -> bool {
    glyph.text.chars().eq([piece])
}

fn side(slots: &[Option<Glyph>], chars: [char; 4], first: usize) -> Option<Side> {
    let top = slots[first].as_ref()?;
    let mut below: Vec<(usize, &Glyph)> = slots
        .iter()
        .enumerate()
        .filter_map(|(i, g)| Some((i, g.as_ref()?)))
        .filter(|(_, g)| {
            chars.iter().any(|&c| is(g, c)) && (g.x - top.x).abs() < 1.0 && g.y > top.y - 0.5
        })
        .collect();
    below.sort_by(|a, b| a.1.y.total_cmp(&b.1.y));
    let mut pieces = Vec::new();
    let mut reached = top.y;
    for (i, g) in below {
        if g.y - reached > g.size * 2.0 {
            break;
        }
        reached = g.y;
        pieces.push(i);
        if is(g, chars[3]) {
            return Some(Side {
                pieces,
                x: top.x,
                end: top.end,
                top: top.y,
                bottom: g.y,
                size: top.size,
            });
        }
    }
    None
}

/// Characters that may hang from their origin, which so does not give their line. Tall
/// brackets of the extension font read as the ordinary ones.
fn hangs(glyph: &Glyph) -> bool {
    matches!(
        glyph.text.as_str(),
        "√" | "∑"
            | "∏"
            | "∫"
            | "∮"
            | "⋃"
            | "⋂"
            | "("
            | ")"
            | "["
            | "]"
            | "{"
            | "}"
            | "|"
            | "‖"
    )
}

/// Where a character sits down the page, for choosing its row.
fn level(glyph: &Glyph) -> f64 {
    if hangs(glyph) {
        glyph.y + glyph.size * 0.5
    } else {
        glyph.y
    }
}

/// What a side, or two, holds, as ordinary brackets or as one line a row.
fn text(
    slots: &[Option<Glyph>],
    family: &Family,
    inside: &[usize],
    rows: &[f64],
    closed: bool,
) -> String {
    let glyphs = || inside.iter().filter_map(|&i| slots[i].as_ref());
    if rows.len() == 1 {
        let (open, close) = family.plain;
        return format!("{open}{}{close}", layout(glyphs()).trim());
    }
    let lines: Vec<String> = rows
        .iter()
        .enumerate()
        .map(|(row, &y)| {
            let nearest = |g: &Glyph| {
                rows.iter()
                    .all(|&other| (level(g) - y).abs() <= (level(g) - other).abs())
            };
            // Cells are what a column space separates; each keeps the order it was drawn in.
            let mut across: Vec<(usize, &Glyph)> = glyphs()
                .enumerate()
                .filter(|(_, g)| nearest(g) && !g.blank())
                .collect();
            across.sort_by(|a, b| a.1.x.total_cmp(&b.1.x));
            let mut cells: Vec<Vec<(usize, &Glyph)>> = Vec::new();
            let mut reached = f64::MIN;
            for (order, g) in across {
                if cells.is_empty() || g.x - reached > g.size * 0.9 {
                    cells.push(Vec::new());
                }
                reached = reached.max(g.end);
                if let Some(cell) = cells.last_mut() {
                    cell.push((order, g));
                }
            }
            let cells: Vec<String> = cells
                .into_iter()
                .map(|mut cell| {
                    cell.sort_by_key(|(order, _)| *order);
                    layout(cell.into_iter().map(|(_, g)| g)).trim().to_string()
                })
                .collect();
            let piece = |chars: [char; 4]| {
                if row == 0 {
                    chars[0]
                } else if row == rows.len() - 1 {
                    chars[3]
                } else if row == rows.len() / 2 {
                    chars[1]
                } else {
                    chars[2]
                }
            };
            let line = format!("{} {}", piece(family.left), cells.join("\u{2003}"));
            if closed {
                format!("{line} {}", piece(family.right))
            } else {
                line
            }
        })
        .collect();
    format!("{LINE}{}{LINE}", lines.join(&LINE.to_string()))
}

/// Whether a character stands to the right of a side and level with it.
fn beside(side: &Side, g: &Glyph) -> bool {
    g.middle() > side.x && g.y >= side.top - side.size * 0.3 && g.y <= side.bottom + side.size * 1.8
}

/// Puts one composite in the place of the sides and what they hold.
fn replace(slots: &mut [Option<Glyph>], used: &[usize], composite: Glyph) {
    let drawn = used
        .iter()
        .filter_map(|&i| slots[i].as_ref())
        .fold((usize::MAX, 0), |(from, to), g| {
            (from.min(g.drawn.0), to.max(g.drawn.1))
        });
    for &i in used {
        slots[i] = None;
    }
    if let Some(&first) = used.iter().min() {
        slots[first] = Some(Glyph { drawn, ..composite });
    }
}

/// Folds what one side holds, or two, into a composite.
fn fold(
    slots: &mut [Option<Glyph>],
    family: &Family,
    left: &Side,
    right: Option<&Side>,
    inside: Vec<usize>,
) {
    let glyphs = || inside.iter().filter_map(|&i| slots[i].as_ref());
    // Rows already read inside these cannot be laid out a second time.
    if inside.len() > MAX_INSIDE || glyphs().any(|g| g.text.contains(LINE)) {
        return;
    }
    // A row is a baseline of full-size characters; smaller ones belong to a row.
    let text_glyphs = || glyphs().filter(|g| !g.blank() && !hangs(g));
    let full = text_glyphs().map(|g| g.size).fold(0.0, f64::max);
    let mut rows: Vec<f64> = text_glyphs()
        .filter(|g| g.size > full * 0.85)
        .map(|g| g.y)
        .collect();
    rows.sort_by(f64::total_cmp);
    rows.dedup_by(|later, kept| (*later - *kept).abs() < left.size * 0.45);
    // A side on its own around one line is only a bracket.
    if rows.is_empty() || (right.is_none() && rows.len() == 1) {
        return;
    }
    let composite = Glyph {
        x: left.x,
        end: match right {
            Some(right) => right.end,
            None => glyphs().map(|g| g.end).fold(left.end, f64::max),
        },
        y: rows.iter().sum::<f64>() / rows.len() as f64,
        size: left.size,
        word_start: true,
        fraction: true,
        spacing: 0.0,
        drawn: (0, 0),
        text: text(slots, family, &inside, &rows, right.is_some()),
    };
    let used: Vec<usize> = inside
        .iter()
        .chain(&left.pieces)
        .chain(right.iter().flat_map(|right| &right.pieces))
        .copied()
        .collect();
    replace(slots, &used, composite);
}

/// The top pieces of one kind, the rightmost first, so that inner brackets come first.
fn tops(slots: &[Option<Glyph>], piece: char) -> Vec<(usize, f64)> {
    let mut tops: Vec<(usize, f64)> = slots
        .iter()
        .enumerate()
        .filter_map(|(i, g)| Some((i, g.as_ref().filter(|g| is(g, piece))?.x)))
        .collect();
    tops.sort_by(|a, b| b.1.total_cmp(&a.1));
    tops
}

/// Replaces stacked brackets, with what is between or beside them.
pub(crate) fn fold_brackets(slots: &mut [Option<Glyph>]) {
    for family in &FAMILIES {
        for (top, _) in tops(slots, family.left[0]) {
            let Some(left) = side(slots, family.left, top) else {
                continue;
            };
            let opposite = tops(slots, family.right[0])
                .into_iter()
                .rev()
                .find(|&(i, x)| {
                    let level = |g: &Glyph| (g.y - left.top).abs() < left.size;
                    x > left.x && slots[i].as_ref().is_some_and(level)
                })
                .and_then(|(i, _)| side(slots, family.right, i));
            let inside: Vec<usize> = match &opposite {
                Some(right) => slots
                    .iter()
                    .enumerate()
                    .filter_map(|(i, g)| Some((i, g.as_ref()?)))
                    .filter(|(i, g)| {
                        beside(&left, g)
                            && g.middle() < right.x
                            && !left.pieces.contains(i)
                            && !right.pieces.contains(i)
                    })
                    .map(|(i, _)| i)
                    .collect(),
                // Cases: what was drawn next, for as long as it stays beside the brace.
                None if family.plain.0 == '{' => {
                    let after = left.pieces.iter().max().map_or(0, |&i| i + 1);
                    slots
                        .iter()
                        .enumerate()
                        .skip(after)
                        .filter_map(|(i, g)| Some((i, g.as_ref()?)))
                        .take_while(|(_, g)| beside(&left, g))
                        .map(|(i, _)| i)
                        .collect()
                }
                None => Vec::new(),
            };
            fold(slots, family, &left, opposite.as_ref(), inside);
        }
    }
    // Any stack still in pieces reads as the one bracket it draws.
    for family in &FAMILIES {
        for (chars, plain) in [
            (family.left, family.plain.0),
            (family.right, family.plain.1),
        ] {
            for (top, _) in tops(slots, chars[0]) {
                let Some(stack) = side(slots, chars, top) else {
                    continue;
                };
                let composite = Glyph {
                    x: stack.x,
                    end: stack.end,
                    y: (stack.top + stack.bottom) / 2.0,
                    size: stack.size,
                    word_start: true,
                    fraction: true,
                    spacing: 0.0,
                    drawn: (0, 0),
                    text: plain.to_string(),
                };
                replace(slots, &stack.pieces, composite);
            }
        }
    }
}
