//! Marked style-maker blocks in the free-form CSS file (docs/free-form-css.md section 6, W2c.6).
//!
//! The file is ordinary CSS. A block is a pair of comment lines around one rule:
//!
//! ```css
//! /* style-maker:begin tabs */
//! [data-part="tab"] {
//!   padding-block: 2px;
//! }
//! /* style-maker:end tabs */
//! ```
//!
//! [`read_blocks`] lists the blocks of a file. A block that meets the block rules is
//! `Recognized` and carries a [`StyleBlockModel`]; any other block is `Custom` and is never
//! rewritten. [`write_block`] replaces or appends one block and leaves every other byte of the
//! file as it was, including line endings and a leading byte order mark.

use std::collections::HashSet;

use cssparser::{BasicParseErrorKind, ParseError, ParseErrorKind, Parser, Token};

/// The properties the style maker's controls can write. The ones after `display` are
/// the app's own: how big text is, how wide a note's text runs, how tall its lines are, and its
/// headings and graphics.
pub const MAKER_PROPERTIES: [&str; 31] = [
    "color",
    "background-color",
    "font-family",
    "font-size",
    "font-weight",
    "padding",
    "padding-block",
    "padding-inline",
    "margin",
    "margin-block",
    "margin-inline",
    "gap",
    "border-width",
    "border-style",
    "border-color",
    "border-radius",
    "opacity",
    "display",
    "--text-size",
    "--measure",
    "--editor-line-height",
    "--editor-h1-line-height",
    "--editor-h2-line-height",
    "--editor-h3-line-height",
    "--editor-h4-line-height",
    "--editor-h5-line-height",
    "--editor-h6-line-height",
    "--font-heading",
    "--ornament",
    "--graphic-burst",
    "--graphic-curl",
];

/// Values of `data-part` the hook contract publishes (section 18).
const HOOK_PARTS: [&str; 11] = [
    "workbench",
    "titlebar",
    "sidebar",
    "dock",
    "space",
    "pane",
    "tab",
    "statusbar",
    "palette",
    "editor",
    "menu",
];

/// Values of `data-panel-kind`: the closed panel kinds (D31).
pub(crate) const HOOK_PANEL_KINDS: [&str; 21] = [
    "editor",
    "file_tree",
    "record",
    "list",
    "table",
    "board",
    "tree",
    "diagnostics",
    "canvas",
    "search",
    "tags",
    "outline",
    "links",
    "relations",
    "trash",
    "buttons",
    "heading",
    "text",
    "picture",
    "line",
    "ornament",
];

/// Parts whose visibility is protected (section 13), so the maker never hides them.
const PROTECTED_PARTS: [&str; 2] = ["workbench", "palette"];

const PSEUDO_CLASSES: [&str; 3] = ["hover", "focus-visible", "disabled"];

const MAX_ID_LEN: usize = 48;

/// One declaration of a recognized block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleDeclaration {
    pub property: String,
    pub value: String,
}

/// What the style maker reads from, and writes to, one recognized block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleBlockModel {
    /// Complex selectors, each in its canonical spelling, for example
    /// `[data-panel-kind="diagnostics"] [data-part="pane"]`.
    pub selectors: Vec<String>,
    pub declarations: Vec<StyleDeclaration>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockStatus {
    /// Follows the block rules. The maker reads it and writes it back.
    Recognized(StyleBlockModel),
    /// Any other block. It is listed read-only and never rewritten. `reason` is plain words.
    Custom { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MakerBlock {
    pub id: String,
    /// 1-based lines of the `begin` and `end` markers.
    pub begin_line: usize,
    pub end_line: usize,
    /// Byte range of both marker lines and everything between, including the final line break.
    pub start: usize,
    pub end: usize,
    /// Byte range of the text between the two marker lines.
    pub body_start: usize,
    pub body_end: usize,
    pub status: BlockStatus,
}

/// A problem found in the marked blocks, with the `css.*` code of docs/free-form-css.md section 20.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MakerDiagnostic {
    /// `css.maker_unbalanced` (error) or `css.maker_duplicate` (warning).
    pub code: &'static str,
    pub message: String,
    /// 1-based line of the marker.
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MakerBlocks {
    pub blocks: Vec<MakerBlock>,
    pub diagnostics: Vec<MakerDiagnostic>,
}

impl MakerBlocks {
    /// A marker without a partner blocks every write until the user fixes the file.
    pub fn unbalanced_line(&self) -> Option<usize> {
        self.diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == "css.maker_unbalanced")
            .map(|diagnostic| diagnostic.line)
    }

    pub fn block(&self, id: &str) -> Option<&MakerBlock> {
        self.blocks.iter().find(|block| block.id == id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MakerWriteError {
    /// A `begin` or `end` marker has no partner (`css.maker_unbalanced`). Nothing was written.
    Unbalanced { line: usize },
    /// The block id or model does not follow the block rules.
    Invalid(String),
    /// The block exists but is custom CSS, so the maker leaves it alone.
    NotRecognized { reason: String },
}

impl std::fmt::Display for MakerWriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unbalanced { line } => write!(
                f,
                "A style maker marker near line {line} has no partner. Fix the file before the style maker writes to it."
            ),
            Self::Invalid(message) => f.write_str(message),
            Self::NotRecognized { reason } => {
                write!(
                    f,
                    "This block is custom CSS, so the style maker leaves it alone: {reason}."
                )
            }
        }
    }
}

impl std::error::Error for MakerWriteError {}

/// Whether `id` follows `^[a-z][a-z0-9-]{0,47}$`.
pub fn valid_block_id(id: &str) -> bool {
    let mut bytes = id.bytes();
    matches!(bytes.next(), Some(first) if first.is_ascii_lowercase())
        && id.len() <= MAX_ID_LEN
        && bytes.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn diagnostic(code: &'static str, message: String, line: usize) -> MakerDiagnostic {
    MakerDiagnostic {
        code,
        message,
        line,
    }
}

// ---------------------------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------------------------

struct Marker {
    begin: bool,
    id: String,
    line: usize,
    line_start: usize,
    next_line_start: usize,
}

fn marker_text(inner: &str) -> Option<(bool, &str)> {
    let text = inner.trim();
    let (begin, rest) = match text.strip_prefix("style-maker:begin") {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix("style-maker:end")?),
    };
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let id = rest.trim();
    (!id.is_empty() && !id.contains(char::is_whitespace)).then_some((begin, id))
}

/// Marker comments that sit alone on their line and at the top level of the stylesheet, so a
/// marker inside a rule, another comment, or a string is never mistaken for one.
fn scan_markers(source: &str, offset: usize) -> Vec<Marker> {
    let text = &source[offset..];
    let mut parser = Parser::new(text);
    let mut markers = Vec::new();
    loop {
        let comment = match parser.next_including_whitespace_and_comments() {
            Ok(Token::Comment(inner)) => Some((*inner).to_owned()),
            Ok(_) => None,
            Err(_) => break,
        };
        let Some(inner) = comment else { continue };
        // The parser skips a pending block before it reads the next token, so a position taken
        // before the call can be stale. Work back from the end of the comment instead.
        let end = parser.position().byte_index() + offset;
        let closed = source[..end].ends_with("*/") && source[..end].len() >= inner.len() + 4;
        let start = end - inner.len() - if closed { 4 } else { 2 };
        let Some((begin, id)) = marker_text(&inner) else {
            continue;
        };
        let line_start = source[..start].rfind('\n').map_or(0, |index| index + 1);
        let line_end = source[end..]
            .find('\n')
            .map_or(source.len(), |index| end + index);
        if !source[line_start..start].trim().is_empty() || !source[end..line_end].trim().is_empty()
        {
            continue;
        }
        markers.push(Marker {
            begin,
            id: id.to_owned(),
            line: source[..start].matches('\n').count() + 1,
            line_start,
            next_line_start: (line_end + 1).min(source.len()),
        });
    }
    markers
}

/// Lists the style-maker blocks of a stylesheet.
pub fn read_blocks(source: &str) -> MakerBlocks {
    let offset = if source.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    };
    let markers = scan_markers(source, offset);
    let mut diagnostics = Vec::new();
    let mut paired = Vec::<(&Marker, &Marker)>::new();
    let mut open: Option<&Marker> = None;
    let unbalanced = |marker: &Marker, what: &str| {
        diagnostic(
            "css.maker_unbalanced",
            format!(
                "The style maker marker for \"{}\" on line {} has no matching {what}.",
                marker.id, marker.line
            ),
            marker.line,
        )
    };
    for marker in &markers {
        if marker.begin {
            if let Some(previous) = open.replace(marker) {
                diagnostics.push(unbalanced(previous, "end marker"));
            }
        } else if open.is_some_and(|begin| begin.id == marker.id) {
            paired.push((open.take().expect("checked above"), marker));
        } else {
            diagnostics.push(unbalanced(marker, "begin marker"));
        }
    }
    if let Some(marker) = open {
        diagnostics.push(unbalanced(marker, "end marker"));
    }

    let mut seen = HashSet::new();
    let mut blocks = Vec::new();
    for (begin, end) in paired {
        let body_start = begin.next_line_start;
        let body_end = end.line_start.max(body_start);
        let status = if !seen.insert(begin.id.clone()) {
            diagnostics.push(diagnostic(
                "css.maker_duplicate",
                format!(
                    "The style maker block id \"{}\" on line {} repeats an earlier block, so it is treated as custom CSS.",
                    begin.id, begin.line
                ),
                begin.line,
            ));
            BlockStatus::Custom {
                reason: "its id repeats an earlier block".to_owned(),
            }
        } else if !valid_block_id(&begin.id) {
            BlockStatus::Custom {
                reason: "its id is not a lowercase name of up to 48 letters, digits, and hyphens"
                    .to_owned(),
            }
        } else {
            match recognize(&source[body_start..body_end]) {
                Ok(model) => BlockStatus::Recognized(model),
                Err(reason) => BlockStatus::Custom { reason },
            }
        };
        blocks.push(MakerBlock {
            id: begin.id.clone(),
            begin_line: begin.line,
            end_line: end.line,
            start: begin.line_start,
            end: end.next_line_start,
            body_start,
            body_end,
            status,
        });
    }
    diagnostics.sort_by_key(|diagnostic| diagnostic.line);
    MakerBlocks {
        blocks,
        diagnostics,
    }
}

fn custom_error(message: String) -> ParseError<String> {
    ParseError {
        kind: ParseErrorKind::Custom(message),
    }
}

fn nested_error<T>(error: ParseError<T>) -> String {
    match error.kind {
        ParseErrorKind::Basic(BasicParseErrorKind::EndOfInput) => "ends unexpectedly".to_owned(),
        _ => "does not parse as one rule".to_owned(),
    }
}

/// Reads the text between two markers as exactly one rule with allowed selectors and properties.
fn recognize(body: &str) -> Result<StyleBlockModel, String> {
    if body.trim().is_empty() {
        return Err("it holds no rule".to_owned());
    }
    let mut parser = Parser::new(body);
    let prelude_from = parser.position();
    let mut prelude_to = None;
    loop {
        match parser.next_including_whitespace_and_comments() {
            Ok(Token::CurlyBracketBlock) => {
                prelude_to = Some(parser.position());
                break;
            }
            Ok(Token::Comment(_)) => return Err("it holds a comment".to_owned()),
            Ok(Token::Semicolon | Token::CloseCurlyBracket) => {
                return Err("it holds more than one rule or stray text".to_owned());
            }
            Ok(Token::AtKeyword(_)) => return Err("it holds an at-rule".to_owned()),
            Ok(_) => {}
            Err(_) => break,
        }
    }
    let Some(prelude_to) = prelude_to else {
        return Err("it holds no rule".to_owned());
    };
    let prelude = parser
        .slice(prelude_from..prelude_to)
        .trim_end_matches('{')
        .trim()
        .to_owned();
    let declarations = parser
        .parse_nested_block(
            |block| -> Result<Result<Vec<StyleDeclaration>, String>, ParseError<()>> {
                Ok(parse_declarations(block))
            },
        )
        .map_err(nested_error)?;
    let declarations = declarations?;
    // Whatever follows the closing brace must be blank.
    loop {
        match parser.next_including_whitespace() {
            Ok(Token::WhiteSpace(_)) => {}
            Ok(Token::Comment(_)) => return Err("it holds a comment".to_owned()),
            Ok(_) => return Err("it holds more than one rule".to_owned()),
            Err(_) => break,
        }
    }
    let selectors = parse_selector_list(&prelude)?;
    if declarations.is_empty() {
        return Err("its rule has no declarations".to_owned());
    }
    let mut properties = HashSet::new();
    for declaration in &declarations {
        if !properties.insert(declaration.property.as_str()) {
            return Err(format!("it sets {} more than once", declaration.property));
        }
        validate_declaration(&declaration.property, &declaration.value)?;
    }
    check_protected(&selectors, &declarations)?;
    Ok(StyleBlockModel {
        selectors,
        declarations,
    })
}

fn parse_declarations(parser: &mut Parser<'_>) -> Result<Vec<StyleDeclaration>, String> {
    let mut declarations = Vec::new();
    loop {
        let property = loop {
            match parser.next_including_whitespace_and_comments() {
                Ok(Token::WhiteSpace(_)) => {}
                Ok(Token::Comment(_)) => return Err("it holds a comment".to_owned()),
                Ok(Token::Ident(name)) => break name.to_string(),
                Ok(Token::Semicolon) => return Err("it holds an empty declaration".to_owned()),
                Ok(_) => return Err("it holds something other than declarations".to_owned()),
                Err(_) => return Ok(declarations),
            }
        };
        match parser.next() {
            Ok(Token::Colon) => {}
            _ => return Err(format!("{property} has no value")),
        }
        let value_start = parser.position();
        let mut value_end = None;
        loop {
            match parser.next_including_whitespace_and_comments() {
                Ok(Token::Semicolon) => {
                    value_end = Some(parser.position());
                    break;
                }
                Ok(Token::Comment(_)) => return Err("it holds a comment".to_owned()),
                Ok(Token::CurlyBracketBlock | Token::CloseCurlyBracket) => {
                    return Err("it holds a nested rule".to_owned());
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        let value = match value_end {
            Some(end) => parser.slice(value_start..end).trim_end_matches(';'),
            None => parser.slice_from(value_start),
        }
        .trim()
        .to_owned();
        declarations.push(StyleDeclaration { property, value });
        if value_end.is_none() {
            return Ok(declarations);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Selectors
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
struct Compound {
    parts: Vec<String>,
    attributes: Vec<&'static str>,
    pseudo: Option<String>,
    targets: Vec<String>,
}

fn unbuildable() -> String {
    "its selector uses something the style maker cannot build".to_owned()
}

fn parse_attribute(parser: &mut Parser<'_>) -> Result<(&'static str, String, String), String> {
    let name = match parser.next() {
        Ok(Token::Ident(name)) => name.to_ascii_lowercase(),
        _ => return Err(unbuildable()),
    };
    let (attribute, operator): (&'static str, &str) = match name.as_str() {
        "data-part" => ("data-part", "="),
        "data-panel-kind" => ("data-panel-kind", "="),
        "data-style" => ("data-style", "~="),
        "data-look" => ("data-look", "~="),
        _ => return Err(unbuildable()),
    };
    match (parser.next(), operator) {
        (Ok(Token::Delim('=')), "=") | (Ok(Token::IncludeMatch), "~=") => {}
        _ => return Err(unbuildable()),
    }
    let value = match parser.next() {
        Ok(Token::QuotedString(value) | Token::Ident(value)) => value.to_string(),
        _ => return Err(unbuildable()),
    };
    if parser.next().is_ok() {
        return Err(unbuildable());
    }
    let known = match attribute {
        "data-part" => HOOK_PARTS.contains(&value.as_str()),
        "data-panel-kind" => HOOK_PANEL_KINDS.contains(&value.as_str()),
        _ => valid_style_tag(&value),
    };
    if !known {
        return Err(format!("{attribute} is never \"{value}\""));
    }
    Ok((attribute, operator.to_owned(), value))
}

pub(crate) fn valid_style_tag(tag: &str) -> bool {
    let mut bytes = tag.bytes();
    matches!(bytes.next(), Some(first) if first.is_ascii_lowercase())
        && tag.len() <= 32
        && bytes.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// Parses a comma list of complex selectors built from the hook attributes, returning each in
/// its canonical spelling. At most one descendant combinator joins two compounds, and each
/// compound carries at most one of `:hover`, `:focus-visible`, `:disabled`.
pub fn parse_selector_list(text: &str) -> Result<Vec<String>, String> {
    let mut parser = Parser::new(text);
    let mut selectors = Vec::new();
    let mut compounds: Vec<Compound> = Vec::new();
    let mut current = Compound::default();
    let finish_selector =
        |compounds: &mut Vec<Compound>, current: &mut Compound| -> Result<String, String> {
            if !current.parts.is_empty() {
                compounds.push(std::mem::take(current));
            }
            if compounds.is_empty() {
                return Err("its selector list has an empty selector".to_owned());
            }
            if compounds.len() > 2 {
                return Err("its selector uses more than one descendant combinator".to_owned());
            }
            let text = compounds
                .drain(..)
                .map(|compound| compound.parts.concat())
                .collect::<Vec<_>>()
                .join(" ");
            Ok(text)
        };
    let mut last_targets: Vec<Vec<String>> = Vec::new();
    loop {
        match parser.next_including_whitespace_and_comments() {
            Ok(Token::WhiteSpace(_)) => {
                if !current.parts.is_empty() {
                    compounds.push(std::mem::take(&mut current));
                }
            }
            Ok(Token::SquareBracketBlock) => {
                if current.pseudo.is_some() {
                    return Err(unbuildable());
                }
                let (attribute, operator, value) = parser
                    .parse_nested_block(|block| -> Result<_, ParseError<String>> {
                        parse_attribute(block).map_err(custom_error)
                    })
                    .map_err(|error| match error.kind {
                        ParseErrorKind::Custom(message) => message,
                        _ => unbuildable(),
                    })?;
                // Only the tag lists can be asked for twice in one compound.
                if !matches!(attribute, "data-style" | "data-look")
                    && current.attributes.contains(&attribute)
                {
                    return Err(unbuildable());
                }
                current.attributes.push(attribute);
                current
                    .parts
                    .push(format!("[{attribute}{operator}\"{value}\"]"));
                current.targets.push(format!("{attribute}:{value}"));
            }
            Ok(Token::Colon) => {
                if current.parts.is_empty() || current.pseudo.is_some() {
                    return Err(unbuildable());
                }
                match parser.next_including_whitespace() {
                    Ok(Token::Ident(name))
                        if PSEUDO_CLASSES.contains(&name.to_ascii_lowercase().as_str()) =>
                    {
                        let name = name.to_ascii_lowercase();
                        current.parts.push(format!(":{name}"));
                        current.pseudo = Some(name);
                    }
                    _ => return Err(unbuildable()),
                }
            }
            Ok(Token::Comma) => {
                if !current.parts.is_empty() {
                    compounds.push(std::mem::take(&mut current));
                }
                last_targets.push(
                    compounds
                        .last()
                        .map(|c| c.targets.clone())
                        .unwrap_or_default(),
                );
                selectors.push(finish_selector(&mut compounds, &mut current)?);
            }
            Ok(_) => return Err(unbuildable()),
            Err(_) => break,
        }
    }
    if !current.parts.is_empty() {
        compounds.push(std::mem::take(&mut current));
    }
    last_targets.push(
        compounds
            .last()
            .map(|c| c.targets.clone())
            .unwrap_or_default(),
    );
    selectors.push(finish_selector(&mut compounds, &mut current)?);
    Ok(selectors)
}

/// The compounds a selector styles are its last ones; used to refuse hiding a protected part.
fn styles_protected_part(selector: &str) -> bool {
    let last = selector.rsplit(' ').next().unwrap_or(selector);
    PROTECTED_PARTS
        .iter()
        .any(|part| last.contains(&format!("[data-part=\"{part}\"]")))
}

fn check_protected(selectors: &[String], declarations: &[StyleDeclaration]) -> Result<(), String> {
    let hides = declarations.iter().any(|declaration| {
        declaration.property == "display" && declaration.value.eq_ignore_ascii_case("none")
    });
    if hides
        && selectors
            .iter()
            .any(|selector| styles_protected_part(selector))
    {
        return Err(
            "it hides the workbench or the command palette, which stay visible so the app can always be reached"
                .to_owned(),
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Values
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Part {
    Number(f64),
    Dimension(f64, String),
    Percent(f64),
    Ident(String),
    Hash(String),
    Text,
    Function(String),
    Comma,
}

const LENGTH_UNITS: [&str; 24] = [
    "px", "em", "rem", "ex", "ch", "cap", "ic", "lh", "rlh", "vw", "vh", "vmin", "vmax", "vi",
    "vb", "cm", "mm", "q", "in", "pt", "pc", "cqw", "cqh", "cqi",
];

const MATH_FUNCTIONS: [&str; 4] = ["calc", "min", "max", "clamp"];
const COLOR_FUNCTIONS: [&str; 13] = [
    "rgb",
    "rgba",
    "hsl",
    "hsla",
    "hwb",
    "lab",
    "lch",
    "oklab",
    "oklch",
    "color",
    "color-mix",
    "light-dark",
    "var",
];
const GLOBAL_KEYWORDS: [&str; 5] = ["inherit", "initial", "unset", "revert", "revert-layer"];

const NAMED_COLORS: &str = "aliceblue antiquewhite aqua aquamarine azure beige bisque black blanchedalmond blue blueviolet brown burlywood cadetblue chartreuse chocolate coral cornflowerblue cornsilk crimson cyan darkblue darkcyan darkgoldenrod darkgray darkgreen darkgrey darkkhaki darkmagenta darkolivegreen darkorange darkorchid darkred darksalmon darkseagreen darkslateblue darkslategray darkslategrey darkturquoise darkviolet deeppink deepskyblue dimgray dimgrey dodgerblue firebrick floralwhite forestgreen fuchsia gainsboro ghostwhite gold goldenrod gray green greenyellow grey honeydew hotpink indianred indigo ivory khaki lavender lavenderblush lawngreen lemonchiffon lightblue lightcoral lightcyan lightgoldenrodyellow lightgray lightgreen lightgrey lightpink lightsalmon lightseagreen lightskyblue lightslategray lightslategrey lightsteelblue lightyellow lime limegreen linen magenta maroon mediumaquamarine mediumblue mediumorchid mediumpurple mediumseagreen mediumslateblue mediumspringgreen mediumturquoise mediumvioletred midnightblue mintcream mistyrose moccasin navajowhite navy oldlace olive olivedrab orange orangered orchid palegoldenrod palegreen paleturquoise palevioletred papayawhip peachpuff peru pink plum powderblue purple rebeccapurple red rosybrown royalblue saddlebrown salmon sandybrown seagreen seashell sienna silver skyblue slateblue slategray slategrey snow springgreen steelblue tan teal thistle tomato turquoise violet wheat white whitesmoke yellow yellowgreen transparent currentcolor";

fn check_function_arguments(parser: &mut Parser<'_>, name: &str) -> Result<(), String> {
    let mut first = true;
    loop {
        let token = match parser.next() {
            Ok(token) => token.clone(),
            Err(_) => return Ok(()),
        };
        match token {
            Token::Ident(ident) => {
                if name == "var" && first && !ident.starts_with("--") {
                    return Err("var() needs a custom property name".to_owned());
                }
            }
            Token::Number { .. }
            | Token::Dimension { .. }
            | Token::Percentage { .. }
            | Token::Hash(_)
            | Token::IDHash(_)
            | Token::Comma
            | Token::Delim('/' | '+' | '-' | '*') => {
                if name == "var" && first {
                    return Err("var() needs a custom property name".to_owned());
                }
            }
            Token::QuotedString(_) if name == "var" && !first => {}
            Token::Function(inner) => {
                let inner = inner.to_ascii_lowercase();
                if !allowed_function(&inner) {
                    return Err(format!("{inner}() is not allowed in a style maker value"));
                }
                parser
                    .parse_nested_block(|nested| {
                        check_function_arguments(nested, &inner).map_err(custom_error)
                    })
                    .map_err(|error| match error.kind {
                        ParseErrorKind::Custom(message) => message,
                        _ => "a function in the value does not parse".to_owned(),
                    })?;
            }
            Token::ParenthesisBlock => {
                parser
                    .parse_nested_block(|nested| {
                        check_function_arguments(nested, "calc").map_err(custom_error)
                    })
                    .map_err(|error| match error.kind {
                        ParseErrorKind::Custom(message) => message,
                        _ => "a group in the value does not parse".to_owned(),
                    })?;
            }
            _ => return Err("the value holds something the style maker does not accept".to_owned()),
        }
        first = false;
    }
}

fn allowed_function(name: &str) -> bool {
    MATH_FUNCTIONS.contains(&name) || COLOR_FUNCTIONS.contains(&name)
}

fn value_parts(value: &str) -> Result<Vec<Part>, String> {
    // The end of the text closes an open quote, comment or bracket for the parser, but the line
    // it is written on would not. So one more name follows, and it has to come out whole.
    let closed = format!("{value}, x");
    let mut parser = Parser::new(&closed);
    let mut parts = Vec::new();
    loop {
        let token = match parser.next() {
            Ok(token) => token.clone(),
            Err(error) if matches!(error.kind, BasicParseErrorKind::EndOfInput) => break,
            Err(_) => return Err("the value does not parse".to_owned()),
        };
        match token {
            Token::Number { value, .. } => parts.push(Part::Number(f64::from(value))),
            Token::Dimension { value, unit, .. } => {
                parts.push(Part::Dimension(f64::from(value), unit.to_ascii_lowercase()));
            }
            Token::Percentage { unit_value, .. } => {
                parts.push(Part::Percent(f64::from(unit_value) * 100.0))
            }
            Token::Ident(ident) => parts.push(Part::Ident(ident.to_ascii_lowercase())),
            Token::Hash(hash) | Token::IDHash(hash) => parts.push(Part::Hash(hash.to_string())),
            Token::QuotedString(_) => parts.push(Part::Text),
            Token::Comma => parts.push(Part::Comma),
            Token::Function(name) => {
                let name = name.to_ascii_lowercase();
                if !allowed_function(&name) {
                    return Err(format!("{name}() is not allowed in a style maker value"));
                }
                parser
                    .parse_nested_block(|nested| {
                        check_function_arguments(nested, &name).map_err(custom_error)
                    })
                    .map_err(|error| match error.kind {
                        ParseErrorKind::Custom(message) => message,
                        _ => "a function in the value does not parse".to_owned(),
                    })?;
                parts.push(Part::Function(name));
            }
            Token::Delim('!') => return Err("!important is not allowed".to_owned()),
            Token::UnquotedUrl(_) => return Err("addresses are not allowed".to_owned()),
            _ => return Err("the value holds something the style maker does not accept".to_owned()),
        }
    }
    if !parts.ends_with(&[Part::Comma, Part::Ident("x".to_owned())]) {
        return Err("a quote, comment or bracket in the value is not closed".to_owned());
    }
    parts.truncate(parts.len() - 2);
    if parts.is_empty() {
        return Err("the value is empty".to_owned());
    }
    Ok(parts)
}

fn is_var(part: &Part) -> bool {
    matches!(part, Part::Function(name) if name == "var")
}

fn color_ok(part: &Part) -> bool {
    match part {
        Part::Hash(hex) => {
            matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
        }
        Part::Ident(name) => NAMED_COLORS.split(' ').any(|color| color == name),
        Part::Function(name) => COLOR_FUNCTIONS.contains(&name.as_str()),
        _ => false,
    }
}

struct LengthRules {
    percent: bool,
    negative: bool,
    auto: bool,
    keywords: &'static [&'static str],
}

fn length_ok(part: &Part, rules: &LengthRules) -> bool {
    match part {
        Part::Dimension(value, unit) => {
            LENGTH_UNITS.contains(&unit.as_str()) && (rules.negative || *value >= 0.0)
        }
        Part::Number(value) => *value == 0.0,
        Part::Percent(value) => rules.percent && (rules.negative || *value >= 0.0),
        Part::Ident(name) => {
            (rules.auto && name == "auto") || rules.keywords.contains(&name.as_str())
        }
        Part::Function(name) => MATH_FUNCTIONS.contains(&name.as_str()) || name == "var",
        _ => false,
    }
}

fn count_in(parts: &[Part], min: usize, max: usize) -> bool {
    parts.iter().any(is_var) || (min..=max).contains(&parts.len())
}

const FONT_SIZE_KEYWORDS: [&str; 10] = [
    "xx-small",
    "x-small",
    "small",
    "medium",
    "large",
    "x-large",
    "xx-large",
    "xxx-large",
    "smaller",
    "larger",
];
const BORDER_STYLES: [&str; 10] = [
    "none", "hidden", "dotted", "dashed", "solid", "double", "groove", "ridge", "inset", "outset",
];

/// Whether `value` is valid CSS for `property`, for the properties in [`MAKER_PROPERTIES`].
/// The error is one plain sentence for the user.
pub fn validate_declaration(property: &str, value: &str) -> Result<(), String> {
    if !MAKER_PROPERTIES.contains(&property) {
        return Err(format!("{property} is not a property the style maker sets"));
    }
    if value.trim() != value || value.contains(['\n', '\r', ';', '{', '}']) {
        return Err(format!("the value of {property} must be one line of CSS"));
    }
    let parts = value_parts(value).map_err(|message| format!("{property}: {message}"))?;
    if parts.len() == 1
        && matches!(&parts[0], Part::Ident(name) if GLOBAL_KEYWORDS.contains(&name.as_str()))
    {
        return Ok(());
    }
    let bad = || Err(format!("\"{value}\" is not a valid value for {property}"));
    let all = |rules: &LengthRules, min, max| {
        count_in(&parts, min, max)
            && parts
                .iter()
                .all(|part| is_var(part) || length_ok(part, rules))
    };
    let positive = LengthRules {
        percent: true,
        negative: false,
        auto: false,
        keywords: &[],
    };
    let ok = match property {
        "color" | "background-color" | "--ornament" => {
            count_in(&parts, 1, 1) && parts.iter().all(color_ok)
        }
        "border-color" => count_in(&parts, 1, 4) && parts.iter().all(color_ok),
        "padding" | "border-radius" => all(&positive, 1, 4),
        "padding-block" | "padding-inline" => all(&positive, 1, 2),
        "margin" | "margin-block" | "margin-inline" => {
            let rules = LengthRules {
                percent: true,
                negative: true,
                auto: true,
                keywords: &[],
            };
            let max = if property == "margin" { 4 } else { 2 };
            all(&rules, 1, max)
        }
        "gap" => {
            let rules = LengthRules {
                percent: true,
                negative: false,
                auto: false,
                keywords: &["normal"],
            };
            all(&rules, 1, 2)
        }
        "--text-size"
        | "--measure"
        | "--editor-line-height"
        | "--editor-h1-line-height"
        | "--editor-h2-line-height"
        | "--editor-h3-line-height"
        | "--editor-h4-line-height"
        | "--editor-h5-line-height"
        | "--editor-h6-line-height"
        | "--graphic-burst"
        | "--graphic-curl" => all(&positive, 1, 1),
        "border-width" => {
            let rules = LengthRules {
                percent: false,
                negative: false,
                auto: false,
                keywords: &["thin", "medium", "thick"],
            };
            all(&rules, 1, 4)
        }
        "font-size" => {
            let rules = LengthRules {
                percent: true,
                negative: false,
                auto: false,
                keywords: &FONT_SIZE_KEYWORDS,
            };
            all(&rules, 1, 1)
        }
        "font-weight" => {
            count_in(&parts, 1, 1)
                && parts.iter().all(|part| match part {
                    Part::Number(value) => (1.0..=1000.0).contains(value),
                    Part::Ident(name) => {
                        matches!(name.as_str(), "normal" | "bold" | "bolder" | "lighter")
                    }
                    other => is_var(other),
                })
        }
        "opacity" => {
            count_in(&parts, 1, 1)
                && parts.iter().all(|part| match part {
                    Part::Number(value) => (0.0..=1.0).contains(value),
                    Part::Percent(value) => (0.0..=100.0).contains(value),
                    other => is_var(other),
                })
        }
        "border-style" => {
            count_in(&parts, 1, 4)
                && parts.iter().all(|part| match part {
                    Part::Ident(name) => BORDER_STYLES.contains(&name.as_str()),
                    other => is_var(other),
                })
        }
        "display" => parts.len() == 1 && matches!(&parts[0], Part::Ident(name) if name == "none"),
        "font-family" | "--font-heading" => font_family_ok(&parts),
        _ => false,
    };
    if ok { Ok(()) } else { bad() }
}

fn font_family_ok(parts: &[Part]) -> bool {
    parts
        .split(|part| matches!(part, Part::Comma))
        .all(|group| match group {
            [] => false,
            [Part::Text] => true,
            [only] if is_var(only) => true,
            names => names.iter().all(|part| matches!(part, Part::Ident(_))),
        })
}

/// Whether `value` is a font list of names and strings alone, as a theme may hold.
pub(crate) fn plain_font_family_ok(value: &str) -> bool {
    value_parts(value).is_ok_and(|parts| {
        font_family_ok(&parts)
            && !parts.iter().any(|part| match part {
                Part::Ident(name) => name == "default" || GLOBAL_KEYWORDS.contains(&name.as_str()),
                other => is_var(other),
            })
    })
}

// ---------------------------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------------------------

/// Checks a model against the block rules and returns it with canonical selectors.
pub fn validate_model(model: &StyleBlockModel) -> Result<StyleBlockModel, String> {
    if model.declarations.is_empty() {
        return Err("A style needs at least one declaration.".to_owned());
    }
    let mut selectors = Vec::new();
    for selector in &model.selectors {
        selectors.extend(parse_selector_list(selector)?);
    }
    if selectors.is_empty() {
        return Err("A style needs a selector.".to_owned());
    }
    let mut properties = HashSet::new();
    for declaration in &model.declarations {
        if !properties.insert(declaration.property.as_str()) {
            return Err(format!("{} is set more than once", declaration.property));
        }
        validate_declaration(&declaration.property, &declaration.value)?;
    }
    check_protected(&selectors, &model.declarations)?;
    Ok(StyleBlockModel {
        selectors,
        declarations: model.declarations.clone(),
    })
}

fn rule_text(model: &StyleBlockModel, eol: &str) -> String {
    let mut text = format!("{} {{{eol}", model.selectors.join(", "));
    for declaration in &model.declarations {
        text.push_str(&format!(
            "  {}: {};{eol}",
            declaration.property, declaration.value
        ));
    }
    text.push('}');
    text.push_str(eol);
    text
}

fn line_break(source: &str, from: usize) -> &'static str {
    match source[from..].find('\n') {
        Some(index) if source[from..from + index].ends_with('\r') => "\r\n",
        Some(_) => "\n",
        None => "\n",
    }
}

/// Writes one block. A recognized block is rewritten in place; a missing one is appended at the
/// end of the file, so it wins over earlier rules. Nothing outside the block changes, and a
/// custom block, or a file with an unpaired marker, is refused without any change.
pub fn write_block(
    source: &str,
    id: &str,
    model: &StyleBlockModel,
) -> Result<String, MakerWriteError> {
    if !valid_block_id(id) {
        return Err(MakerWriteError::Invalid(
            "A block id is a lowercase name of up to 48 letters, digits, and hyphens.".to_owned(),
        ));
    }
    let model = validate_model(model).map_err(MakerWriteError::Invalid)?;
    let blocks = read_blocks(source);
    if let Some(line) = blocks.unbalanced_line() {
        return Err(MakerWriteError::Unbalanced { line });
    }
    if let Some(block) = blocks.block(id) {
        if let BlockStatus::Custom { reason } = &block.status {
            return Err(MakerWriteError::NotRecognized {
                reason: reason.clone(),
            });
        }
        let eol = line_break(source, block.start);
        let mut next = String::with_capacity(source.len() + 64);
        next.push_str(&source[..block.body_start]);
        next.push_str(&rule_text(&model, eol));
        next.push_str(&source[block.body_end..]);
        return Ok(next);
    }
    let eol = line_break(source, 0);
    let mut next = String::with_capacity(source.len() + 128);
    next.push_str(source);
    if !source.is_empty() {
        if !source.ends_with('\n') {
            next.push_str(eol);
        }
        next.push_str(eol);
    }
    next.push_str(&format!("/* style-maker:begin {id} */{eol}"));
    next.push_str(&rule_text(&model, eol));
    next.push_str(&format!("/* style-maker:end {id} */{eol}"));
    Ok(next)
}

/// Takes one recognized block out, with the blank line [`write_block`] put before it. A
/// missing block changes nothing, and what [`write_block`] refuses is refused here too.
pub fn remove_block(source: &str, id: &str) -> Result<String, MakerWriteError> {
    let blocks = read_blocks(source);
    if let Some(line) = blocks.unbalanced_line() {
        return Err(MakerWriteError::Unbalanced { line });
    }
    let Some(block) = blocks.block(id) else {
        return Ok(source.to_owned());
    };
    if let BlockStatus::Custom { reason } = &block.status {
        return Err(MakerWriteError::NotRecognized {
            reason: reason.clone(),
        });
    }
    let mut before = &source[..block.start];
    for blank in ["\r\n", "\n"] {
        if let Some(rest) = before.strip_suffix(blank)
            && rest.ends_with('\n')
        {
            before = rest;
            break;
        }
    }
    Ok(format!("{before}{}", &source[block.end..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABS: &str = "/* style-maker:begin tabs */\n[data-part=\"tab\"] {\n  padding-block: 2px;\n  font-size: 12px;\n}\n/* style-maker:end tabs */\n";

    fn model(selector: &str, declarations: &[(&str, &str)]) -> StyleBlockModel {
        StyleBlockModel {
            selectors: vec![selector.to_owned()],
            declarations: declarations
                .iter()
                .map(|(property, value)| StyleDeclaration {
                    property: (*property).to_owned(),
                    value: (*value).to_owned(),
                })
                .collect(),
        }
    }

    fn recognized(source: &str, id: &str) -> StyleBlockModel {
        match &read_blocks(source).block(id).expect("block exists").status {
            BlockStatus::Recognized(model) => model.clone(),
            BlockStatus::Custom { reason } => panic!("custom: {reason}"),
        }
    }

    fn codes(blocks: &MakerBlocks) -> Vec<&str> {
        blocks
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.code)
            .collect()
    }

    #[test]
    fn a_recognized_block_reads_into_the_model_and_writes_back_byte_identical() {
        let blocks = read_blocks(TABS);
        assert!(blocks.diagnostics.is_empty());
        let block = &blocks.blocks[0];
        assert_eq!((block.begin_line, block.end_line), (1, 6));
        let model = recognized(TABS, "tabs");
        assert_eq!(model.selectors, ["[data-part=\"tab\"]"]);
        assert_eq!(model.declarations[0].property, "padding-block");
        assert_eq!(write_block(TABS, "tabs", &model).unwrap(), TABS);
    }

    #[test]
    fn a_removed_block_leaves_the_rest_as_it_was() {
        let rest = "/* mine */\r\n.thing { color: red; }\r\n";
        let with = write_block(rest, "tabs", &recognized(TABS, "tabs")).unwrap();
        assert_eq!(remove_block(&with, "tabs").unwrap(), rest);
        assert_eq!(remove_block(TABS, "tabs").unwrap(), "");
        assert_eq!(remove_block(rest, "tabs").unwrap(), rest);
        assert!(matches!(
            remove_block(&with.replace("12px", "url(x)"), "tabs"),
            Err(MakerWriteError::NotRecognized { .. })
        ));
    }

    #[test]
    fn a_hand_edited_value_survives_the_next_write() {
        let edited = TABS.replace("font-size: 12px", "font-size: calc(1rem - 2px)");
        let mut model = recognized(&edited, "tabs");
        model.declarations[0].value = "4px".to_owned();
        let written = write_block(&edited, "tabs", &model).unwrap();
        assert!(written.contains("padding-block: 4px;"));
        assert!(
            written.contains("font-size: calc(1rem - 2px);"),
            "{written}"
        );
        assert_eq!(recognized(&written, "tabs"), model);
    }

    #[test]
    fn text_outside_the_markers_and_custom_blocks_is_untouched_by_a_write() {
        let source = "\u{feff}/* mine */\r\n:root { --x: 1; }\r\n\r\n/* style-maker:begin custom-one */\r\n.thing { color: red; }\r\n/* style-maker:end custom-one */\r\n\r\n/* style-maker:begin tabs */\r\n[data-part=\"tab\"] {\r\n  gap: 2px;\r\n}\r\n/* style-maker:end tabs */\r\n\r\n@media print { body { color: black } }".to_string();
        let next = write_block(
            &source,
            "tabs",
            &model("[data-part=\"tab\"]", &[("gap", "4px")]),
        )
        .unwrap();
        let expected = source.replace("gap: 2px", "gap: 4px");
        assert_eq!(next, expected);
        assert!(next.starts_with('\u{feff}'));
        assert!(!next.contains("\n\n") || next.contains("\r\n\r\n"));
        assert!(matches!(
            write_block(
                &source,
                "custom-one",
                &model("[data-part=\"tab\"]", &[("gap", "4px")])
            ),
            Err(MakerWriteError::NotRecognized { .. })
        ));
    }

    #[test]
    fn a_new_block_is_appended_at_the_end_and_keeps_the_file_line_endings() {
        let source = ".a { color: red }";
        let next = write_block(
            source,
            "tabs",
            &model("[data-part=\"tab\"]", &[("gap", "4px")]),
        )
        .unwrap();
        assert_eq!(
            next,
            ".a { color: red }\n\n/* style-maker:begin tabs */\n[data-part=\"tab\"] {\n  gap: 4px;\n}\n/* style-maker:end tabs */\n"
        );
        let crlf = write_block(
            ".a { color: red }\r\n",
            "tabs",
            &model("[data-part=\"tab\"]", &[("gap", "4px")]),
        )
        .unwrap();
        assert!(crlf.starts_with(".a { color: red }\r\n\r\n/* style-maker:begin tabs */\r\n"));
        assert!(crlf.matches('\n').count() == crlf.matches("\r\n").count());
        let empty =
            write_block("", "tabs", &model("[data-part=\"tab\"]", &[("gap", "4px")])).unwrap();
        assert!(empty.starts_with("/* style-maker:begin tabs */\n"));
        // A second new block lands after the first.
        let second = write_block(
            &next,
            "side",
            &model("[data-part=\"sidebar\"]", &[("opacity", "0.9")]),
        )
        .unwrap();
        assert!(second.starts_with(&next));
        assert!(second.find("begin side").unwrap() > second.find("end tabs").unwrap());
    }

    #[test]
    fn an_unpaired_marker_gives_css_maker_unbalanced_and_blocks_every_write() {
        let missing_end = "/* style-maker:begin tabs */\n[data-part=\"tab\"] { gap: 2px; }\n";
        let blocks = read_blocks(missing_end);
        assert_eq!(codes(&blocks), ["css.maker_unbalanced"]);
        assert_eq!(blocks.unbalanced_line(), Some(1));
        let write = write_block(
            missing_end,
            "other",
            &model("[data-part=\"tab\"]", &[("gap", "4px")]),
        );
        assert_eq!(write, Err(MakerWriteError::Unbalanced { line: 1 }));

        let missing_begin = "a { color: red }\n/* style-maker:end tabs */\n";
        let blocks = read_blocks(missing_begin);
        assert_eq!(codes(&blocks), ["css.maker_unbalanced"]);
        assert_eq!(blocks.unbalanced_line(), Some(2));

        let crossed =
            "/* style-maker:begin one */\n/* style-maker:begin two */\n/* style-maker:end two */\n";
        let blocks = read_blocks(crossed);
        assert_eq!(blocks.unbalanced_line(), Some(1));
        assert_eq!(blocks.blocks.len(), 1);
    }

    #[test]
    fn a_repeated_id_makes_the_second_block_custom() {
        let source = format!("{TABS}\n{}", TABS.replace("2px", "9px"));
        let blocks = read_blocks(&source);
        assert_eq!(codes(&blocks), ["css.maker_duplicate"]);
        assert_eq!(blocks.diagnostics[0].line, 8);
        assert!(matches!(
            blocks.blocks[0].status,
            BlockStatus::Recognized(_)
        ));
        assert!(matches!(
            blocks.blocks[1].status,
            BlockStatus::Custom { .. }
        ));
        let mut changed = recognized(&source, "tabs");
        changed.declarations[0].value = "3px".to_owned();
        let next = write_block(&source, "tabs", &changed).unwrap();
        assert!(next.contains("padding-block: 3px;"));
        assert!(next.contains("padding-block: 9px;"));
    }

    fn custom_reason(body: &str) -> String {
        let source = format!("/* style-maker:begin one */\n{body}/* style-maker:end one */\n");
        match &read_blocks(&source).blocks[0].status {
            BlockStatus::Custom { reason } => reason.clone(),
            BlockStatus::Recognized(_) => panic!("recognized: {body}"),
        }
    }

    #[test]
    fn a_block_that_breaks_the_block_rules_is_custom() {
        for body in [
            "[data-part=\"tab\"] { gap: 1px; }\n[data-part=\"pane\"] { gap: 1px; }\n",
            "[data-part=\"tab\"] { gap: 1px; }\n.extra { gap: 1px; }\n",
            ".tab { gap: 1px; }\n",
            "[data-part=\"tab\"] > [data-part=\"pane\"] { gap: 1px; }\n",
            "[data-part=\"tab\"] [data-part=\"pane\"] [data-part=\"editor\"] { gap: 1px; }\n",
            "[data-part=\"tab\"]:hover:disabled { gap: 1px; }\n",
            "[data-part=\"tab\"]:focus { gap: 1px; }\n",
            "[data-part=\"nope\"] { gap: 1px; }\n",
            "[data-panel-kind=\"nope\"] { gap: 1px; }\n",
            "[data-style~=\"Bad\"] { gap: 1px; }\n",
            "[data-part=\"tab\"] { z-index: 3; }\n",
            "[data-part=\"tab\"] { gap: 1px !important; }\n",
            "[data-part=\"tab\"] { gap: 1px; gap: 2px; }\n",
            "[data-part=\"tab\"] { background-color: url(https://example.com/a.png); }\n",
            "[data-part=\"tab\"] { gap: 1px; /* note */ }\n",
            "/* note */\n[data-part=\"tab\"] { gap: 1px; }\n",
            "@media print { [data-part=\"tab\"] { gap: 1px; } }\n",
            "[data-part=\"tab\"] { }\n",
            "\n",
            "[data-part=\"tab\"] { gap: 1px; &:hover { gap: 2px; } }\n",
        ] {
            let reason = custom_reason(body);
            assert!(!reason.is_empty(), "{body}");
        }
    }

    #[test]
    fn selectors_follow_the_hook_attribute_grammar() {
        for good in [
            "[data-part=\"tab\"]",
            "[data-part=\"tab\"]:hover",
            "[data-part=\"tab\"]:focus-visible",
            "[data-panel-kind=\"diagnostics\"] [data-part=\"pane\"]",
            "[data-part='pane'][data-panel-kind=\"table\"]",
            "[data-style~=\"late\"], [data-part=\"sidebar\"]:hover",
            "[data-style~=\"a\"][data-style~=\"b\"]",
        ] {
            assert!(parse_selector_list(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "[data-part=\"tab\"],",
            ":hover",
            ".tab",
            "div",
            "[data-part=\"tab\"] + [data-part=\"pane\"]",
            "[data-part=\"tab\"][data-part=\"pane\"]",
            "[data-part=\"tab\"]:hover[data-part=\"pane\"]",
            "[data-part~=\"tab\"]",
            "[data-style=\"late\"]",
            "[data-part]",
            "[data-theme=\"x\"]",
            "[data-part=\"tab\"]::before",
            "[data-part=\"tab\"]:not([data-part=\"pane\"])",
        ] {
            assert!(parse_selector_list(bad).is_err(), "{bad}");
        }
        assert_eq!(
            parse_selector_list("[data-style='late']   ,[data-part=\"tab\"]  :hover").unwrap_err(),
            unbuildable()
        );
        assert_eq!(
            parse_selector_list("[data-panel-kind=\"diagnostics\"]   [data-part='pane']:hover")
                .unwrap(),
            ["[data-panel-kind=\"diagnostics\"] [data-part=\"pane\"]:hover"]
        );
    }

    #[test]
    fn values_must_be_valid_css_for_their_property() {
        let good = [
            ("color", "#2b5b84"),
            ("color", "#fff"),
            ("color", "rebeccapurple"),
            ("color", "rgb(10 20 30 / 50%)"),
            ("color", "var(--text-primary)"),
            ("background-color", "color-mix(in srgb, red 20%, white)"),
            ("background-color", "transparent"),
            ("font-family", "\"Helvetica Neue\", Arial, sans-serif"),
            ("font-family", "var(--font-ui)"),
            ("font-size", "12px"),
            ("font-size", "1.25rem"),
            ("font-size", "larger"),
            ("font-weight", "600"),
            ("font-weight", "bold"),
            ("padding", "2px 4px"),
            ("padding-block", "0"),
            ("margin", "-2px auto"),
            ("margin-inline", "var(--space) 4px"),
            ("gap", "calc(var(--space) * 2)"),
            ("border-width", "thin"),
            ("border-width", "1px 2px"),
            ("border-style", "solid"),
            ("border-color", "red blue"),
            ("border-radius", "4px"),
            ("opacity", "0.5"),
            ("opacity", "50%"),
            ("display", "none"),
            ("padding", "inherit"),
        ];
        for (property, value) in good {
            assert_eq!(
                validate_declaration(property, value),
                Ok(()),
                "{property}: {value}"
            );
        }
        let bad = [
            ("color", "reed"),
            ("color", "#ggg"),
            ("color", "#12345"),
            ("color", "12px"),
            ("color", "red blue"),
            ("color", "red !important"),
            ("color", "url(https://example.com/a.png)"),
            ("color", "expression(alert(1))"),
            ("font-size", "-1px"),
            ("font-size", "big"),
            ("font-size", "12"),
            ("font-weight", "0"),
            ("font-weight", "heavy"),
            ("font-family", ""),
            ("font-family", "Arial,"),
            ("padding", "-2px"),
            ("padding", "1px 2px 3px 4px 5px"),
            ("padding", "auto"),
            ("padding-block", "1px 2px 3px"),
            ("border-width", "5%"),
            ("border-style", "wavy"),
            ("opacity", "2"),
            ("opacity", "-0.1"),
            ("opacity", "120%"),
            ("display", "block"),
            ("display", "none; color: red"),
            ("z-index", "3"),
            ("line-height", "1.2"),
            ("position", "fixed"),
            ("gap", "var(color)"),
            ("gap", " 4px"),
        ];
        for (property, value) in bad {
            assert!(
                validate_declaration(property, value).is_err(),
                "{property}: {value}"
            );
        }
    }

    /// The end of the value would close each of these for the CSS parser, but the next line of
    /// the stylesheet would not.
    #[test]
    fn a_value_left_open_is_refused() {
        for (property, value) in [
            ("font-family", "\"Alpha"),
            ("font-family", "'Alpha, sans-serif"),
            ("font-family", "Alpha\\"),
            ("font-family", "\"Alpha\\\""),
            ("font-family", "Alpha /* note"),
            ("font-family", "var(--font-ui"),
            ("padding", "calc(1px + 2px"),
            ("color", "rgb(1 2 3"),
        ] {
            assert!(
                validate_declaration(property, value).is_err(),
                "{property}: {value}"
            );
        }
    }

    #[test]
    fn hide_is_refused_on_the_workbench_root_and_the_palette() {
        for selector in [
            "[data-part=\"workbench\"]",
            "[data-part=\"palette\"]:hover",
            "[data-part=\"sidebar\"] [data-part=\"workbench\"]",
        ] {
            let result = write_block("", "hide", &model(selector, &[("display", "none")]));
            assert!(
                matches!(result, Err(MakerWriteError::Invalid(_))),
                "{selector}"
            );
        }
        assert!(
            write_block(
                "",
                "hide",
                &model("[data-part=\"sidebar\"]", &[("display", "none")])
            )
            .is_ok()
        );
        assert!(
            write_block(
                "",
                "hide",
                &model(
                    "[data-part=\"workbench\"] [data-part=\"sidebar\"]",
                    &[("display", "none")]
                )
            )
            .is_ok()
        );
        // The same block written by hand is custom, so the maker never offers to edit it.
        let by_hand = "/* style-maker:begin hide */\n[data-part=\"palette\"] {\n  display: none;\n}\n/* style-maker:end hide */\n";
        assert!(matches!(
            read_blocks(by_hand).blocks[0].status,
            BlockStatus::Custom { .. }
        ));
    }

    #[test]
    fn markers_inside_rules_comments_or_text_lines_are_not_markers() {
        let source = "a {\n/* style-maker:begin one */\n}\n/* see /* style-maker:end one */\nb { content: \"/* style-maker:end one */\"; }\nx /* style-maker:begin two */\n";
        let blocks = read_blocks(source);
        assert!(blocks.blocks.is_empty());
        assert!(blocks.diagnostics.is_empty());
    }

    #[test]
    fn ids_follow_the_pattern_and_the_model_rules_gate_writes() {
        let tabs = model("[data-part=\"tab\"]", &[("gap", "4px")]);
        for id in ["", "Tabs", "1tabs", "a_b", &"a".repeat(49)] {
            assert!(
                matches!(write_block("", id, &tabs), Err(MakerWriteError::Invalid(_))),
                "{id}"
            );
        }
        assert!(write_block("", &"a".repeat(48), &tabs).is_ok());
        assert!(matches!(
            write_block("", "a", &model("[data-part=\"tab\"]", &[])),
            Err(MakerWriteError::Invalid(_))
        ));
        assert!(matches!(
            write_block(
                "",
                "a",
                &model("[data-part=\"tab\"]", &[("gap", "4px"), ("gap", "5px")])
            ),
            Err(MakerWriteError::Invalid(_))
        ));
        assert!(matches!(
            write_block("", "a", &model("[data-part=\"tab\"]", &[("gap", "red")])),
            Err(MakerWriteError::Invalid(_))
        ));
        // A block whose id is not in the pattern, written by hand, is listed as custom.
        let by_hand = "/* style-maker:begin Tabs */\n[data-part=\"tab\"] {\n  gap: 1px;\n}\n/* style-maker:end Tabs */\n";
        assert!(matches!(
            read_blocks(by_hand).blocks[0].status,
            BlockStatus::Custom { .. }
        ));
    }

    #[test]
    fn a_rewrite_changes_nothing_when_the_model_is_unchanged_even_for_hand_spacing() {
        let source = "/* mine */\n  /* style-maker:begin tabs */\n[data-part=\"tab\"] {\n  gap: 2px;\n}\n  /* style-maker:end tabs */\n/* tail */";
        let model = recognized(source, "tabs");
        assert_eq!(write_block(source, "tabs", &model).unwrap(), source);
    }
}
