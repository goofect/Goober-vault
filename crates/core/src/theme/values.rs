//! Gradients and shadow lists in a theme. Only listed words and functions are accepted, so a
//! value can never name a file or an address (REQ-WRK-13).

/// The longest gradient or shadow list a theme may hold.
const MAX_VALUE_BYTES: usize = 2_000;

const GRADIENTS: [&str; 6] = [
    "linear-gradient",
    "radial-gradient",
    "conic-gradient",
    "repeating-linear-gradient",
    "repeating-radial-gradient",
    "repeating-conic-gradient",
];

const WORDS: [&str; 16] = [
    "to",
    "top",
    "bottom",
    "left",
    "right",
    "center",
    "at",
    "from",
    "circle",
    "ellipse",
    "closest-side",
    "closest-corner",
    "farthest-side",
    "farthest-corner",
    "inset",
    "transparent",
];

const UNITS: [&str; 6] = ["px", "em", "rem", "deg", "turn", "%"];

/// A color written in a value: sRGB channels from 0 to 1, and alpha.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Rgba {
    pub(super) srgb: [f64; 3],
    pub(super) alpha: f64,
}

/// Reads `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa` without the `#`.
pub(super) fn hex(digits: &str) -> Option<Rgba> {
    if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let width = match digits.len() {
        3 | 4 => 1,
        6 | 8 => 2,
        _ => return None,
    };
    let mut channels = [1.0; 4];
    for (index, channel) in channels.iter_mut().enumerate().take(digits.len() / width) {
        let text = &digits[index * width..(index + 1) * width];
        let value = u8::from_str_radix(text, 16).ok()?;
        let value = if width == 1 { value * 17 } else { value };
        *channel = f64::from(value) / 255.0;
    }
    let [red, green, blue, alpha] = channels;
    Some(Rgba {
        srgb: [red, green, blue],
        alpha,
    })
}

/// Checks a paint (colors and gradients, in layers) and returns the colors in it.
pub(super) fn paint(value: &str) -> Option<Vec<Rgba>> {
    let colors = scan(value)?;
    (!colors.is_empty()).then_some(colors)
}

/// Checks a list of shadows.
pub(super) fn shadows(value: &str) -> bool {
    scan(value).is_some()
}

fn scan(value: &str) -> Option<Vec<Rgba>> {
    if value.trim().is_empty() || value.len() > MAX_VALUE_BYTES || !value.is_ascii() {
        return None;
    }
    let bytes = value.as_bytes();
    let take = |start: usize, keep: fn(u8) -> bool| {
        start
            + bytes[start..]
                .iter()
                .take_while(|byte| keep(**byte))
                .count()
    };
    let mut colors = Vec::new();
    let mut depth = 0_u32;
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        match byte {
            b' ' | b'\t' | b'\n' | b'\r' | b',' => index += 1,
            b')' => {
                depth = depth.checked_sub(1)?;
                index += 1;
            }
            b'#' => {
                let end = take(index + 1, |byte| byte.is_ascii_alphanumeric());
                colors.push(hex(&value[index + 1..end])?);
                index = end;
            }
            b'0'..=b'9' | b'.' | b'-' | b'+' => {
                let digits = index + usize::from(matches!(byte, b'-' | b'+'));
                let number_end = take(digits, |byte| byte.is_ascii_digit() || byte == b'.');
                value[digits..number_end].parse::<f64>().ok()?;
                let end = take(number_end, |byte| {
                    byte.is_ascii_alphabetic() || byte == b'%'
                });
                let unit = &value[number_end..end];
                if !unit.is_empty() && !UNITS.contains(&unit) {
                    return None;
                }
                index = end;
            }
            b'a'..=b'z' => {
                let end = take(index, |byte| byte.is_ascii_lowercase() || byte == b'-');
                let word = &value[index..end];
                if bytes.get(end) == Some(&b'(') {
                    if matches!(word, "rgb" | "rgba") {
                        let close = end + value[end..].find(')')?;
                        colors.push(rgb(&value[end + 1..close])?);
                        index = close + 1;
                    } else if GRADIENTS.contains(&word) && depth == 0 {
                        depth += 1;
                        index = end + 1;
                    } else {
                        return None;
                    }
                } else {
                    match word {
                        "white" => colors.push(Rgba {
                            srgb: [1.0; 3],
                            alpha: 1.0,
                        }),
                        "black" => colors.push(Rgba {
                            srgb: [0.0; 3],
                            alpha: 1.0,
                        }),
                        _ if WORDS.contains(&word) => {}
                        _ => return None,
                    }
                    index = end;
                }
            }
            _ => return None,
        }
    }
    (depth == 0).then_some(colors)
}

/// The inside of `rgb(…)`: three channels from 0 to 255 and an optional alpha.
fn rgb(inside: &str) -> Option<Rgba> {
    let parts: Vec<&str> = inside
        .split([',', ' ', '/'])
        .filter(|part| !part.is_empty())
        .collect();
    if !(3..=4).contains(&parts.len()) {
        return None;
    }
    let number = |text: &str, whole: f64| {
        let (text, whole) = text
            .strip_suffix('%')
            .map_or((text, whole), |text| (text, 100.0));
        text.parse::<f64>()
            .ok()
            .filter(|value| (0.0..=whole).contains(value))
            .map(|value| value / whole)
    };
    Some(Rgba {
        srgb: [
            number(parts[0], 255.0)?,
            number(parts[1], 255.0)?,
            number(parts[2], 255.0)?,
        ],
        alpha: parts.get(3).map_or(Some(1.0), |alpha| number(alpha, 1.0))?,
    })
}
