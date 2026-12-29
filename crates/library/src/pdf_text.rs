//! Domain layer: the text of PDF pages, keeping raised and lowered runs, so that `x²` and
//! `d_k` do not read as `x2` and `dk`, and reading text on both sides of a fraction bar as
//! `numerator/denominator`. Spacing and line breaks follow `pdf-extract`'s plain text
//! output.

use std::collections::{HashMap, HashSet};

use pdf_extract::{ColorSpace, MediaBox, OutputDev, OutputError, Path, PathOp, Transform};
use unicode_normalization::UnicodeNormalization;

use crate::pdf_brackets::fold_brackets;
use crate::pdf_figures::Area;
use crate::pdf_table::fold_tables;

/// Markers around a raised or lowered run, and in a table. Control characters, which are never taken from
/// the PDF itself.
pub(crate) const MARKS: [(char, &str); 9] = [
    (SUP, "<sup>"),
    (SUP_END, "</sup>"),
    (SUB, "<sub>"),
    (SUB_END, "</sub>"),
    (LINE, "<br>"),
    (TABLE, "<table>"),
    (ROW, "<tr><td>"),
    (CELL, "</td><td>"),
    (TABLE_END, "</td></tr></table>"),
];
pub(crate) const TABLE: char = '\u{e}';
/// Starts a row. HTML ends the row before it.
pub(crate) const ROW: char = '\u{f}';
/// Between two cells of a row.
pub(crate) const CELL: char = '\u{10}';
pub(crate) const TABLE_END: char = '\u{11}';
/// A line break that stays one, between the rows of a matrix.
pub(crate) const LINE: char = '\u{6}';
/// Around the number of a figure, where the page shows it.
pub(crate) const FIGURE: char = '\u{12}';
pub(crate) const FIGURE_END: char = '\u{13}';
/// Text this close to a drawing, and no wider than it, is part of it.
const FIGURE_REACH: f64 = 14.0;
/// A drawing wider than this share of the page is not taken for a figure.
const MAX_FIGURE_SHARE: f64 = 0.8;
/// How far a figure's caption may stand from it.
const FIGURE_CAPTION_REACH: f64 = 40.0;
const SUP: char = '\u{2}';
const SUP_END: char = '\u{3}';
const SUB: char = '\u{4}';
const SUB_END: char = '\u{5}';

/// Stand-ins for an accent that comes before its letter, from the private use area.
pub(crate) const ACUTE: char = '\u{eff0}';
pub(crate) const CARON: char = '\u{eff1}';
pub(crate) const BREVE: char = '\u{eff2}';
pub(crate) const MACRON: char = '\u{eff3}';
pub(crate) const GRAVE: char = '\u{eff4}';
pub(crate) const TILDE: char = '\u{eff5}';
pub(crate) const HAT: char = '\u{eff6}';
pub(crate) const DOT: char = '\u{eff7}';
pub(crate) const DIAERESIS: char = '\u{eff8}';
/// TeX's stroke through the relation that follows it.
const NOT: char = '\u{eff9}';
/// TeX's arrow over a vector, drawn before its letter.
const VECTOR: char = '\u{effa}';

/// More lines than this on a page are drawings, not fraction bars or tables.
const MAX_RULES: usize = 1000;
const MAX_SEGMENTS: usize = 5000;
const MIN_SEGMENT: f64 = 2.0;
/// Stands for when the edge of a frame was drawn.
const FRAME: usize = usize::MAX;
/// The most characters on one page; a dense page of print has about ten thousand.
const MAX_PAGE_GLYPHS: usize = 200_000;
/// Past this a page is not searched for fractions, and past the second a side is not one.
const MAX_FRACTION_PAGE_GLYPHS: usize = 20_000;
const MAX_PART_GLYPHS: usize = 200;
/// How far apart, counted in characters drawn, the two sides of a fraction and its bar
/// may be.
const MAX_DRAWN_APART: usize = 8;
const MAX_BAR_APART: usize = 10;

/// One character, or a whole fraction, in page units from the top left.
pub(crate) struct Glyph {
    pub x: f64,
    pub end: f64,
    /// The baseline.
    pub y: f64,
    pub size: f64,
    pub word_start: bool,
    /// Made from several characters, so never a raised or lowered run.
    pub fraction: bool,
    /// The letter spacing that follows it.
    pub spacing: f64,
    /// The first and last character it was made from, counted in the order drawn.
    pub drawn: (usize, usize),
    pub text: String,
}

impl Glyph {
    pub(crate) fn middle(&self) -> f64 {
        (self.x + self.end) / 2.0
    }

    pub(crate) fn blank(&self) -> bool {
        self.text.trim().is_empty()
    }
}

/// A horizontal line drawn on the page.
#[derive(Clone, Copy)]
pub(crate) struct Rule {
    /// How many characters had been drawn before it.
    pub at: usize,
    pub x0: f64,
    pub x1: f64,
    pub y: f64,
}

/// Which way up text is, in quarter turns against the clock.
type Turn = u8;

/// Where a point of the page is to a reader who has turned it so that the text is upright:
/// how far along the line, and how far down.
fn turned(turn: Turn, x: f64, y: f64, top: f64) -> (f64, f64) {
    match turn {
        0 => (x, top - y),
        1 => (y, x),
        2 => (-x, y),
        _ => (-y, -x),
    }
}

/// Whether the line starts as a caption of a figure or a table.
fn captions(glyphs: &[Glyph], run: &[usize]) -> bool {
    let word: String = run
        .iter()
        .take(6)
        .map(|&at| glyphs[at].text.as_str())
        .collect();
    ["Fig.", "Figure", "Table"]
        .iter()
        .any(|start| word.starts_with(start))
}

/// Whether a line that begins `Fig.` or `Figure` stands just above or below `rect`, over it.
fn captioned(glyphs: &[Glyph], runs: &[Vec<usize>], rect: (f64, f64, f64, f64)) -> bool {
    runs.iter().any(|run| {
        let first = &glyphs[run[0]];
        let (x0, x1) = (
            first.x,
            run.iter().map(|&at| glyphs[at].end).fold(0.0, f64::max),
        );
        let beside = x0 < rect.2 && x1 > rect.0;
        let apart = if first.y < rect.1 {
            rect.1 - first.y
        } else {
            first.y - rect.3
        };
        let word: String = run
            .iter()
            .take(6)
            .map(|&at| glyphs[at].text.as_str())
            .collect();
        beside
            && apart < FIGURE_CAPTION_REACH
            && (word.starts_with("Fig.") || word.starts_with("Figure"))
    })
}

/// The page's own point for a point read by a reader who has turned the page.
fn unturned(turn: Turn, x: f64, y: f64, top: f64) -> (f64, f64) {
    match turn {
        0 => (x, top - y),
        1 => (y, x),
        2 => (-x, y),
        _ => (-y, -x),
    }
}

/// Text that is not upright, sideways or upside down, such as a slanted label. Each piece
/// is read along its own line, from where it starts.
struct Slant {
    from: (f64, f64),
    angle: f64,
}

/// A figure the page shows, and the text that was drawn in it.
pub(crate) struct Placed {
    pub area: Area,
    pub alt: String,
}

#[derive(Default)]
pub(crate) struct PageText {
    /// One per page that was read to its end.
    pub pages: Vec<String>,
    /// The drawings of each page, found before its text is read.
    pub figures: Vec<Vec<Area>>,
    /// The figures shown in each page's text, one list per page of `pages`.
    pub placed: Vec<Vec<Placed>>,
    page: usize,
    /// Stops once all pages together pass this.
    pub limit: usize,
    pub over_limit: bool,
    total: usize,
    /// The page being read, in the order it is drawn.
    glyphs: Vec<Glyph>,
    /// Which way up each of them is.
    turns: Vec<Turn>,
    slant: Option<Slant>,
    /// Level and upright lines of any length, with how many characters came before.
    segments: Vec<(usize, Point, Point)>,
    bytes: usize,
    top: f64,
    /// The left and right edges of the page.
    sides: (f64, f64),
    word_start: bool,
}

type Point = (f64, f64);

impl PageText {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            limit,
            ..Self::default()
        }
    }

    /// Takes the text drawn inside each figure of the page out of `glyphs`, and puts a mark
    /// for the figure in its place in the reading order. What was taken is the figure's
    /// alternative text: the picture shows it.
    fn take_figures(&self, turn: Turn, glyphs: &mut Vec<Glyph>) -> Vec<Placed> {
        let Some(areas) = self.figures.get(self.page) else {
            return Vec::new();
        };
        let page = (self.sides.1 - self.sides.0) * self.top;
        let mut placed: Vec<Placed> = Vec::new();
        for area in areas {
            let (a, b) = (
                turned(turn, area.x0, area.y0, self.top),
                turned(turn, area.x1, area.y1, self.top),
            );
            let mut rect = (a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1));
            // Runs of text on one line, with no wide gap in them.
            let mut order: Vec<usize> = (0..glyphs.len()).collect();
            order.sort_by(|&a, &b| {
                (glyphs[a].y.round(), glyphs[a].x)
                    .partial_cmp(&(glyphs[b].y.round(), glyphs[b].x))
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            let mut runs: Vec<Vec<usize>> = Vec::new();
            for &at in &order {
                let g = &glyphs[at];
                let joins = runs.last().and_then(|run| run.last()).is_some_and(|&last| {
                    let l = &glyphs[last];
                    (g.y - l.y).abs() <= l.size.max(g.size) * 0.4
                        && g.x - l.end <= l.size.max(g.size) * 1.5
                });
                match joins {
                    true => runs.last_mut().expect("checked").push(at),
                    false => runs.push(vec![at]),
                }
            }
            let mut taken: Vec<Vec<usize>> = Vec::new();
            let mut done = vec![false; runs.len()];
            let mut grown = rect;
            // A label can stand beyond another, so the reach is measured again from what
            // has been taken. A caption is the page's text, not the picture's.
            for _ in 0..3 {
                let near = (
                    grown.0 - FIGURE_REACH,
                    grown.1 - FIGURE_REACH,
                    grown.2 + FIGURE_REACH,
                    grown.3 + FIGURE_REACH,
                );
                for (at, run) in runs.iter().enumerate() {
                    if done[at] || captions(glyphs, run) {
                        continue;
                    }
                    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
                    for &at in run {
                        let g = &glyphs[at];
                        x0 = x0.min(g.x);
                        x1 = x1.max(g.end);
                        y0 = y0.min(g.y - g.size);
                        y1 = y1.max(g.y + g.size * 0.25);
                    }
                    if x0 >= near.0 && y0 >= near.1 && x1 <= near.2 && y1 <= near.3 {
                        grown = (
                            grown.0.min(x0),
                            grown.1.min(y0),
                            grown.2.max(x1),
                            grown.3.max(y1),
                        );
                        taken.push(run.clone());
                        done[at] = true;
                    }
                }
            }
            if (grown.2 - grown.0) * (grown.3 - grown.1) > page * MAX_FIGURE_SHARE {
                continue;
            }
            if area.weak && !captioned(glyphs, &runs, rect) {
                continue;
            }
            rect = grown;
            let mut alt = Vec::new();
            for run in &taken {
                let text = layout(run.iter().map(|&at| &glyphs[at]));
                let text: String = text.chars().filter(|c| !c.is_control()).collect();
                if !text.trim().is_empty() {
                    alt.push(text.trim().to_string());
                }
            }
            let gone: HashSet<usize> = taken.into_iter().flatten().collect();
            let mut at = 0;
            glyphs.retain(|_| {
                at += 1;
                !gone.contains(&(at - 1))
            });
            // Before the first text under it, in the column it is in; else at the end.
            let below = glyphs.iter().position(|g| {
                g.y >= rect.3 && g.middle() >= rect.0 && g.middle() <= rect.2 && !g.blank()
            });
            let number = placed.len() + 1;
            let mark = Glyph {
                x: rect.0,
                end: rect.2,
                y: rect.3,
                size: 10.0,
                word_start: true,
                fraction: true,
                spacing: 0.0,
                drawn: (usize::MAX / 2, usize::MAX / 2),
                text: format!("\n\n{FIGURE}{number}{FIGURE_END}\n\n"),
            };
            // The mark goes before the line, not into it.
            let mut at = below.unwrap_or(glyphs.len());
            while at > 0
                && at < glyphs.len()
                && (glyphs[at - 1].y - glyphs[at].y).abs() <= glyphs[at].size * 0.4
                && glyphs[at - 1].end <= glyphs[at].x + glyphs[at].size
            {
                at -= 1;
            }
            glyphs.insert(at, mark);
            placed.push(Placed {
                area: {
                    let (a, b) = (
                        unturned(turn, rect.0, rect.1, self.top),
                        unturned(turn, rect.2, rect.3, self.top),
                    );
                    Area {
                        x0: a.0.min(b.0),
                        x1: a.0.max(b.0),
                        y0: a.1.min(b.1),
                        y1: a.1.max(b.1),
                        weak: false,
                    }
                },
                alt: alt.join(" "),
            });
        }
        placed
    }

    fn segment(&mut self, a: (f64, f64), b: (f64, f64)) {
        // The strokes of a map would use up the room for the lines of a table.
        let long = (a.0 - b.0).abs().max((a.1 - b.1).abs()) >= MIN_SEGMENT;
        if long && self.segments.len() < MAX_SEGMENTS {
            self.segments.push((self.glyphs.len(), a, b));
        }
    }

    /// The lines that are level to a reader of text turned this way.
    fn rules(&self, turn: Turn) -> Vec<Rule> {
        self.segments
            .iter()
            .filter_map(|&(at, a, b)| {
                let (a, b) = (
                    turned(turn, a.0, a.1, self.top),
                    turned(turn, b.0, b.1, self.top),
                );
                ((a.1 - b.1).abs() < 1.5).then(|| Rule {
                    at,
                    x0: a.0.min(b.0),
                    x1: a.0.max(b.0),
                    y: (a.1 + b.1) / 2.0,
                })
            })
            .filter(|rule| rule.x1 - rule.x0 >= MIN_SEGMENT)
            .collect()
    }

    /// The text of the page that is turned one way.
    fn read(&self, mut glyphs: Vec<Glyph>, turn: Turn) -> String {
        settle_spacing(&mut glyphs);
        if turn == 0 {
            drop_thumb_letter(&mut glyphs, self.sides);
        }
        let mut slots: Vec<Option<Glyph>> = glyphs.into_iter().map(Some).collect();
        // Looking for these costs time that grows with the square of the page.
        if slots.len() <= MAX_FRACTION_PAGE_GLYPHS {
            let rules = self.rules(turn);
            let mut bars: Vec<Rule> = rules
                .iter()
                // The frame around a box is not a fraction bar, nor a line of a table.
                .filter(|rule| rule.at != FRAME && rule.x1 - rule.x0 <= 300.0)
                .take(MAX_RULES)
                .copied()
                .collect();
            fold_fractions(&mut slots, &mut bars);
            fold_brackets(&mut slots);
            fold_tables(&mut slots, &rules, turn != 0);
        }
        tidy(&layout(edges_apart(slots.iter().flatten().collect())))
    }
}

/// Takes out the letter printed on the edge of a page to thumb through a book by: a single
/// capital in the margin, with all other text to one side of it.
fn drop_thumb_letter(glyphs: &mut Vec<Glyph>, (left, right): (f64, f64)) {
    let margin = (right - left) * 0.1;
    let is_letter = |g: &Glyph| {
        g.text.trim().len() == 1
            && g.text.trim().bytes().all(|b| b.is_ascii_uppercase())
            && (g.end < left + margin || g.x > right - margin)
    };
    let letters: Vec<usize> = (0..glyphs.len())
        .filter(|&i| is_letter(&glyphs[i]))
        .collect();
    for i in letters.into_iter().rev().take(4) {
        let letter = &glyphs[i];
        let mut others = glyphs
            .iter()
            .enumerate()
            .filter(|(at, g)| *at != i && !g.blank())
            .map(|(_, g)| g)
            .peekable();
        let alone = others.peek().is_some()
            && match letter.x > (left + right) / 2.0 {
                true => others.all(|g| g.end < letter.x - letter.size * 0.3),
                false => others.all(|g| g.x > letter.end + letter.size * 0.3),
            };
        if alone {
            glyphs.remove(i);
            return;
        }
    }
}

/// Spells out ligatures, so that searching finds "field", and rejoins words split by a soft
/// hyphen.
fn tidy(text: &str) -> String {
    let text = text.replace("\u{ad}\n", "").replace("\u{ad} ", "");
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    // The accent waiting for its letter.
    let mut accent = None;
    while let Some(c) = chars.next() {
        let waiting = match c {
            ACUTE => Some('\u{301}'),
            CARON => Some('\u{30c}'),
            BREVE => Some('\u{306}'),
            MACRON => Some('\u{304}'),
            GRAVE => Some('\u{300}'),
            TILDE => Some('\u{303}'),
            HAT => Some('\u{302}'),
            DOT => Some('\u{307}'),
            DIAERESIS => Some('\u{308}'),
            VECTOR => Some('\u{20d7}'),
            _ => None,
        };
        if waiting.is_some() {
            accent = waiting;
            continue;
        }
        if let Some(mark) = accent.take()
            && c.is_alphabetic()
        {
            // An accented i is drawn over a dotless one.
            out.push(if c == 'ı' { 'i' } else { c });
            out.push(mark);
            continue;
        }
        match c {
            NOT => {
                let struck = chars.next_if(|&c| c == '=' || c == '∈');
                out.push(match struck {
                    Some('=') => '≠',
                    Some(_) => '∉',
                    None => '/',
                });
            }
            // Real words never have two of these in a row: a math font draws the bar over
            // a root with them.
            '\u{fb03}' if chars.peek() == Some(&'\u{fb03}') => {
                while chars.next_if_eq(&'\u{fb03}').is_some() {}
                out.push('√');
            }
            // Between capitals this is a wrongly encoded Ø, as in HØFFDING.
            '\u{fb02}'
                if out.chars().next_back().is_some_and(char::is_uppercase)
                    && chars.peek().is_some_and(|c| c.is_uppercase()) =>
            {
                out.push('Ø');
            }
            '\u{fb00}' => out.push_str("ff"),
            '\u{fb01}' => out.push_str("fi"),
            '\u{fb02}' => out.push_str("fl"),
            '\u{fb03}' => out.push_str("ffi"),
            '\u{fb04}' => out.push_str("ffl"),
            '\u{fb05}' | '\u{fb06}' => out.push_str("st"),
            // Adobe's private codes for the pieces of tall brackets.
            '\u{f8eb}'..='\u{f8fe}' => {
                const PIECES: &str = "⎛⎜⎝⎡⎢⎣⎧⎨⎩⎪⎮⎞⎟⎠⎤⎥⎦⎫⎬⎭";
                out.extend(PIECES.chars().nth(u32::from(c) as usize - 0xf8eb));
            }
            // The bullet of the Symbol font.
            '\u{f0b7}' => out.push('•'),
            '\u{ad}' => {}
            c => out.push(c),
        }
    }
    // Composed, so that an accented letter is the one character people type.
    out.nfc().collect()
}

/// Joins characters into text, marking raised and lowered runs.
pub(crate) fn layout<'a>(glyphs: impl IntoIterator<Item = &'a Glyph>) -> String {
    let mut text = String::new();
    // The baseline and size of the line, and where the last character ended.
    let (mut base_y, mut base_size, mut last) = (0.0_f64, 0.0_f64, f64::MAX);
    // The mark that closes the open run.
    let mut open: Option<char> = None;
    // What follows a radical sign is on its line, though its origin is far below.
    let mut rooted = false;
    // The size of the character before.
    let mut before = 0.0_f64;
    for glyph in glyphs {
        let (x, y, size) = (glyph.x, glyph.y, glyph.size);
        // A smaller character close to the line, and off its baseline, is raised or lowered.
        let raised = base_y - y;
        let small = size < base_size * 0.85 && raised.abs() < base_size * 0.9;
        let near = (x - last).abs() < base_size * 0.5;
        let run = if glyph.fraction || !small || !(near || open.is_some()) {
            None
        } else if raised > base_size * 0.2 {
            Some((SUP, SUP_END))
        } else if raised < base_size * -0.1 {
            Some((SUB, SUB_END))
        } else {
            None
        };
        let changed = run.map(|(_, end)| end) != open;
        if changed {
            text.extend(open.take());
        }
        if glyph.word_start {
            let moved = raised.abs();
            let broke = moved > size * 1.5 || (x < last && moved > size * 0.5);
            if run.is_none() && !rooted && broke {
                text.push('\n');
            }
            // A small letter after a large initial is still one word, and a jump far back
            // on almost the same line is to another column.
            let elsewhere = run.is_none() && !broke && !text.is_empty() && x < last - size * 5.0;
            if x > last + size.max(before) * 0.1 || elsewhere {
                text.push(' ');
            }
        }
        if let (true, Some((start, end))) = (changed, run) {
            text.push(start);
            open = Some(end);
        }
        text.push_str(&glyph.text);
        if run.is_none() {
            (base_y, base_size) = (y, size);
        }
        last = glyph.end;
        rooted = glyph.text == "√";
        before = size;
    }
    text.extend(open);
    text
}

/// What is set apart at the head or foot of a page, such as a running head or a page number,
/// is often drawn in the middle of the text. It is read first or last instead, so that it
/// does not break a sentence.
fn edges_apart(mut glyphs: Vec<&Glyph>) -> Vec<&Glyph> {
    let mut lines: Vec<(f64, f64)> = glyphs
        .iter()
        .filter(|g| !g.blank())
        .map(|g| (g.y, g.size))
        .collect();
    lines.sort_by(|a, b| a.0.total_cmp(&b.0));
    // `y` counts from the top of the page.
    let head = edge(lines.iter().copied());
    let foot = edge(lines.iter().rev().copied());
    // A stable sort: each part stays in the order drawn.
    glyphs.sort_by_key(|g| {
        if head.is_some_and(|head| g.y <= head) {
            0
        } else if foot.is_some_and(|foot| g.y >= foot) {
            2
        } else {
            1
        }
    });
    glyphs
}

/// The last baseline of the block at one edge of a page: at most two lines, then a wide gap.
/// `lines` gives each letter's baseline and size, from that edge inwards.
fn edge(lines: impl Iterator<Item = (f64, f64)>) -> Option<f64> {
    let mut count = 1;
    let mut last: Option<(f64, f64)> = None;
    for (y, size) in lines {
        if let Some((was, height)) = last {
            let gap = (y - was).abs();
            if gap > size.max(height) * 1.8 {
                return Some(was);
            }
            // A raised or lowered letter is not a line of its own.
            if gap > size * 0.5 {
                count += 1;
                if count > 2 {
                    return None;
                }
            }
        }
        last = Some((y, size));
    }
    None
}

/// Settles what the spacing after each letter is. It is tracking, and part of the letter, or
/// a spaced-out heading reads as several words. But some typesetters give every letter a wide
/// spacing and pull it back between the letters of a word: then what is left is a space. So is
/// a spacing wider than a letter, which sets the figures of a table apart.
fn settle_spacing(glyphs: &mut [Glyph]) {
    for run in glyphs.chunk_by_mut(|a, b| a.y == b.y && (a.spacing - b.spacing).abs() < 0.001) {
        let pulled_back = run[0].spacing > run[0].size * 0.2
            && run
                .windows(2)
                .any(|pair| (pair[1].x - pair[0].end).abs() < pair[0].size * 0.1);
        if pulled_back || run[0].spacing > run[0].size {
            // What follows each gap is measured for a space, as if it began a new word.
            run.iter_mut().skip(1).for_each(|g| g.word_start = true);
        } else {
            run.iter_mut().for_each(|g| g.end += g.spacing);
        }
    }
}

/// A line such as `name_C  11/1/05  10:19 AM  Page 324`: a file name, date, time and page
/// number printed in the margin of the sheet, off the page.
fn stamp(line: &str) -> bool {
    let words: Vec<&str> = line.split_whitespace().collect();
    matches!(
        words[..],
        [.., date, time, "AM" | "PM", "Page", number]
            if date.matches('/').count() == 2
                && time.contains(':')
                && (number.bytes().all(|b| b.is_ascii_digit())
                    // The pages before the first are numbered in roman figures.
                    || number.bytes().all(|b| b"ivxlc".contains(&b)))
    )
}

/// Puts back together the words a line's end broke in two. After a hyphen, only a word the
/// book also writes whole is joined, so a compound such as `self-contradictory` keeps its
/// hyphen. Some files lost the hyphen: there the whole word must stand inside lines, and
/// over twenty times as often as one of its pieces, and the book must never write the two
/// pieces side by side.
pub(crate) fn join_broken_words(pages: &mut [String]) {
    fn words(text: &str) -> impl Iterator<Item = &str> {
        text.split(|c: char| !c.is_alphabetic())
            .filter(|word| !word.is_empty())
    }
    let mut whole = HashSet::new();
    // The words with another on each side, so none of them is a broken piece.
    let mut inside: HashMap<String, usize> = HashMap::new();
    for line in pages.iter().flat_map(|page| page.split('\n')) {
        whole.extend(words(line).map(str::to_lowercase));
        let mut between = line.split_whitespace().skip(1).peekable();
        while let Some(token) = between.next() {
            if between.peek().is_some() {
                for word in words(token) {
                    *inside.entry(word.to_lowercase()).or_default() += 1;
                }
            }
        }
    }
    // Every pair of words a line end parts, and those of them also found inside a line.
    let pair = |line: &str, next: &str| {
        let head = words(line.split_whitespace().next_back()?).last()?;
        let tail = words(next.split_whitespace().next()?).next()?;
        Some((head.to_lowercase(), tail.to_lowercase()))
    };
    let parted: HashSet<(String, String)> = pages
        .iter()
        .flat_map(|page| page.split('\n').zip(page.split('\n').skip(1)))
        .filter(|(line, _)| line.ends_with(char::is_alphabetic))
        .filter_map(|(line, next)| pair(line, next))
        .collect();
    let mut beside: HashSet<(String, String)> = HashSet::new();
    for line in pages.iter().flat_map(|page| page.split('\n')) {
        for (a, b) in line.split_whitespace().zip(line.split_whitespace().skip(1)) {
            if a.ends_with(char::is_alphabetic)
                && let Some(pair) = pair(a, b)
                && parted.contains(&pair)
            {
                beside.insert(pair);
            }
        }
    }
    for page in pages {
        let mut lines: Vec<String> = page.split('\n').map(str::to_owned).collect();
        let mut emptied = Vec::new();
        for at in 1..lines.len() {
            let (above, below) = lines.split_at_mut(at);
            let (line, next) = (&mut above[at - 1], &mut below[0]);
            let (stem, hyphen) = match line.strip_suffix('-') {
                Some(stem) => (stem, true),
                None => (line.as_str(), false),
            };
            let head = stem
                .rsplit(|c: char| !c.is_alphabetic())
                .next()
                .unwrap_or_default();
            let rest = next.split_whitespace().next().unwrap_or_default();
            let tail = words(rest).next().unwrap_or_default();
            if head.is_empty() || !rest.starts_with(char::is_lowercase) {
                continue;
            }
            let word = format!("{head}{tail}").to_lowercase();
            let broken = match hyphen {
                true => whole.contains(&word),
                false => {
                    let seen = |word: &str| inside.get(word).copied().unwrap_or(0);
                    !beside.contains(&(head.to_lowercase(), tail.to_lowercase()))
                        && [head, tail].iter().any(|piece| {
                            piece.chars().count() > 1
                                && seen(&piece.to_lowercase()) * 20 < seen(&word)
                        })
                }
            };
            if !broken {
                continue;
            }
            let joined = format!("{stem}{rest}");
            *next = next.trim_start()[rest.len()..].trim_start().to_owned();
            *line = joined;
            if next.is_empty() {
                emptied.push(at);
            }
        }
        // A line with nothing left would read as the end of a paragraph.
        for at in emptied.into_iter().rev() {
            lines.remove(at);
        }
        *page = lines.join("\n");
    }
}

/// The characters on one side of a bar: `side` is -1 above it and 1 below. They share the
/// baseline nearest the bar, within `reach` times their size.
fn part(slots: &[Option<Glyph>], bar: Rule, side: f64, reach: f64) -> Option<(Vec<usize>, f64)> {
    let distance = |g: &Glyph| (g.y - bar.y) * side;
    let beside = || {
        slots
            .iter()
            .enumerate()
            .filter_map(|(i, g)| Some((i, g.as_ref()?)))
            .filter(|(_, g)| {
                (bar.x0 - 0.5..=bar.x1 + 0.5).contains(&g.middle()) && distance(g) > 0.0
            })
    };
    // A radical sign hangs from its origin, so it says nothing about where the line is.
    let (_, anchor) = beside()
        .filter(|(_, g)| !g.blank() && g.text != "√" && distance(g) <= g.size * reach)
        .min_by(|a, b| distance(a.1).total_cmp(&distance(b.1)))?;
    let members = beside()
        .filter(|(_, g)| {
            (g.y - anchor.y).abs() < anchor.size * 0.9
                || (g.text == "√" && distance(g) <= g.size * reach)
        })
        .map(|(i, _)| i)
        .collect::<Vec<_>>();
    (members.len() <= MAX_PART_GLYPHS).then_some((members, anchor.size))
}

/// Parentheses, unless the part is a number or one character with its raised and lowered
/// runs.
fn grouped(part: &str) -> String {
    let mut depth = 0;
    let base: String = part
        .chars()
        .filter(|&c| {
            let mark = matches!(c, SUP | SUB | SUP_END | SUB_END);
            match c {
                SUP | SUB => depth += 1,
                SUP_END | SUB_END => depth -= 1,
                _ => {}
            }
            !mark && depth == 0
        })
        .collect();
    if base.chars().count() == 1 || base.chars().all(|c| c.is_ascii_digit() || c == '.') {
        part.to_string()
    } else {
        format!("({part})")
    }
}

/// A table has several lines of one width, or many close together. Fraction bars do not.
fn tabled(rules: &[Rule], bar: Rule) -> bool {
    let others = || rules.iter().filter(|o| (o.y - bar.y).abs() > 1.0);
    let alike = others()
        .filter(|o| (o.x0 - bar.x0).abs() < 1.0 && (o.x1 - bar.x1).abs() < 1.0)
        .count();
    let close = others()
        .filter(|o| o.x0 < bar.x1 && o.x1 > bar.x0 && (o.y - bar.y).abs() < 60.0)
        .count();
    alike >= 2 || close >= 4
}

/// Replaces the characters around each fraction bar with `numerator/denominator`. A table
/// that happens to look like a fraction is read as one.
fn fold_fractions(slots: &mut [Option<Glyph>], rules: &mut [Rule]) {
    // Shortest first, so a fraction inside a fraction is read before the outer one.
    rules.sort_by(|a, b| (a.x1 - a.x0).total_cmp(&(b.x1 - b.x0)));
    // The line over a square root starts where the radical sign ends.
    let rules: Vec<Rule> = rules
        .iter()
        .filter(|bar| {
            !slots.iter().flatten().any(|g| {
                g.text == "√"
                    && (g.end - bar.x0).abs() < g.size * 0.4
                    && (g.y - bar.y).abs() < g.size * 0.4
            })
        })
        .copied()
        .collect();
    for &bar in &rules {
        if tabled(&rules, bar) {
            continue;
        }
        let (Some((above, size_above)), Some((below, size_below))) =
            (part(slots, bar, -1.0, 1.6), part(slots, bar, 1.0, 1.8))
        else {
            continue;
        };
        let size = size_above.max(size_below);
        // A typesetter draws a numerator, its bar and its denominator together. Table and
        // diagram lines are drawn apart from the text that happens to surround them.
        let drawn = |members: &[usize]| {
            members
                .iter()
                .filter_map(|&i| slots[i].as_ref())
                .fold((usize::MAX, 0), |(first, last), g| {
                    (first.min(g.drawn.0), last.max(g.drawn.1))
                })
        };
        let (top, bottom) = (drawn(&above), drawn(&below));
        let apart = top.0.max(bottom.0).saturating_sub(top.1.min(bottom.1));
        let from_bar = |(first, last): (usize, usize)| {
            first
                .saturating_sub(bar.at)
                .max(bar.at.saturating_sub(last.saturating_add(1)))
        };
        if apart > MAX_DRAWN_APART || from_bar(top).min(from_bar(bottom)) > MAX_BAR_APART {
            continue;
        }
        // Both sides sit centred on a fraction bar, and the wider one about fills it. An
        // underline or a table line fails one of these.
        let span = |members: &[usize]| {
            members
                .iter()
                .filter_map(|&i| slots[i].as_ref())
                .filter(|g| !g.blank())
                .fold((f64::MAX, f64::MIN), |(lo, hi), g| {
                    (lo.min(g.x), hi.max(g.end))
                })
        };
        let spans = [span(&above), span(&below)];
        let centred = spans
            .iter()
            .all(|(lo, hi)| (lo + hi - bar.x0 - bar.x1).abs() < size * 1.2);
        let widest = spans.iter().map(|(lo, hi)| hi - lo).fold(0.0, f64::max);
        // A gap as wide as a column space means two table cells, not one expression.
        let columns = [&above, &below].iter().any(|members| {
            let mut spans: Vec<(f64, f64)> = members
                .iter()
                .filter_map(|&i| slots[i].as_ref())
                .filter(|g| !g.blank())
                .map(|g| (g.x, g.end))
                .collect();
            spans.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut reached = f64::MAX;
            spans.iter().any(|&(x, end)| {
                let apart = x - reached > size * 0.9;
                reached = if reached == f64::MAX {
                    end
                } else {
                    reached.max(end)
                };
                apart
            })
        });
        if columns || !centred || bar.x1 - bar.x0 - widest > size * 1.2 {
            continue;
        }
        // Text running on past the bar, on the same baseline, means a line of prose.
        let continues = slots.iter().enumerate().any(|(i, g)| {
            let Some(g) = g else { return false };
            !g.blank()
                && !above.contains(&i)
                && !below.contains(&i)
                && g.end > bar.x0 - size * 0.6
                && g.x < bar.x1 + size * 0.6
                && above.iter().chain(&below).any(|&m| {
                    // A radical sign's origin is level with the text outside the fraction.
                    slots[m]
                        .as_ref()
                        .is_some_and(|m| m.text != "√" && (g.y - m.y).abs() < m.size * 0.25)
                })
                // Unless it belongs to the fraction next door.
                && !rules.iter().any(|other| {
                    (other.x0 != bar.x0)
                        && (other.y - bar.y).abs() < 1.0
                        && (other.x0..=other.x1).contains(&g.middle())
                })
        });
        if continues {
            continue;
        }
        // Neither side of a fraction is a sentence. Single letters are symbols, not words.
        let prose = [&above, &below].iter().any(|members| {
            let glyphs = members.iter().filter_map(|&i| slots[i].as_ref());
            let words = layout(glyphs)
                .split_whitespace()
                .filter(|word| word.chars().filter(|c| c.is_alphabetic()).count() > 1)
                .count();
            words > 7
        });
        if prose {
            continue;
        }
        let mut side = |members: &[usize]| {
            let glyphs: Vec<Glyph> = members.iter().filter_map(|&i| slots[i].take()).collect();
            grouped(layout(&glyphs).trim())
        };
        let span = (top.0.min(bottom.0), top.1.max(bottom.1));
        let text = format!("{}/{}", side(&above), side(&below));
        let first = above.iter().chain(&below).copied().min().unwrap_or(0);
        slots[first] = Some(Glyph {
            spacing: 0.0,
            x: bar.x0,
            end: bar.x1,
            // A bar sits about a quarter of the type size above the line's baseline.
            y: bar.y + size * 0.25,
            size,
            word_start: true,
            fraction: true,
            drawn: span,
            text,
        });
    }
}

impl OutputDev for PageText {
    fn begin_page(
        &mut self,
        number: u32,
        media: &MediaBox,
        _: Option<(f64, f64, f64, f64)>,
    ) -> Result<(), OutputError> {
        self.page = number.saturating_sub(1) as usize;
        self.glyphs.clear();
        self.turns.clear();
        self.segments.clear();
        self.slant = None;
        self.bytes = 0;
        self.sides = (media.llx, media.urx);
        self.top = media.ury - media.lly;
        Ok(())
    }

    fn end_page(&mut self) -> Result<(), OutputError> {
        // Text turned another way is read apart, after what most of the page says.
        let mut parts: [Vec<Glyph>; 4] = Default::default();
        for (glyph, &turn) in std::mem::take(&mut self.glyphs)
            .into_iter()
            .zip(&self.turns)
        {
            parts[usize::from(turn)].push(glyph);
        }
        let mut parts: Vec<(Turn, Vec<Glyph>)> = (0..).zip(parts).collect();
        parts.retain(|(_, glyphs)| !glyphs.is_empty());
        parts.sort_by_key(|(_, glyphs)| std::cmp::Reverse(glyphs.len()));
        // The figures are marked in the text that most of the page says.
        let has_figures = self.figures.get(self.page).is_some_and(|f| !f.is_empty());
        if has_figures && parts.is_empty() {
            parts.push((0, Vec::new()));
        }
        let placed = match parts.first_mut() {
            Some((turn, glyphs)) if has_figures => self.take_figures(*turn, glyphs),
            _ => Vec::new(),
        };
        let text = parts
            .into_iter()
            .map(|(turn, glyphs)| self.read(glyphs, turn))
            .collect::<Vec<_>>()
            .join("\n\n");
        // `pdf-extract` does not say what lies outside the page, so the typesetter's stamp
        // is known by what it says.
        let text = match text.lines().any(stamp) {
            true => text
                .split('\n')
                .filter(|line| !stamp(line))
                .collect::<Vec<_>>()
                .join("\n"),
            false => text,
        };
        self.total += text.len();
        self.pages.push(text);
        self.placed.push(placed);
        self.bytes = 0;
        Ok(())
    }

    fn output_character(
        &mut self,
        at: &Transform,
        width: f64,
        spacing: f64,
        font_size: f64,
        character: &str,
    ) -> Result<(), OutputError> {
        if self.total + self.bytes > self.limit || self.glyphs.len() >= MAX_PAGE_GLYPHS {
            self.over_limit = true;
            return Err(OutputError::FormatError(std::fmt::Error));
        }
        let size = (at.m11 * at.m22 - at.m12 * at.m21).abs().sqrt() * font_size;
        let spacing = if font_size == 0.0 {
            0.0
        } else {
            (spacing * size / font_size).max(0.0)
        };
        let text: String = character.chars().filter(|c| !c.is_control()).collect();
        self.bytes += text.len();
        let angle = at.m12.atan2(at.m11);
        let quarters = angle / std::f64::consts::FRAC_PI_2;
        let turn = quarters.round().rem_euclid(4.0) as Turn;
        let (mut x, mut y) = (at.m31, at.m32);
        let mut text = text;
        if (quarters - quarters.round()).abs() < 0.05 {
            self.slant = None;
        } else {
            if self.slant.is_none() {
                // A slanted label is not part of the line it starts beside.
                text.insert(0, '\n');
            }
            let slant = match self.slant.take() {
                Some(slant) if !self.word_start && (slant.angle - angle).abs() < 0.05 => slant,
                _ => Slant {
                    from: (x, y),
                    angle,
                },
            };
            let along = (x - slant.from.0).hypot(y - slant.from.1);
            (x, y) = slant.from;
            match turn {
                0 => x += along,
                1 => y += along,
                2 => x -= along,
                _ => y -= along,
            }
            self.slant = Some(slant);
        }
        self.turns.push(turn);
        let (x, y) = turned(turn, x, y, self.top);
        self.glyphs.push(Glyph {
            x,
            end: x + width * size,
            spacing,
            y,
            size,
            word_start: std::mem::take(&mut self.word_start),
            fraction: false,
            drawn: (self.glyphs.len(), self.glyphs.len()),
            text,
        });
        Ok(())
    }

    fn stroke(
        &mut self,
        ctm: &Transform,
        _: &ColorSpace,
        _: &[f64],
        path: &Path,
    ) -> Result<(), OutputError> {
        let mut from = None;
        for op in &path.ops {
            match *op {
                PathOp::MoveTo(x, y) => from = Some(place(ctm, x, y)),
                PathOp::LineTo(x, y) => {
                    let to = place(ctm, x, y);
                    if let Some(from) = from
                        && ((from.1 - to.1).abs() < 0.2 || (from.0 - to.0).abs() < 0.2)
                    {
                        self.segment(from, to);
                    }
                    from = Some(to);
                }
                PathOp::CurveTo(.., x, y) => from = Some(place(ctm, x, y)),
                PathOp::Rect(x, y, width, height) if self.segments.len() < MAX_SEGMENTS => {
                    let (a, b) = (place(ctm, x, y), place(ctm, x + width, y + height));
                    // The frame around a table.
                    for y in [a.1, b.1] {
                        self.segments.push((FRAME, (a.0, y), (b.0, y)));
                    }
                    from = None;
                }
                PathOp::Rect(..) | PathOp::Close => from = None,
            }
        }
        Ok(())
    }

    fn fill(
        &mut self,
        ctm: &Transform,
        _: &ColorSpace,
        _: &[f64],
        path: &Path,
    ) -> Result<(), OutputError> {
        // A line can also be drawn as a very thin filled box, or as the outline of one.
        let mut line = |(a, b): ((f64, f64), (f64, f64))| {
            if (a.1 - b.1).abs() < 1.5 || (a.0 - b.0).abs() < 1.5 {
                self.segment(a, b);
            }
        };
        // The corners of the outline so far.
        let mut outline: Option<((f64, f64), (f64, f64))> = None;
        for op in &path.ops {
            let corner = match *op {
                PathOp::MoveTo(x, y) => {
                    outline.take().into_iter().for_each(&mut line);
                    place(ctm, x, y)
                }
                PathOp::LineTo(x, y) | PathOp::CurveTo(.., x, y) => place(ctm, x, y),
                PathOp::Rect(x, y, width, height) => {
                    line((place(ctm, x, y), place(ctm, x + width, y + height)));
                    continue;
                }
                PathOp::Close => continue,
            };
            let (low, high) = outline.unwrap_or((corner, corner));
            outline = Some((
                (low.0.min(corner.0), low.1.min(corner.1)),
                (high.0.max(corner.0), high.1.max(corner.1)),
            ));
        }
        outline.into_iter().for_each(line);
        Ok(())
    }

    fn begin_word(&mut self) -> Result<(), OutputError> {
        self.word_start = true;
        Ok(())
    }

    fn end_word(&mut self) -> Result<(), OutputError> {
        Ok(())
    }

    fn end_line(&mut self) -> Result<(), OutputError> {
        Ok(())
    }
}

/// Where the current transformation puts a point of a path.
fn place(ctm: &Transform, x: f64, y: f64) -> (f64, f64) {
    (
        ctm.m11 * x + ctm.m21 * y + ctm.m31,
        ctm.m12 * x + ctm.m22 * y + ctm.m32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_broken_at_a_line_end_is_joined_only_if_the_book_writes_it_whole() {
        let mut pages = [
            "a commen-\ntary, on self-\ncontradiction and Romano-\nBritish".to_string(),
            "Commentary; self; contradiction; romanobritish".to_string(),
        ];
        join_broken_words(&mut pages);
        assert_eq!(
            pages[0],
            "a commentary,\non self-\ncontradiction and Romano-\nBritish"
        );
    }

    #[test]
    fn a_word_broken_without_a_hyphen_is_joined_only_if_a_piece_is_no_word() {
        let mut pages = [
            "why func\ntionalists ask how\never much in\ntrinsic it is, or stays un\nknown"
                .to_string(),
            "the functionalists said how ever so in however far intrinsic was it".to_string(),
        ];
        join_broken_words(&mut pages);
        assert_eq!(
            pages[0],
            "why functionalists\nask how\never much intrinsic\nit is, or stays un\nknown"
        );
    }

    #[test]
    fn a_piece_that_is_rare_on_its_own_does_not_stop_a_join_or_leave_a_blank_line() {
        let mut pages = [
            "a powerful na\ntion\nstates".to_string(),
            format!("one tion and {}so on", "nation ".repeat(21)),
        ];
        join_broken_words(&mut pages);
        assert_eq!(pages[0], "a powerful nation\nstates");
    }

    #[test]
    fn only_a_typesetters_stamp_is_a_stamp() {
        assert!(stamp("b_C  1/2/05  10:19 AM  Page 4"));
        assert!(stamp("b_fm  1/2/05  3:58 PM  Page xliv"));
        assert!(!stamp("Meet at 10:19 AM on Page 324"));
    }

    #[test]
    fn a_stroke_joins_the_relation_it_crosses_out() {
        assert_eq!(tidy("a \u{eff9}= b \u{eff9}∈ c \u{eff9}x"), "a ≠ b ∉ c /x");
    }

    #[test]
    fn a_page_of_endless_blank_characters_is_stopped() {
        let mut page = PageText::new(1 << 30);
        let at = Transform::row_major(1.0, 0.0, 0.0, 1.0, 0.0, 0.0);
        let stopped = (0..MAX_PAGE_GLYPHS + 2)
            .any(|_| page.output_character(&at, 0.0, 0.0, 10.0, "").is_err());
        assert!(stopped && page.over_limit);
    }

    #[test]
    fn letters_run_together_by_the_typesetter_are_spelled_out() {
        assert_eq!(
            tidy("\u{fb01}eld \u{fb02}ow o\u{fb00}ice"),
            "field flow office"
        );
        assert_eq!(
            tidy("en\u{ad} gages and en\u{ad}\ngaged, co\u{ad}op"),
            "engages and engaged, coop"
        );
        // A root sign's bar, drawn with a glyph that claims to be a ligature.
        assert_eq!(tidy("\u{fb03}\u{fb03}\u{fb03} 2C"), "\u{221a} 2C");
        assert_eq!(tidy("H\u{fb02}FFDING \u{f0b7}"), "H\u{d8}FFDING \u{2022}");
    }

    /// Positions are those of the softmax equation in "Attention Is All You Need".
    #[test]
    fn a_square_root_under_a_fraction_bar_stays_in_the_fraction() {
        let mut page = PageText::new(1 << 20);
        let media = MediaBox {
            llx: 0.0,
            lly: 0.0,
            urx: 600.0,
            ury: 800.0,
        };
        page.begin_page(1, &media, None).unwrap();
        // x, height above the page's foot, width, size, the character.
        for (x, y, width, size, character) in [
            (350.5, 319.2, 3.9, 10.0, "("),
            (355.6, 325.9, 7.9, 10.0, "Q"),
            (363.5, 325.9, 8.4, 10.0, "K"),
            (372.7, 329.6, 4.7, 7.0, "T"),
            (358.1, 319.5, 8.3, 10.0, "√"),
            (366.4, 311.8, 5.2, 10.0, "d"),
            (371.6, 310.3, 4.2, 7.0, "k"),
            (380.1, 319.2, 3.9, 10.0, ")"),
        ] {
            let at = Transform::row_major(1.0, 0.0, 0.0, 1.0, x, y);
            page.begin_word().unwrap();
            page.output_character(&at, width / size, 0.0, size, character)
                .unwrap();
        }
        // The line over the root, then the fraction bar.
        for (from, to, y) in [(366.4, 376.5, 319.7), (355.6, 378.9, 321.7)] {
            let path = Path {
                ops: vec![PathOp::MoveTo(from, y), PathOp::LineTo(to, y)],
            };
            let ctm = Transform::row_major(1.0, 0.0, 0.0, 1.0, 0.0, 0.0);
            page.stroke(&ctm, &ColorSpace::DeviceGray, &[], &path)
                .unwrap();
        }
        page.end_page().unwrap();
        let text = page.pages[0]
            .replace([SUP, SUB], "^")
            .replace([SUP_END, SUB_END], "");
        assert!(text.contains("( (QK^T)/(√d^k) )"), "{text:?}");
    }
}
