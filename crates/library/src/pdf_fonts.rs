//! Domain layer: math fonts that PDFs label wrongly. Elsevier's fonts call an equals sign
//! `¼` and θ `q`, and `MathematicalPi` calls β `b` or gives a private character. Which
//! glyph is at which code is still known, so those fonts, and no others, get a corrected
//! character table.

use std::collections::HashMap;

use pdf_extract::{Dictionary, Document, Object, ObjectId, Stream};

use crate::{pdf_glyphs, pdf_paths};

/// TeX's extension font (`cmex10`) by position: tall brackets, their pieces, and the large
/// operators. A position it has nothing to say for is left as it is.
fn extension(position: u32) -> Option<char> {
    // Brackets come in growing sizes, always in the same order.
    const PAIRS: &str = "()[]⌊⌋⌈⌉{}⟨⟩";
    let nth = |text: &str, at: u32| text.chars().nth(at as usize);
    match position {
        0..=11 => nth(PAIRS, position),
        // The wide hats and tildes, each in three sizes.
        98..=100 => Some('^'),
        101..=103 => Some('~'),
        12 => Some('|'),
        13 => Some('‖'),
        14 | 30 | 44 | 46 => Some('/'),
        15 | 31 | 45 | 47 => Some('\\'),
        16..=19 | 32..=33 => nth("()", position % 2),
        20..=29 => nth("[]⌊⌋⌈⌉{}⟨⟩", position - 20),
        34..=43 => nth("[]⌊⌋⌈⌉{}⟨⟩", position - 34),
        48..=67 => nth("⎛⎞⎡⎤⎣⎦⎢⎥⎧⎫⎩⎭⎨⎬⎪⏐⎝⎠⎜⎟", position - 48),
        68..=69 => nth("⟨⟩", position - 68),
        70..=71 => Some('⊔'),
        72..=73 => Some('∮'),
        74..=75 => Some('⊙'),
        76..=77 => Some('⊕'),
        78..=79 => Some('⊗'),
        80..=95 => nth("∑∏∫⋃⋂⊎∧∨", (position - 80) % 8),
        96..=97 => Some('∐'),
        104..=111 => nth("[]⌊⌋⌈⌉{}", position - 104),
        112..=115 => Some('√'),
        _ => None,
    }
}

/// The position a glyph name stands for in a font named by TeX positions: `C17` is 17, and
/// an ordinary name is the position of the character it names.
fn position(glyph: &str) -> Option<u32> {
    const NAMES: &[(&str, u8)] = &[
        ("exclam", b'!'),
        ("quotedbl", b'"'),
        ("numbersign", b'#'),
        ("dollar", b'$'),
        ("percent", b'%'),
        ("ampersand", b'&'),
        ("quoteright", b'\''),
        ("parenleft", b'('),
        ("parenright", b')'),
        ("asterisk", b'*'),
        ("plus", b'+'),
        ("comma", b','),
        ("hyphen", b'-'),
        ("period", b'.'),
        ("slash", b'/'),
        ("zero", b'0'),
        ("one", b'1'),
        ("two", b'2'),
        ("three", b'3'),
        ("four", b'4'),
        ("five", b'5'),
        ("six", b'6'),
        ("seven", b'7'),
        ("eight", b'8'),
        ("nine", b'9'),
        ("colon", b':'),
        ("semicolon", b';'),
        ("less", b'<'),
        ("equal", b'='),
        ("greater", b'>'),
        ("question", b'?'),
        ("at", b'@'),
        ("bracketleft", b'['),
        ("backslash", b'\\'),
        ("bracketright", b']'),
        ("asciicircum", b'^'),
        ("underscore", b'_'),
        ("quoteleft", b'`'),
        ("braceleft", b'{'),
        ("bar", b'|'),
        ("braceright", b'}'),
        ("asciitilde", b'~'),
        ("onequarter", 188),
        ("onehalf", 189),
        ("Thorn", 222),
        ("Eth", 208),
        ("eth", 240),
        ("thorn", 254),
        ("Euro", 128),
    ];
    if let Some(number) = glyph.strip_prefix('C').filter(|n| !n.is_empty()) {
        return number.parse().ok();
    }
    match glyph.as_bytes() {
        [letter] if letter.is_ascii_alphabetic() => Some(u32::from(*letter)),
        _ => NAMES
            .iter()
            .find(|(name, _)| *name == glyph)
            .map(|(_, at)| u32::from(*at)),
    }
}

/// The Elsevier copy of TeX's extension font.
fn is_extension(font: &str) -> bool {
    font.starts_with("AdvP4C4E46")
}

/// The Greek letter a glyph is named after. Some copies of the Symbol font carry a
/// character table that says `q` for theta and `p` for pi.
fn greek(glyph: &str) -> Option<char> {
    const NAMES: &str = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu \
                         xi omicron pi rho sigma1 sigma tau upsilon phi chi psi omega";
    let at = NAMES.split(' ').position(|name| name == glyph)?;
    char::from_u32(0x3b1 + u32::try_from(at).ok()?)
}

/// What a glyph of the named font shows.
fn shown(font: &str, glyph: &str) -> Option<char> {
    if is_extension(font) {
        return extension(position(glyph)?);
    }
    if font.starts_with("AdvPSSym") {
        // These say what they are, unlike the rest of the font.
        match glyph {
            "ogonek" => return Some('∈'),
            "C210" => return Some('®'),
            "C211" => return Some('©'),
            "C212" => return Some('™'),
            _ => {}
        }
    }
    if matches!(font, "Symbol" | "SymbolMT")
        && let Some(shown) = greek(glyph)
    {
        return Some(shown);
    }
    // TeX keeps the arrow that points left where a space is written.
    if font.starts_with("AdvP4C4E74") && glyph == "space" {
        return Some('←');
    }
    // Some copies of SymbolMT number their glyphs rather than name them.
    if font.starts_with("SymbolMT") {
        match glyph {
            "g116" => return Some('≥'),
            "g120" => return Some('•'),
            _ => {}
        }
    }
    if let Some(shown) = position(glyph).and_then(|code| pdf_glyphs::lookup(font, code)) {
        return Some(shown);
    }
    if !font.starts_with("MathematicalPi") {
        return None;
    }
    if glyph == "HS11005" {
        return Some('≠');
    }
    Some(match glyph.strip_prefix('H')?.parse::<u32>().ok()? {
        9004 => 'Δ',
        9008 => 'Θ',
        9018 => 'Σ',
        9021 => 'Φ',
        9024 => 'Ω',
        // α to ω, in order, without the final sigma.
        number @ (9251..=9267 | 9270..=9275) => char::from_u32(0x3b1 + number - 9251)?,
        9268 => 'σ',
        9278 => 'φ',
        11001 => '+',
        11002 => '−',
        11003 => '×',
        11005 => '=',
        11006 => '±',
        11009 => '∞',
        11011 => '∼',
        11015 => '≈',
        11021 => '<',
        11022 => '>',
        11032 => '′',
        11034 => '°',
        11128 => '∂',
        11349 => '≤',
        11350 => '≥',
        _ => return None,
    })
}

fn resolved<'a>(document: &'a Document, object: &'a Object) -> Option<&'a Object> {
    document.dereference(object).ok().map(|(_, object)| object)
}

/// The font's descriptor without its program, for a font whose PDF names the standard
/// encoding it is written in. The name wins over what the program says, but `pdf-extract`
/// reads it the other way round.
fn without_program(document: &Document, font: &Dictionary) -> Option<Dictionary> {
    let subtype = font.get(b"Subtype").and_then(Object::as_name).ok();
    if !matches!(subtype, Some(b"Type1" | b"TrueType" | b"MMType1")) || font.has(b"ToUnicode") {
        return None;
    }
    let encoding = resolved(document, font.get(b"Encoding").ok()?)?;
    let base = encoding
        .as_dict()
        .and_then(|encoding| encoding.get(b"BaseEncoding"))
        .unwrap_or(encoding)
        .as_name()
        .ok()?;
    if !matches!(base, b"WinAnsiEncoding" | b"MacRomanEncoding") {
        return None;
    }
    let descriptor = resolved(document, font.get(b"FontDescriptor").ok()?)?;
    let mut descriptor = descriptor.as_dict().ok()?.clone();
    descriptor.remove(b"FontFile3")?;
    Some(descriptor)
}

/// The codes of a font whose glyphs are read wrongly, with what they show.
fn corrections(document: &Document, font: &Dictionary) -> Vec<(i64, char)> {
    // Only fonts with one byte to a character; a `Type0` font's codes mean something else.
    let subtype = font.get(b"Subtype").and_then(Object::as_name).ok();
    if !matches!(subtype, Some(b"Type1" | b"TrueType" | b"MMType1")) {
        return Vec::new();
    }
    let Some(name) = font.get(b"BaseFont").and_then(Object::as_name).ok() else {
        return Vec::new();
    };
    let name = String::from_utf8_lossy(name);
    // A subset is named `ABCDEF+Name`.
    let name = name.split_once('+').map_or(&*name, |(_, name)| name);
    let differences = font
        .get(b"Encoding")
        .ok()
        .and_then(|encoding| resolved(document, encoding))
        .and_then(|encoding| encoding.as_dict().ok())
        .and_then(|encoding| encoding.get(b"Differences").ok())
        .and_then(|differences| resolved(document, differences))
        .and_then(|differences| differences.as_array().ok());
    let mut code = 0;
    let mut found = Vec::new();
    let mut named = Vec::new();
    for item in differences.into_iter().flatten() {
        match item {
            Object::Integer(first) => code = *first,
            Object::Name(glyph) => {
                if let Some(shown) = shown(name, &String::from_utf8_lossy(glyph))
                    && (0..=255).contains(&code)
                {
                    found.push((code, shown));
                }
                named.push(code);
                code = code.saturating_add(1);
            }
            _ => {}
        }
    }
    if subtype == Some(b"TrueType") && name.starts_with("CM") {
        for code in 33..=196 {
            let Some(at) = pdf_glyphs::tex_position(code) else {
                continue;
            };
            let shown = if name.starts_with("CMEX") {
                extension(at)
            } else {
                pdf_glyphs::tex(name, at)
            };
            if let Some(shown) = shown {
                found.push((i64::from(code), shown));
            }
        }
    }
    // The extension font keeps a character at its own position when nothing names it.
    if is_extension(name) && (font.has(b"ToUnicode") || font.has(b"Encoding")) {
        // Position 32 is a bracket too, but code 32 is how a space is written.
        for at in 33..=126 {
            if !named.contains(&at)
                && let Some(shown) = u32::try_from(at).ok().and_then(extension)
            {
                found.push((at, shown));
            }
        }
    }
    // A font that names no glyph at a code still draws the one its table gives.
    if !is_extension(name) {
        for code in pdf_glyphs::codes(name) {
            let at = i64::from(code);
            if !named.contains(&at)
                && let Some(shown) = pdf_glyphs::lookup(name, code)
            {
                found.push((at, shown));
            }
        }
    }
    found
}

/// The font's character table with these entries after it, which makes them win.
fn corrected(document: &Document, font: &Dictionary, entries: &[(i64, char)]) -> Vec<u8> {
    let block: String = entries
        .chunks(100)
        .map(|chunk| {
            let lines: String = chunk
                .iter()
                .map(|(code, shown)| {
                    // UTF-16, as these tables are written.
                    let units: String = shown
                        .encode_utf16(&mut [0; 2])
                        .iter()
                        .map(|unit| format!("{unit:04x}"))
                        .collect();
                    format!("<{code:02x}> <{units}>\n")
                })
                .collect();
            format!("{} beginbfchar\n{lines}endbfchar\n", chunk.len())
        })
        .collect();
    let old = font
        .get(b"ToUnicode")
        .ok()
        .and_then(|table| resolved(document, table))
        .and_then(|table| table.as_stream().ok())
        .map(|table| {
            table
                .decompressed_content()
                .unwrap_or_else(|_| table.content.clone())
        })
        .map(|table| String::from_utf8_lossy(&table).into_owned());
    match old.as_deref().and_then(|old| old.split_once("endcmap")) {
        Some((before, after)) => format!("{before}{block}endcmap{after}"),
        None => format!(
            "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
             1 begincodespacerange\n<00> <ff>\nendcodespacerange\n{block}endcmap\nend\nend\n"
        ),
    }
    .into_bytes()
}

/// Whether the font carries a `Type1` program, which names its own codes.
fn has_program(document: &Document, font: &Dictionary) -> bool {
    font.get(b"FontDescriptor")
        .ok()
        .and_then(|descriptor| resolved(document, descriptor))
        .and_then(|descriptor| descriptor.as_dict().ok())
        .is_some_and(|descriptor| descriptor.has(b"FontFile"))
}

/// The content with no space where one stands for a hyphenation point that was not used,
/// which the typesetter marks as a soft hyphen. It would split the word it stands in.
fn without_unused_hyphens(content: &[u8]) -> Option<Vec<u8>> {
    const MARK: &[u8] = b"/ActualText<FEFF00AD>";
    let spaces: Vec<usize> = content
        .windows(MARK.len())
        .enumerate()
        .filter(|(_, window)| *window == MARK)
        .filter_map(|(at, _)| {
            let from = at + MARK.len();
            let near = content.get(from..content.len().min(from + 16))?;
            let shown = near.windows(3).position(|window| window == b"( )")?;
            Some(from + shown + 1)
        })
        .collect();
    let mut kept = content.to_vec();
    for &at in spaces.iter().rev() {
        kept.remove(at);
    }
    (!spaces.is_empty()).then_some(kept)
}

/// Keeps one copy of each list of letter widths. Some files repeat every font on every page,
/// and the lists then take most of a gigabyte.
fn share_widths(document: &mut Document) {
    let mut lists: HashMap<Vec<u32>, ObjectId> = HashMap::new();
    let mut shared = Vec::new();
    for object in document.objects.values_mut() {
        let Ok(font) = object.as_dict_mut() else {
            continue;
        };
        if !font.has_type(b"Font") {
            continue;
        }
        let Ok(Object::Array(widths)) = font.get(b"Widths") else {
            continue;
        };
        let Ok(key) = widths
            .iter()
            .map(|width| width.as_float().map(f32::to_bits))
            .collect::<Result<Vec<_>, _>>()
        else {
            continue;
        };
        let id = *lists.entry(key).or_insert_with(|| {
            document.max_id += 1;
            shared.push(((document.max_id, 0), Object::Array(widths.clone())));
            (document.max_id, 0)
        });
        font.set("Widths", Object::Reference(id));
    }
    document.objects.extend(shared);
}

/// Gives each mislabelled math font a character table that matches its glyphs.
pub(crate) fn repair(document: &mut Document) {
    share_widths(document);
    let mut contents: Vec<ObjectId> = document
        .get_pages()
        .into_values()
        .flat_map(|page| document.get_page_contents(page))
        .collect();
    contents.extend(document.objects.iter().filter_map(|(id, object)| {
        let stream = object.as_stream().ok()?;
        let kind = stream.dict.get(b"Subtype").and_then(Object::as_name).ok()?;
        (kind == b"Form").then_some(*id)
    }));
    for id in contents {
        let Ok(Object::Stream(stream)) = document.get_object_mut(id) else {
            continue;
        };
        let Ok(mut content) = stream.decompressed_content() else {
            continue;
        };
        let painted = pdf_paths::repair(&mut content);
        let joined = without_unused_hyphens(&content);
        if painted || joined.is_some() {
            stream.set_plain_content(joined.unwrap_or(content));
        }
    }
    // Found before any table is added: a font that declares its encoding has none.
    let declared: Vec<(ObjectId, Dictionary)> = document
        .objects
        .iter()
        .filter_map(|(id, object)| {
            let font = object.as_dict().ok().filter(|d| d.has_type(b"Font"))?;
            Some((*id, without_program(document, font)?))
        })
        .collect();
    let fixes: Vec<(ObjectId, Vec<u8>)> = document
        .objects
        .iter()
        .filter_map(|(id, object)| {
            let font = object.as_dict().ok().filter(|d| d.has_type(b"Font"))?;
            let entries = corrections(document, font);
            (!entries.is_empty()).then(|| (*id, corrected(document, font, &entries)))
        })
        .collect();
    for (id, descriptor) in declared {
        if let Ok(font) = document.get_object_mut(id).and_then(Object::as_dict_mut) {
            // A copy of its own: another font may share the descriptor and need the program.
            font.set("FontDescriptor", Object::Dictionary(descriptor));
        }
    }
    for (id, table) in fixes {
        let table = document.add_object(Stream::new(Dictionary::new(), table));
        // `pdf-extract` panics on a code a table does not list unless the font has an
        // encoding to fall back on. A font program brings its own.
        let unaided = document
            .get_object(id)
            .and_then(Object::as_dict)
            .is_ok_and(|font| !font.has(b"Encoding") && !has_program(document, font));
        if let Ok(font) = document.get_object_mut(id).and_then(Object::as_dict_mut) {
            font.set("ToUnicode", table);
            if unaided {
                font.set("Encoding", Object::Name(b"WinAnsiEncoding".to_vec()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_declared_encoding_wins_over_the_fonts_own() {
        let mut document = Document::new();
        let program = document.add_object(Stream::new(Dictionary::new(), Vec::new()));
        let descriptor = document.add_object(Dictionary::from_iter([(
            "FontFile3",
            Object::Reference(program),
        )]));
        let [declared, silent] = [Some("MacRomanEncoding"), None].map(|encoding| {
            let mut font = Dictionary::from_iter([
                ("Type", Object::Name(b"Font".to_vec())),
                ("Subtype", Object::Name(b"Type1".to_vec())),
                ("BaseFont", Object::Name(b"ABCDEF+Plain".to_vec())),
                ("FontDescriptor", Object::Reference(descriptor)),
            ]);
            if let Some(encoding) = encoding {
                font.set("Encoding", Object::Name(encoding.as_bytes().to_vec()));
            }
            document.add_object(font)
        });
        repair(&mut document);
        let program_of = |font: ObjectId| {
            let font = document.get_object(font).and_then(Object::as_dict).unwrap();
            let descriptor = resolved(&document, font.get(b"FontDescriptor").unwrap());
            descriptor.unwrap().as_dict().unwrap().has(b"FontFile3")
        };
        assert!(!program_of(declared));
        assert!(program_of(silent));
    }

    #[test]
    fn a_font_with_two_byte_codes_is_left_alone() {
        let mut font = Dictionary::new();
        font.set("BaseFont", Object::Name(b"ABCDEF+AdvP4C4E74".to_vec()));
        font.set("Encoding", Object::Name(b"Identity-H".to_vec()));
        let document = Document::new();
        font.set("Subtype", Object::Name(b"Type1".to_vec()));
        assert!(!corrections(&document, &font).is_empty());
        font.set("Subtype", Object::Name(b"Type0".to_vec()));
        assert!(corrections(&document, &font).is_empty());
    }
}
