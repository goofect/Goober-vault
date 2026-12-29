//! Domain layer: tables. A printed table has lines of one width above it, below it and
//! usually under its heading. Between those, columns are the strips no row prints in.

use crate::pdf_text::{CELL, Glyph, ROW, Rule, TABLE, TABLE_END, layout};

/// Shorter lines sit under one heading, or are fraction bars.
const MIN_WIDTH: f64 = 80.0;
/// The most printed lines in a table's heading.
const MAX_HEADING: usize = 8;
/// How many pairs of lines are tried on a page, as each one reads the text between them.
const MAX_TRIES: usize = 300;

/// The characters of one printed line, as positions in the page, in the order drawn.
struct Line {
    /// Where its first letter is.
    x: f64,
    y: f64,
    size: f64,
    /// Its place between the table's lines.
    band: usize,
    members: Vec<usize>,
}

/// Lines drawn one per column, end to end, are one line across the table.
fn joined(rules: &[Rule]) -> Vec<Rule> {
    let mut rules = rules.to_vec();
    rules.sort_by(|a, b| a.y.total_cmp(&b.y));
    let mut out: Vec<Rule> = Vec::new();
    for level in rules.chunk_by_mut(|a, b| b.y - a.y < 1.0) {
        level.sort_by(|a, b| a.x0.total_cmp(&b.x0));
        let first = out.len();
        for &rule in level.iter() {
            match out[first..].last_mut() {
                Some(last) if rule.x0 - last.x1 < 3.0 => last.x1 = last.x1.max(rule.x1),
                _ => out.push(rule),
            }
        }
    }
    out.retain(|rule| rule.x1 - rule.x0 >= MIN_WIDTH);
    out
}

/// Replaces the characters of each ruled table with one that holds its rows and cells. A
/// table that fills a page `sideways` may run on to the next, and then has no last line.
pub(crate) fn fold_tables(slots: &mut [Option<Glyph>], rules: &[Rule], sideways: bool) {
    let mut bars = joined(rules);
    let mut tries = 0;
    while let Some(&first) = bars.first() {
        let (mut group, rest): (Vec<Rule>, Vec<Rule>) = bars
            .into_iter()
            .partition(|o| (o.x0 - first.x0).abs() < 3.0 && (o.x1 - first.x1).abs() < 3.0);
        bars = rest;
        let foot = slots.iter().flatten().map(|g| g.y).fold(f64::MIN, f64::max) + 1.0;
        let last = group[group.len() - 1];
        if sideways && foot - last.y > MIN_WIDTH && caption_above(slots, &group[0]).is_some() {
            group.push(Rule { y: foot, ..last });
        }
        let mut top = 0;
        while top + 1 < group.len() {
            let mut best = widest(slots, &group[top..], &mut tries);
            // The caption of a table is not its first row.
            if caption_above(slots, &group[top + 1]).is_some_and(|y| y > group[top].y)
                && let Some(found) = widest(slots, &group[top + 1..], &mut tries)
            {
                top += 1;
                best = Some(found);
            }
            if tries > MAX_TRIES {
                return;
            }
            let mut next = top + 1;
            if let Some((bars, (_, members, table))) = best {
                for &i in &members {
                    slots[i] = None;
                }
                slots[members[0]] = Some(table);
                next = top + bars;
            }
            top = next;
        }
    }
}

/// The table that starts at the first of `bars`, and how many bars down it ends. Of two
/// tables one above the other, each has more columns than both read as one.
fn widest(slots: &[Option<Glyph>], bars: &[Rule], tries: &mut usize) -> Option<(usize, Found)> {
    let mut best: Option<(usize, Found)> = None;
    for bottom in (1..bars.len()).rev() {
        *tries += 1;
        if *tries > MAX_TRIES {
            return None;
        }
        if let Some(found) = read(slots, &bars[..=bottom])
            && best.as_ref().is_none_or(|(_, most)| found.0 > most.0)
        {
            best = Some((bottom, found));
        }
    }
    best
}

/// Where the caption right above a line is, such as `Table 1  Alpha by group`.
fn caption_above(slots: &[Option<Glyph>], first: &Rule) -> Option<f64> {
    let above: Vec<usize> = (0..slots.len())
        .filter(|&i| {
            slots[i].as_ref().is_some_and(|g| {
                (first.x0 - 3.0..=first.x1 + 3.0).contains(&g.middle())
                    && (first.y - g.size * 8.0..=first.y).contains(&g.y)
            })
        })
        .collect();
    let mut below = first.y;
    for line in lines(slots, &above, std::slice::from_ref(first))
        .iter()
        .rev()
    {
        if below - line.y > line.size * 2.5 {
            return None;
        }
        below = line.y;
        if is_caption(slots, line) {
            return Some(line.y);
        }
    }
    None
}

fn is_caption(slots: &[Option<Glyph>], line: &Line) -> bool {
    let text = layout(line.members.iter().filter_map(|&i| slots[i].as_ref()));
    let mut words = text.split_whitespace();
    let numeral = |word: &str| {
        word.contains(|c: char| c.is_ascii_digit()) || word.chars().all(|c| "IVX.".contains(c))
    };
    words
        .next()
        .is_some_and(|word| word.eq_ignore_ascii_case("table"))
        && words.next().is_some_and(numeral)
}

/// How many columns a table has, the characters in it, and what replaces them.
type Found = (usize, Vec<usize>, Glyph);

/// The table between the first and last of `bars`, or `None` when the text there is not one.
fn read(slots: &[Option<Glyph>], bars: &[Rule]) -> Option<Found> {
    // A heading over several columns may have a line of its own under it, so the reading
    // that finds the most columns is taken.
    let captioned = caption_above(slots, bars.first()?).is_some();
    (0..bars.len().min(4) - 1)
        .rev()
        .flat_map(|bands| [(bands, false), (bands, true)])
        .filter(|&(_, captioned_reading)| captioned || !captioned_reading)
        .filter_map(|(bands, captioned)| read_below(slots, bars, bands, captioned))
        .max_by_key(|(columns, ..)| *columns)
}

/// The same, with the text above the line numbered `bands` as the heading.
fn read_below(
    slots: &[Option<Glyph>],
    bars: &[Rule],
    bands: usize,
    captioned: bool,
) -> Option<Found> {
    let (first, last) = (bars.first()?, bars.last()?);
    let at = |i: usize| slots[i].as_ref();
    let mut members: Vec<usize> = (0..slots.len())
        .filter(|&i| {
            at(i).is_some_and(|g| {
                (first.x0 - 3.0..=first.x1 + 3.0).contains(&g.middle())
                    && g.y > first.y
                    && g.y - g.size * 0.3 < last.y
            })
        })
        .collect();
    let mut lines = lines(slots, &members, bars);
    // The heading may span columns, and so may a line that is all one piece.
    let heading = |line: &Line| line.band < bands;
    let width = first.x1 - first.x0;
    let ink = |line: &Line| {
        let mut spans: Vec<(f64, f64)> = line
            .members
            .iter()
            .filter_map(|&i| at(i))
            .filter(|g| !g.blank())
            .map(|g| (g.x, g.end))
            .collect();
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        spans
    };
    // How far the line runs, when it is all one piece.
    let piece = |line: &Line| {
        let spans = ink(line);
        let mut end = spans[0].1;
        let one = spans.iter().all(|span| {
            let near = span.0 - end < line.size * 0.7;
            end = end.max(span.1);
            near
        });
        one.then(|| (spans[0].0, end))
    };
    let whole = |line: &Line| {
        piece(line).is_some_and(|(from, to)| {
            to - from > width * 0.4
            // Under a caption, this is a cell that runs on below the first column.
            && !(captioned && from > first.x0 + width * 0.1)
        })
    };
    // A name for the rows below it, which may run on over the next column.
    let named = |line: &Line| {
        captioned && piece(line).is_some_and(|(from, _)| from < first.x0 + width * 0.1)
    };
    // The source of a table is told below it, inside its frame.
    let mut left_out = Vec::new();
    while captioned && lines.last().is_some_and(&whole) {
        left_out.extend(lines.pop()?.members);
    }
    members.retain(|i| !left_out.contains(i));
    // Never over a table already read, or on into the next one.
    let other = members
        .iter()
        .any(|&i| at(i).is_some_and(|g| g.text.contains(TABLE)))
        || lines
            .iter()
            .any(|line| line.band > 0 && is_caption(slots, line));
    if other {
        return None;
    }
    let body: Vec<&Line> = lines.iter().filter(|line| !heading(line)).collect();
    let rows: Vec<&&Line> = body.iter().filter(|line| !whole(line)).collect();
    if rows.len() < 2 || rows.len() * 10 < body.len() * 6 {
        return None;
    }
    // A paragraph between two tables, or above one.
    let paragraph = body
        .windows(3)
        .any(|lines| lines.iter().all(|line| whole(line)));
    if paragraph || lines.len() - body.len() > MAX_HEADING {
        return None;
    }
    let size = rows.iter().map(|line| line.size).fold(0.0, f64::max);
    let parted: Vec<&&Line> = rows.iter().copied().filter(|line| !named(line)).collect();
    let gaps = gutters(
        parted.iter().flat_map(|line| ink(line)).collect(),
        // With few rows, the spaces between words line up by chance.
        size * match parted.len() {
            0..4 => 1.5,
            4..10 => 0.7,
            _ => 0.4,
        },
    );
    if gaps.is_empty() {
        return None;
    }
    let cells: Vec<Vec<String>> = lines
        .iter()
        .map(|line| {
            cells(
                slots,
                line,
                &gaps,
                heading(line) || whole(line) || named(line),
            )
        })
        .collect();
    let body_cells = || {
        lines
            .iter()
            .zip(&cells)
            .filter(|(line, _)| !heading(line) && !whole(line))
            .map(|(_, cells)| cells)
    };
    let length = |column: usize| {
        let (count, total) = body_cells()
            .map(|cells| cells[column].chars().count())
            .filter(|&n| n > 0)
            .fold((0, 0), |(count, total), n| (count + 1, total + n));
        total / count.max(1)
    };
    // Columns of prose, or an index, between the lines at the head and foot of a page.
    let ruled = bars.len() >= 5 && lines.len() < bars.len() * 4;
    // How far each column is filled on each line. Lines of prose fill theirs.
    let ends: Vec<Vec<f64>> = rows
        .iter()
        .map(|line| {
            let mut ends = vec![f64::MIN; gaps.len() + 1];
            for g in line.members.iter().filter_map(|&i| at(i)) {
                let column = gaps.iter().take_while(|&&gap| gap < g.middle()).count();
                if !g.blank() {
                    ends[column] = ends[column].max(g.end);
                }
            }
            ends
        })
        .collect();
    let edge = |column: usize| {
        ends.iter()
            .map(|ends| ends[column])
            .fold(f64::MIN, f64::max)
    };
    let edges: Vec<f64> = (0..=gaps.len()).map(edge).collect();
    let prose = body_cells()
        .zip(&ends)
        .filter(|(cells, ends)| {
            let full =
                |i: &usize| cells[*i].chars().count() >= 25 && ends[*i] > edges[*i] - size * 2.0;
            (0..cells.len()).filter(full).count() > 1
        })
        .count();
    let figures = (1..=gaps.len()).any(|column| {
        let cells = || body_cells().map(|cells| &cells[column]);
        let printed = cells().filter(|cell| !cell.is_empty()).count();
        cells().filter(|cell| number(cell)).count() * 10 > printed.max(4) * 7
    });
    let longest = (0..=gaps.len()).map(length).max()?;
    // Two columns of references do not line up, so few of their lines are side by side.
    let shortest = (0..=gaps.len()).map(length).min()?;
    let wordy = prose * 10 > rows.len() * 3 || (rows.len() >= 15 && shortest >= 25);
    if !captioned && ((!ruled && wordy) || (bars.len() == 2 && longest > 12 && !figures)) {
        return None;
    }
    let table = rows_of(&lines, &cells, ruled);
    // The labels of a diagram also stand in rows, with gaps. A row may only name a group.
    let full: Vec<usize> = table
        .iter()
        .filter(|row| row[1..].iter().any(|cell| !cell.is_empty()))
        .map(|row| row.iter().filter(|cell| !cell.is_empty()).count())
        .collect();
    let all = full.len() * (gaps.len() + 1);
    let filled: usize = full.iter().sum();
    if full.len() < 2
        || filled * 10 < all * if captioned { 3 } else { 6 }
        || (full.len() == 2 && filled < all)
    {
        return None;
    }
    let mut text = format!("\n\n{TABLE}");
    for row in &table {
        text.push(ROW);
        text.push_str(&row.join(&CELL.to_string()));
    }
    text.push_str(&format!("{TABLE_END}\n\n"));
    let drawn = members
        .iter()
        .filter_map(|&i| at(i))
        .fold((usize::MAX, 0), |(lo, hi), g| {
            (lo.min(g.drawn.0), hi.max(g.drawn.1))
        });
    let glyph = Glyph {
        x: first.x0,
        end: first.x1,
        y: lines.last()?.y,
        size,
        word_start: true,
        fraction: true,
        spacing: 0.0,
        drawn,
        text,
    };
    Some((gaps.len() + 1, members, glyph))
}

fn lines(slots: &[Option<Glyph>], members: &[usize], bars: &[Rule]) -> Vec<Line> {
    let at = |i: usize| slots[i].as_ref();
    let mut sorted: Vec<(usize, &Glyph)> = members
        .iter()
        .filter_map(|&i| Some((i, at(i)?)))
        .filter(|(_, g)| !g.blank())
        .collect();
    sorted.sort_by(|a, b| a.1.y.total_cmp(&b.1.y));
    let mut lines: Vec<Line> = Vec::new();
    for (i, g) in sorted {
        match lines.last_mut() {
            // Raised and lowered letters stay with their line.
            Some(line) if g.y - line.y < line.size.max(g.size) * 0.5 => {
                line.members.push(i);
                line.x = line.x.min(g.x);
                // The largest letters say where the line is.
                if g.size > line.size {
                    (line.y, line.size) = (g.y, g.size);
                }
            }
            _ => lines.push(Line {
                x: g.x,
                y: g.y,
                size: g.size,
                band: 0,
                members: vec![i],
            }),
        }
    }
    // Spaces that were drawn part the words.
    for &i in members {
        if let Some(g) = at(i).filter(|g| g.blank())
            && let Some(line) = lines
                .iter_mut()
                .find(|line| (line.y - g.y).abs() < line.size * 0.3)
        {
            line.members.push(i);
        }
    }
    for line in &mut lines {
        line.members.sort_unstable();
        let middle = line.y - line.size * 0.3;
        line.band = bars[1..].iter().take_while(|bar| bar.y < middle).count();
    }
    lines
}

/// The middles of the strips at least `least` wide that nothing is printed in.
fn gutters(mut spans: Vec<(f64, f64)>, least: f64) -> Vec<f64> {
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut end = f64::MAX;
    let mut out = Vec::new();
    for (x, to) in spans {
        if x - end >= least {
            out.push((x + end) / 2.0);
        }
        end = if end == f64::MAX { to } else { end.max(to) };
    }
    out
}

/// The text of a line in each column. A heading that runs over several columns goes in the
/// one it starts in.
fn cells(slots: &[Option<Glyph>], line: &Line, gaps: &[f64], spans: bool) -> Vec<String> {
    let glyphs: Vec<&Glyph> = line
        .members
        .iter()
        .filter_map(|&i| slots[i].as_ref())
        .collect();
    let parts = |gap: f64| {
        let (mut left, mut right) = (f64::MIN, f64::MAX);
        for g in glyphs.iter().filter(|g| !g.blank()) {
            if g.middle() < gap {
                left = left.max(g.end);
            } else {
                right = right.min(g.x);
            }
        }
        left == f64::MIN || right == f64::MAX || right - left > line.size * 0.6
    };
    let open: Vec<bool> = gaps.iter().map(|&gap| !spans || parts(gap)).collect();
    let mut columns: Vec<Vec<&Glyph>> = vec![Vec::new(); gaps.len() + 1];
    for g in &glyphs {
        let mut column = gaps.iter().take_while(|&&gap| gap < g.middle()).count();
        while column > 0 && !open[column - 1] {
            column -= 1;
        }
        columns[column].push(g);
    }
    columns
        .into_iter()
        .map(|glyphs| layout(glyphs).replace('\n', " ").trim().to_owned())
        .collect()
}

fn number(cell: &str) -> bool {
    let mut words = cell.split_whitespace();
    let digits = |word: &str| word.contains(|c: char| c.is_ascii_digit());
    let bare = |word: &str| !word.contains(char::is_alphabetic);
    // `0.136 s` is one too.
    let unit = |word: &str| word.chars().filter(|c| c.is_alphabetic()).count() <= 3;
    match (words.next(), words.next(), words.next()) {
        (Some(value), Some(name), None) if digits(value) && bare(value) => unit(name),
        _ => digits(cell) && bare(cell),
    }
}

/// Puts the lines of a cell that runs over several back into one row.
fn rows_of(lines: &[Line], cells: &[Vec<String>], ruled: bool) -> Vec<Vec<String>> {
    let steps = || lines.windows(2).map(|pair| pair[1].y - pair[0].y);
    let least = steps().fold(f64::MAX, f64::min);
    let wide = |step: f64| step > least * 1.3;
    // Rows set apart by a wider step, or by a line under each.
    let spaced = steps().filter(|&step| wide(step)).count() * 10 >= lines.len() * 3;
    let mut rows: Vec<Vec<String>> = Vec::new();
    // Where the row being read starts.
    let mut start = 0.0;
    for (at, line) in lines.iter().enumerate() {
        let new = at == 0 || {
            let before = &lines[at - 1];
            let numbers = cells[at][1..].iter().any(|cell| number(cell));
            let banded = line.band != before.band;
            let apart = wide(line.y - before.y);
            let starts = !cells[at][0].is_empty();
            // `Alpha and` over `others`, or `Alpha (not` over `Beta)`.
            let named = rows.last().is_some_and(|row| {
                let name = &row[0];
                row[1..].iter().all(String::is_empty)
                    && !name.is_empty()
                    && (cells[at][0].starts_with(char::is_lowercase)
                        || name.matches('(').count() > name.matches(')').count())
            });
            // The rest of a name is set in from its start, or follows a hyphen.
            let goes_on = !numbers
                && (cells[at][0].starts_with(char::is_lowercase)
                    && cells[at - 1][0].ends_with(['-', ','])
                    || rows.last().is_some_and(|row| {
                        row[1..].iter().any(|cell| !cell.is_empty()) && line.x > start + 3.0
                    }));
            // Figures under figures are rows even inside one frame. In parentheses they go
            // with those above.
            let under = cells[at][1..]
                .iter()
                .zip(&cells[at - 1][1..])
                .filter(|(cell, above)| number(cell) && number(above) && !cell.starts_with('('))
                .count();
            let both_named = starts && !cells[at - 1][0].is_empty();
            let stacked = under > 1 || under == 1 && both_named;
            banded
                || stacked
                || !ruled && !named && !goes_on && (apart || numbers || starts && !spaced)
        };
        match rows.last_mut() {
            Some(row) if !new => {
                for (cell, more) in row.iter_mut().zip(&cells[at]) {
                    if !cell.is_empty() && !more.is_empty() {
                        cell.push('\n');
                    }
                    cell.push_str(more);
                }
            }
            _ => {
                start = line.x;
                rows.push(cells[at].clone());
            }
        }
    }
    rows
}
