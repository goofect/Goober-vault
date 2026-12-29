//! Domain layer: what the Elsevier symbol, Greek, script and Cyrillic fonts draw. They
//! label their glyphs as ordinary letters, so `θ` reads as `q` and `→` as `/`. Each table
//! was read off the glyphs themselves, by font name and character code.

/// The font names' beginnings, the codes, and what each code shows, in the same order.
type Table = (&'static [&'static str], &'static str, &'static str);

/// Looked through in order, so a font's own table comes before its family's.
const TABLES: &[Table] = &[
    // Small capitals whose own map gives some letters in capitals and some not.
    (
        &[
            "Sabon-Roman-SC700",
            "Sabon-Bold-SC700",
            "Sabon-Italic-SC700",
        ],
        "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
        "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
    ),
    // Greek, in the layout of the Symbol font: italic, upright and bold.
    (
        &[
            "AdvPS4721B4",
            "AdvPS3F4C13",
            "AdvP3F4C13",
            "AdvPS3ECA66",
            "AdvPS4BD310",
        ],
        "abcdefghijklmnpqrsuvwxyz2346DFGJLPQSUVY",
        "αβχδϵϕγηιψκλμνπθρσω∂ϑξυζςεφϖΔΦΓΨΛΠΘΣΩ∇Υ",
    ),
    // Arrows and relations.
    (&["AdvPS40C6FB"], "rtw\u{ab}%)/01 45Y[", "|⊥⊢⋮⇄←→⇒↦ ↔⇔↓↑"),
    (&["AdvPS4731B1"], "fiy(3N[_a", "∝⋔∖≲≺∞≫≻≿"),
    (&["AdvPS3FDD77"], "hswyz+,./134;I[", "≡≠∼≅≈∘•…⋯⋱⊂⊆∉⊃="),
    (&["AdvPS44A44B"], "de$5DL[", "—–·⊗+−ℓ"),
    (&["AdvPS480274"], "dn,BCVc", "∃∨□○●€∀"),
    (&["AdvPS48A90D"], "!OUWXY", "∫√∐∪∩∧"),
    // Single signs, script and double-struck letters.
    (&["AdvPSSym"], "\u{fe}", "∈"),
    (&["AdvPSMP1"], "es+", "ετ∑"),
    (&["AdvPSMP4"], "[", ">"),
    (
        &["AdvMathPi1"],
        "DGVabd$ghjklmnrstuz",
        "ΔΓΩαβδ≥γηξκλμνρστθζ",
    ),
    (&["AdvMathPi4"], "Vb", "Ωβ"),
    (&["AdvMathPi6"], "q", "☆"),
    (&["AdvPS586B"], "59`\u{91}16320", "=′∞∞+±×−″"),
    (&["AdvPS3D56D5"], "u", "θ"),
    (&["AdvMPI4IT"], "dgvabD", "δγωαβΔ"),
    (&["AdvP10145F"], "16", "+±"),
    (&["AdvP80675"], "]", "∂"),
    (&["AdvP6658"], "\u{dd}", "→"),
    (&["AdvPi1"], "egklmstwz{.CDFOSab", "εγκλμστχζ†●ΨΔΦΩΣαβ"),
    (
        &["AdvPi2"],
        "defgklmnoprstuyzDabc*",
        "δεϕγκλμνωπρστυθζΔαβψ○",
    ),
    (&["AdvTpi"], "59", "=′"),
    (&["SymbolMT"], "\u{c4}", "⊗"),
    (&["MathematicalPi1"], "389", "×°′"),
    // The Symbol font's own layout, in copies named after their style.
    (
        &["Symbol-Italic", "SymbolItalic", "SymbolBold"],
        "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ-",
        "αβχδεφγηιϕκλμνοπθρστυϖωξψζΑΒΧΔΕΦΓΗΙϑΚΛΜΝΟΠΘΡΣΤΥςΩΞΨΖ−",
    ),
    (&["AdvPSMPE7"], "&", "‰"),
    (&["AdvPSMFB"], "M", "𝔐"),
    (&["AdvPSA49F", "AdvP101461"], "PRSTZ", "ℙℝ𝕊𝕋ℤ"),
    (&["AdvPSUnvNCp", "AdvP80516"], "B", "∅"),
    (&["AdvMathPi2"], "4", "𝒬"),
    (&["AdvPS4C0356"], "EF", "⟦⟧"),
    (&["AdvPS6658"], "l", "●"),
    (&["AdvPS800D"], "\u{81}", "•"),
    (&["AdvPS8C46"], "\u{f6}\u{fa}", "ˆ˙"),
    (&["AdvPS3EA34C"], "c", "·"),
    (&["AdvPS3F64A9"], "s-C", "ŋħđ"),
    // Cyrillic, typed in the order of the Latin alphabet; upright and italic.
    (
        &["AdvPA1B"],
        "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ9:>",
        "абвгдеёжзийклмнопрстуфхцчшАБВГДЕЁЖЗИЙКЛМНОПРСТУФХЦЧШыья",
    ),
    // TeX's fonts again, where they are not at TeX's own positions.
    (&["AdvP4C4E74"], "\u{8a}\u{bd}\u{d0}", "±[⇌"),
    (&["AdvP4C4E51"], "\u{91}", "ℓ"),
    // TeX's text accents, drawn before their letter.
    (
        &["AdvP4C4E59"],
        "^~_\u{80}}",
        "\u{eff6}\u{eff5}\u{eff7}\u{eff8}″",
    ),
    // Every copy of these fonts writes these four the same way.
    (&["AdvP4C4E"], "\u{bc}\u{de}\u{f0}\u{fe}", "=)(+"),
];

/// What the named font shows for a code, if it is not what the PDF says.
pub(crate) fn lookup(font: &str, code: u32) -> Option<char> {
    let listed = TABLES
        .iter()
        .filter(|(names, _, _)| names.iter().any(|name| font.starts_with(name)))
        .find_map(|(_, codes, shown)| {
            let at = codes.chars().position(|c| u32::from(c) == code)?;
            shown.chars().nth(at)
        });
    listed.or_else(|| tex(tex_layout(font)?, code))
}

/// The TeX font whose positions an Elsevier font keeps.
fn tex_layout(font: &str) -> Option<&'static str> {
    const COPIES: [(&str, &str); 3] = [
        ("AdvP4C4E74", "CMSY"),
        ("AdvP4C4E51", "CMMI"),
        ("AdvP4C4E59", "CMR"),
    ];
    COPIES
        .iter()
        .find(|(copy, _)| font.starts_with(copy))
        .map(|(_, tex)| *tex)
}

/// Every code the named font has an answer for.
pub(crate) fn codes(font: &str) -> impl Iterator<Item = u32> {
    // Code 32 stays a space unless the font names a glyph there.
    (0..=255).filter(move |&code| code != 32 && lookup(font, code).is_some())
}

/// TeX's math italic, symbol and roman fonts, in the order of their own positions.
const MATH_ITALIC: &str = "ΓΔΘΛΞΠΣΥΦΨΩαβγδϵζηθικλμνξπρστυϕχψωεϑϖϱςφ↼↽⇀⇁↩↪▹◃0123456789.,</>⋆∂\
     ABCDEFGHIJKLMNOPQRSTUVWXYZ♭♮♯⌣⌢ℓabcdefghijklmnopqrstuvwxyzıȷ℘\u{effa}⁀";
const SYMBOLS: &str = "−·×∗÷⋄±∓⊕⊖⊗⊘⊙○∘•≍≡⊆⊇≤≥⪯⪰∼≈⊂⊃≪≫≺≻←→↑↓↔↗↘≃⇐⇒⇑⇓⇔↖↙∝′∞∈∋△▽\u{eff9}↦∀∃¬∅ℜℑ⊤⊥ℵ\
     𝒜ℬ𝒞𝒟ℰℱ𝒢ℋℐ𝒥𝒦ℒℳ𝒩𝒪𝒫𝒬ℛ𝒮𝒯𝒰𝒱𝒲𝒳𝒴𝒵∪∩⊎∧∨⊢⊣⌊⌋⌈⌉{}⟨⟩|‖↕⇕\\≀√⨿∇∫⊔⊓⊑⊒§†‡¶♣♢♡♠";
/// Only the positions that are not where an ordinary font keeps the same character.
const ROMAN: &str = "ΓΔΘΛΞΠΣΥΦΨΩ\u{fb00}\u{fb01}\u{fb02}\u{fb03}\u{fb04}ıȷ\
     \u{eff4}\u{eff0}\u{eff1}\u{eff2}\u{eff3}˚¸ßæœøÆŒØ";

/// The TeX position behind a code of a TrueType copy of a TeX font, which keeps the
/// positions up to 32 higher up, out of the way of the control codes.
pub(crate) fn tex_position(code: u32) -> Option<u32> {
    match code {
        33..=126 => Some(code),
        161..=170 => Some(code - 161),
        173..=195 => Some(code - 163),
        196 => Some(127),
        _ => None,
    }
}

/// What a TeX font shows at one of its positions.
pub(crate) fn tex(font: &str, position: u32) -> Option<char> {
    const FAMILIES: &[(&[&str], &str)] = &[
        (&["CMMI"], MATH_ITALIC),
        (&["CMSY", "CMBSY"], SYMBOLS),
        (&["CMR", "CMBX", "CMTI", "CMSL", "CMSS", "CMCSC"], ROMAN),
    ];
    FAMILIES
        .iter()
        .find(|(names, _)| names.iter().any(|name| font.starts_with(name)))
        .and_then(|(_, table)| table.chars().nth(position as usize))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf_text::{ACUTE, BREVE, CARON, DIAERESIS, DOT, GRAVE, HAT, MACRON, TILDE};

    #[test]
    fn every_table_pairs_each_code_with_one_character() {
        for (names, codes, shown) in TABLES {
            assert_eq!(codes.chars().count(), shown.chars().count(), "{names:?}");
        }
        let accents = [
            ACUTE, CARON, BREVE, MACRON, GRAVE, HAT, TILDE, DOT, DIAERESIS,
        ];
        for (code, accent) in [(19, ACUTE), (94, HAT), (126, TILDE), (95, DOT)] {
            assert_eq!(lookup("AdvP4C4E59", code), Some(accent));
            assert!(accents.contains(&accent));
        }
        // Small capitals read as the capitals printed; this font's map mixes both cases.
        for letter in ['E', 'I', 'N'] {
            assert_eq!(lookup("Sabon-Bold-SC700", letter.into()), Some(letter));
        }
        assert_eq!(lookup("Sabon-Bold", 'I'.into()), None);
    }
}
