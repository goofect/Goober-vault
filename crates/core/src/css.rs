use cssparser::{
    AtRuleParser, BasicParseError, BasicParseErrorKind, CowRcStr, DeclarationParser, ParseError,
    Parser, ParserState, QualifiedRuleParser, RuleBodyItemParser, RuleBodyParser, SourceLocation,
    StyleSheetParser, Token,
};

use std::fs;
use std::io::Read;
use std::path::Path;

use serde::Serialize;
use ts_rs::TS;

use crate::metadata::DiagnosticSeverity;

const MAX_FREE_FORM_CSS_BYTES: usize = 256 * 1024;

/// The per-device switch, in the per-vault app data and never in the vault (D156, D128).
pub const FREE_FORM_SWITCH_FILE: &str = "free-form-css.json";
/// The stylesheet, relative to the vault root.
pub const FREE_FORM_STYLESHEET_PATH: &str = ".notes-app/themes/free-form.css";
const MAX_SWITCH_BYTES: u64 = 4 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct CssDiagnostic {
    pub code: String,
    pub message: String,
    pub severity: DiagnosticSeverity,
    pub line: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FreeFormCss {
    pub css: String,
    pub diagnostics: Vec<CssDiagnostic>,
}

fn diagnostic(code: &str, message: impl Into<String>, line: Option<usize>) -> CssDiagnostic {
    CssDiagnostic {
        code: code.to_owned(),
        message: message.into(),
        severity: match code {
            "css.state_invalid" | "css.height_check" | "css.maker_unbalanced" => {
                DiagnosticSeverity::Error
            }
            _ => DiagnosticSeverity::Warning,
        },
        line: line.map(|line| line as u32),
    }
}

fn too_large() -> CssDiagnostic {
    diagnostic(
        "css.too_large",
        "The stylesheet exceeds the 256 KiB limit and was skipped.",
        None,
    )
}

/// Parses a user stylesheet, removes disallowed rules and addresses, and serializes the result.
pub fn read_free_form_css(source: &str) -> FreeFormCss {
    if source.len() > MAX_FREE_FORM_CSS_BYTES {
        return FreeFormCss {
            css: String::new(),
            diagnostics: vec![too_large()],
        };
    }

    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let mut parser = Parser::new(source);
    let mut reader = StylesheetReader::default();
    let (css, errors) = {
        let stylesheet = StyleSheetParser::new(&mut parser, &mut reader);
        let mut output = String::new();
        let mut errors = Vec::new();
        for result in stylesheet {
            match result {
                Ok(ParsedItem::Rule(rule)) => output.push_str(&rule),
                Ok(ParsedItem::Declaration(declaration)) if declaration.keep => {
                    output.push_str(&declaration.css);
                    output.push(';');
                }
                Ok(ParsedItem::Declaration(_)) => {}
                Err((_, _, location)) => errors.push(location),
            }
        }
        (output, errors)
    };
    for location in errors {
        reader.parse_error(location);
    }
    reader
        .diagnostics
        .sort_by_key(|diagnostic| diagnostic.line.unwrap_or(0));
    FreeFormCss {
        css,
        diagnostics: reader.diagnostics,
    }
}

#[derive(Default)]
struct StylesheetReader {
    diagnostics: Vec<CssDiagnostic>,
    mode: RuleBodyMode,
    font_face_sources_allowed: bool,
    font_face_source_failed: bool,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum RuleBodyMode {
    #[default]
    Mixed,
    Declarations,
    FontFace,
}

enum ParsedItem {
    Rule(String),
    Declaration(ParsedDeclaration),
}

struct ParsedDeclaration {
    css: String,
    keep: bool,
}

struct AtRulePrelude {
    name: String,
    raw: String,
}

impl StylesheetReader {
    fn parse_error(&mut self, location: SourceLocation) {
        self.diagnostics.push(diagnostic(
            "css.parse_error",
            "The CSS parser dropped invalid syntax.",
            Some(location.line as usize + 1),
        ));
    }

    fn blocked_at_rule(&mut self, name: &str, line: usize) {
        self.diagnostics.push(diagnostic(
            "css.blocked_at_rule",
            format!("@{name} was removed from the stylesheet."),
            Some(line),
        ));
    }

    fn parse_declaration_list(
        &mut self,
        input: &mut Parser<'_>,
        mode: RuleBodyMode,
    ) -> (String, bool) {
        let previous_mode = self.mode;
        self.mode = mode;
        let mut output = String::new();
        let mut errors = Vec::new();
        {
            let declarations = RuleBodyParser::new(input, self);
            for result in declarations {
                match result {
                    Ok(ParsedItem::Rule(rule)) => output.push_str(&rule),
                    Ok(ParsedItem::Declaration(declaration)) if declaration.keep => {
                        output.push_str(&declaration.css);
                        output.push(';');
                    }
                    Ok(ParsedItem::Declaration(_)) => {}
                    Err((_, _, location)) => errors.push(location),
                }
            }
        }
        self.mode = previous_mode;
        let had_parse_errors = !errors.is_empty();
        for location in errors {
            self.parse_error(location);
        }
        (output, had_parse_errors)
    }
}

impl<'i> AtRuleParser<'i> for StylesheetReader {
    type Prelude = AtRulePrelude;
    type AtRule = ParsedItem;
    type Error = ();

    fn parse_prelude(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i>,
    ) -> Result<Self::Prelude, ParseError<Self::Error>> {
        let start = input.position();
        consume_component_values(input)?;
        Ok(AtRulePrelude {
            name: name.to_ascii_lowercase(),
            raw: input.slice(start..input.position()).to_owned(),
        })
    }

    fn rule_without_block(
        &mut self,
        prelude: Self::Prelude,
        start: &ParserState,
    ) -> Result<Self::AtRule, ()> {
        let line = start.source_location().line as usize + 1;
        match prelude.name.as_str() {
            "charset" => Ok(ParsedItem::Rule(String::new())),
            "import" | "namespace" => {
                self.blocked_at_rule(&prelude.name, line);
                Ok(ParsedItem::Rule(String::new()))
            }
            "layer" => Ok(ParsedItem::Rule(format!("@layer{};", prelude.raw))),
            _ => Err(()),
        }
    }

    fn parse_block(
        &mut self,
        prelude: Self::Prelude,
        start: &ParserState,
        input: &mut Parser<'i>,
    ) -> Result<Self::AtRule, ParseError<Self::Error>> {
        let line = start.source_location().line as usize + 1;
        let name = prelude.name.as_str();
        if matches!(name, "charset" | "import" | "namespace") {
            if name != "charset" {
                self.blocked_at_rule(name, line);
            }
            consume_component_values(input)?;
            return Ok(ParsedItem::Rule(String::new()));
        }
        if prelude_has_blocked_address(&prelude.raw) {
            self.blocked_at_rule(name, line);
            consume_component_values(input)?;
            return Ok(ParsedItem::Rule(String::new()));
        }

        let body = match name {
            "font-face" => {
                let previous_allowed = self.font_face_sources_allowed;
                let previous_source_failed = self.font_face_source_failed;
                self.font_face_sources_allowed = true;
                self.font_face_source_failed = false;
                let (body, had_parse_errors) =
                    self.parse_declaration_list(input, RuleBodyMode::FontFace);
                let sources_allowed = self.font_face_sources_allowed;
                let source_failed = self.font_face_source_failed;
                self.font_face_sources_allowed = previous_allowed;
                self.font_face_source_failed = previous_source_failed;
                if had_parse_errors {
                    if source_failed {
                        self.blocked_at_rule(name, line);
                    }
                    return Ok(ParsedItem::Rule(String::new()));
                }
                if !sources_allowed {
                    self.blocked_at_rule(name, line);
                    return Ok(ParsedItem::Rule(String::new()));
                }
                body
            }
            "property" => {
                self.parse_declaration_list(input, RuleBodyMode::Declarations)
                    .0
            }
            // Rules, nested declarations (CSS nesting), and any other at-rule body.
            _ => self.parse_declaration_list(input, RuleBodyMode::Mixed).0,
        };
        Ok(ParsedItem::Rule(format!(
            "@{name}{}{{{body}}}",
            prelude.raw
        )))
    }
}

impl<'i> QualifiedRuleParser<'i> for StylesheetReader {
    type Prelude = String;
    type QualifiedRule = ParsedItem;
    type Error = ();

    fn parse_prelude(
        &mut self,
        input: &mut Parser<'i>,
    ) -> Result<Self::Prelude, ParseError<Self::Error>> {
        let start = input.position();
        consume_component_values(input)?;
        Ok(input.slice(start..input.position()).to_owned())
    }

    fn parse_block(
        &mut self,
        prelude: Self::Prelude,
        _start: &ParserState,
        input: &mut Parser<'i>,
    ) -> Result<Self::QualifiedRule, ParseError<Self::Error>> {
        let (body, _) = self.parse_declaration_list(input, RuleBodyMode::Mixed);
        Ok(ParsedItem::Rule(format!("{prelude}{{{body}}}")))
    }
}

impl<'i> DeclarationParser<'i> for StylesheetReader {
    type Declaration = ParsedItem;
    type Error = ();

    fn parse_value(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i>,
        declaration_start: &ParserState,
    ) -> Result<Self::Declaration, ParseError<Self::Error>> {
        let mut scanner = AddressScanner::default();
        let is_font_src = self.mode == RuleBodyMode::FontFace && name.eq_ignore_ascii_case("src");
        let keep = if is_font_src {
            let allowed = match scan_font_sources(input, &mut scanner) {
                Ok(allowed) => allowed,
                Err(error) => {
                    self.font_face_sources_allowed = false;
                    self.font_face_source_failed = true;
                    return Err(error);
                }
            };
            self.font_face_sources_allowed &= allowed;
            self.font_face_source_failed |= !allowed;
            allowed
        } else {
            scan_css_value(input, &mut scanner, ValueContext::Normal)?;
            !scanner.blocked
        };

        if !keep && !is_font_src {
            self.diagnostics.push(diagnostic(
                "css.blocked_url",
                "The declaration was removed because an address is not allowed.",
                Some(declaration_start.source_location().line as usize + 1),
            ));
        }
        Ok(ParsedItem::Declaration(ParsedDeclaration {
            css: input
                .slice(declaration_start.position()..input.position())
                .to_owned(),
            keep,
        }))
    }
}

impl<'i> RuleBodyItemParser<'i, ParsedItem, ()> for StylesheetReader {
    fn parse_declarations(&self) -> bool {
        true
    }

    fn parse_qualified(&self) -> bool {
        self.mode == RuleBodyMode::Mixed
    }
}

fn prelude_has_blocked_address(prelude: &str) -> bool {
    let mut parser = Parser::new(prelude);
    let mut scanner = AddressScanner::default();
    scan_css_value(&mut parser, &mut scanner, ValueContext::Normal).is_err() || scanner.blocked
}

fn consume_component_values(input: &mut Parser<'_>) -> Result<(), ParseError<()>> {
    while let Some(token) = next_token(input)? {
        match token {
            Token::Function(_)
            | Token::ParenthesisBlock
            | Token::SquareBracketBlock
            | Token::CurlyBracketBlock => {
                input.parse_nested_block(consume_component_values)?;
            }
            Token::BadUrl(_)
            | Token::BadString(_)
            | Token::CloseParenthesis
            | Token::CloseSquareBracket
            | Token::CloseCurlyBracket => {
                return Err(BasicParseError::unexpected_token().into());
            }
            _ => {}
        }
    }
    Ok(())
}

fn next_token<'i>(input: &mut Parser<'i>) -> Result<Option<Token<'i>>, ParseError<()>> {
    match input.next_including_whitespace_and_comments() {
        Ok(token) => Ok(Some(token.clone())),
        Err(error) if error.kind == BasicParseErrorKind::EndOfInput => Ok(None),
        Err(error) => Err(error.into()),
    }
}

#[derive(Default)]
struct AddressScanner {
    blocked: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ValueContext {
    Normal,
    ImageSet,
    SingleImage,
}

fn scan_css_value(
    input: &mut Parser<'_>,
    scanner: &mut AddressScanner,
    context: ValueContext,
) -> Result<(), ParseError<()>> {
    let mut first_address = true;
    while let Some(token) = next_token(input)? {
        match token {
            Token::WhiteSpace(_) | Token::Comment(_) => {}
            Token::Comma if context == ValueContext::ImageSet => first_address = true,
            Token::QuotedString(address)
                if first_address
                    && matches!(context, ValueContext::ImageSet | ValueContext::SingleImage) =>
            {
                scanner.blocked |= !allowed_address(&address, AddressType::ImageOrFont);
                first_address = false;
            }
            Token::UnquotedUrl(address) => {
                scanner.blocked |= !allowed_address(&address, AddressType::ImageOrFont);
                first_address = false;
            }
            Token::Function(name) => {
                let name = name.to_ascii_lowercase();
                if matches!(context, ValueContext::ImageSet | ValueContext::SingleImage)
                    && first_address
                    && is_dynamic_function(&name)
                {
                    scanner.blocked = true;
                }
                first_address = false;
                match name.as_str() {
                    "url" => scan_url_function(input, scanner, AddressType::ImageOrFont)?,
                    "image-set" | "-webkit-image-set" => input.parse_nested_block(|nested| {
                        scan_css_value(nested, scanner, ValueContext::ImageSet)
                    })?,
                    "cross-fade" | "-webkit-cross-fade" => input.parse_nested_block(|nested| {
                        scan_css_value(nested, scanner, ValueContext::ImageSet)
                    })?,
                    "image" | "src" => input.parse_nested_block(|nested| {
                        scan_css_value(nested, scanner, ValueContext::SingleImage)
                    })?,
                    _ => input.parse_nested_block(|nested| {
                        scan_css_value(nested, scanner, ValueContext::Normal)
                    })?,
                }
            }
            Token::ParenthesisBlock | Token::SquareBracketBlock | Token::CurlyBracketBlock => {
                first_address = false;
                input.parse_nested_block(|nested| {
                    scan_css_value(nested, scanner, ValueContext::Normal)
                })?;
            }
            Token::BadUrl(_) => {
                scanner.blocked = true;
                while next_token(input)?.is_some() {}
                return Ok(());
            }
            Token::BadString(_)
            | Token::CloseParenthesis
            | Token::CloseSquareBracket
            | Token::CloseCurlyBracket => {
                return Err(BasicParseError::unexpected_token().into());
            }
            _ => first_address = false,
        }
    }
    Ok(())
}

fn scan_url_function(
    input: &mut Parser<'_>,
    scanner: &mut AddressScanner,
    address_type: AddressType,
) -> Result<(), ParseError<()>> {
    input.parse_nested_block(|nested| {
        let mut found_address = false;
        while let Some(token) = next_token(nested)? {
            match token {
                Token::WhiteSpace(_) | Token::Comment(_) => {}
                Token::QuotedString(address) if !found_address => {
                    found_address = true;
                    scanner.blocked |= !allowed_address(&address, address_type);
                }
                Token::Function(name) if !found_address => {
                    found_address = true;
                    let name = name.to_ascii_lowercase();
                    if is_dynamic_function(&name) {
                        scanner.blocked = true;
                    }
                    nested.parse_nested_block(|inner| {
                        scan_css_value(inner, scanner, ValueContext::Normal)
                    })?;
                }
                Token::ParenthesisBlock | Token::SquareBracketBlock | Token::CurlyBracketBlock => {
                    scanner.blocked = true;
                    nested.parse_nested_block(|inner| {
                        scan_css_value(inner, scanner, ValueContext::Normal)
                    })?;
                }
                Token::BadUrl(_) => {
                    scanner.blocked = true;
                    while next_token(nested)?.is_some() {}
                    return Ok(());
                }
                Token::BadString(_)
                | Token::CloseParenthesis
                | Token::CloseSquareBracket
                | Token::CloseCurlyBracket => {
                    return Err(BasicParseError::unexpected_token().into());
                }
                _ => {
                    found_address = true;
                    scanner.blocked = true;
                }
            }
        }
        if !found_address {
            scanner.blocked = true;
        }
        Ok(())
    })
}

fn scan_font_sources(
    input: &mut Parser<'_>,
    scanner: &mut AddressScanner,
) -> Result<bool, ParseError<()>> {
    let mut all_allowed = true;
    let mut current_started = false;
    let mut current_allowed = false;
    while let Some(token) = next_token(input)? {
        match token {
            Token::WhiteSpace(_) | Token::Comment(_) => {}
            Token::Comma => {
                all_allowed &= current_started && current_allowed;
                current_started = false;
                current_allowed = false;
            }
            Token::UnquotedUrl(address) if !current_started => {
                current_started = true;
                current_allowed = allowed_address(&address, AddressType::Font);
                scanner.blocked |= !current_allowed;
            }
            Token::Function(name) if !current_started => {
                current_started = true;
                let name = name.to_ascii_lowercase();
                match name.as_str() {
                    "url" => {
                        let before = scanner.blocked;
                        scan_url_function(input, scanner, AddressType::Font)?;
                        current_allowed = before == scanner.blocked;
                    }
                    "local" => {
                        input.parse_nested_block(|nested| {
                            scan_css_value(nested, scanner, ValueContext::Normal)
                        })?;
                        current_allowed = true;
                    }
                    _ => {
                        current_allowed = false;
                        scanner.blocked |= is_dynamic_function(&name);
                        input.parse_nested_block(|nested| {
                            scan_css_value(nested, scanner, ValueContext::Normal)
                        })?;
                    }
                }
            }
            Token::Function(name) => {
                let name = name.to_ascii_lowercase();
                if name == "url" {
                    scan_url_function(input, scanner, AddressType::Font)?;
                    current_allowed = false;
                } else {
                    if is_dynamic_function(&name) {
                        scanner.blocked = true;
                    }
                    input.parse_nested_block(|nested| {
                        scan_css_value(nested, scanner, ValueContext::Normal)
                    })?;
                }
            }
            Token::ParenthesisBlock | Token::SquareBracketBlock | Token::CurlyBracketBlock => {
                if !current_started {
                    current_started = true;
                    current_allowed = false;
                }
                input.parse_nested_block(|nested| {
                    scan_css_value(nested, scanner, ValueContext::Normal)
                })?;
            }
            Token::BadUrl(_) => {
                scanner.blocked = true;
                current_started = true;
                current_allowed = false;
            }
            Token::BadString(_)
            | Token::CloseParenthesis
            | Token::CloseSquareBracket
            | Token::CloseCurlyBracket => {
                return Err(BasicParseError::unexpected_token().into());
            }
            _ if !current_started => {
                current_started = true;
                current_allowed = false;
            }
            _ => {}
        }
    }
    all_allowed &= current_started && current_allowed;
    Ok(all_allowed && !scanner.blocked)
}

#[derive(Clone, Copy)]
enum AddressType {
    ImageOrFont,
    Font,
}

fn is_dynamic_function(name: &str) -> bool {
    matches!(name, "var" | "env" | "attr")
}

fn allowed_address(address: &str, address_type: AddressType) -> bool {
    if address
        .get(..5)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("data:"))
    {
        return allowed_data_type(&address[5..], address_type);
    }

    let path = address.split(['?', '#']).next().unwrap_or_default();
    let Some(path) = percent_decode(path) else {
        return false;
    };
    if path.is_empty() || path.starts_with('/') || path.starts_with('\\') || path.contains('\\') {
        return false;
    }
    let Some(first_segment) = path.split('/').next() else {
        return false;
    };
    if first_segment.contains(':') {
        return false;
    }

    let explicit_vault_path = path.starts_with(".notes-app/themes/free-form/");
    let mut resolved = if explicit_vault_path {
        Vec::new()
    } else {
        vec![".notes-app".to_owned(), "themes".to_owned()]
    };
    for segment in path.split('/') {
        match segment {
            "" => return false,
            "." => {}
            ".." => return false,
            segment if segment.contains(':') => return false,
            segment => resolved.push(segment.to_owned()),
        }
    }

    resolved.starts_with(&[
        ".notes-app".to_owned(),
        "themes".to_owned(),
        "free-form".to_owned(),
    ]) && resolved.len() > 3
}

fn allowed_data_type(data: &str, address_type: AddressType) -> bool {
    let Some((media_type, _)) = data.split_once(',') else {
        return false;
    };
    let media_type = media_type.split(';').next().unwrap_or_default();
    let image = media_type
        .get(..6)
        .is_some_and(|kind| kind.eq_ignore_ascii_case("image/"))
        && media_type.len() > 6;
    match address_type {
        AddressType::Font => is_font_media_type(media_type),
        AddressType::ImageOrFont => image || is_font_media_type(media_type),
    }
}

fn is_font_media_type(media_type: &str) -> bool {
    (media_type
        .get(..5)
        .is_some_and(|kind| kind.eq_ignore_ascii_case("font/"))
        && media_type.len() > 5)
        || [
            "application/font-woff",
            "application/vnd.ms-fontobject",
            "application/x-font-ttf",
            "application/x-font-otf",
        ]
        .iter()
        .any(|candidate| media_type.eq_ignore_ascii_case(candidate))
}

fn percent_decode(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = *bytes.get(index + 1)?;
            let low = *bytes.get(index + 2)?;
            decoded.push((hex(high)? << 4) | hex(low)?);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).ok()
}

fn hex(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

/// Whether this device lets the vault's stylesheet apply (section 11).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FreeFormSwitch {
    On,
    /// A missing file, or `"enabled": false`.
    Off,
    /// An unreadable file or an unknown `version`: the CSS stays off.
    Invalid(CssDiagnostic),
}

fn state_invalid(reason: &str) -> FreeFormSwitch {
    FreeFormSwitch::Invalid(diagnostic(
        "css.state_invalid",
        format!("{FREE_FORM_SWITCH_FILE} cannot be used ({reason}), so free-form CSS stays off."),
        None,
    ))
}

/// Reads `free-form-css.json` from the per-vault app data. A missing file means off.
pub fn read_free_form_switch(store_dir: Option<&Path>) -> FreeFormSwitch {
    let Some(dir) = store_dir else {
        return FreeFormSwitch::Off;
    };
    let file = match fs::File::open(dir.join(FREE_FORM_SWITCH_FILE)) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return FreeFormSwitch::Off,
        Err(error) => return state_invalid(&error.to_string()),
    };
    let mut bytes = Vec::new();
    if let Err(error) = file.take(MAX_SWITCH_BYTES + 1).read_to_end(&mut bytes) {
        return state_invalid(&error.to_string());
    }
    if bytes.len() as u64 > MAX_SWITCH_BYTES {
        return state_invalid("the file is too large");
    }
    let Ok(document) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return state_invalid("it is not valid JSON");
    };
    if document.get("version").and_then(serde_json::Value::as_u64) != Some(1) {
        return state_invalid("its version is not 1");
    }
    match document.get("enabled") {
        Some(serde_json::Value::Bool(true)) => FreeFormSwitch::On,
        Some(serde_json::Value::Bool(false)) => FreeFormSwitch::Off,
        _ => state_invalid("`enabled` is not true or false"),
    }
}

/// Writes the switch with a temporary file and a rename. A file that cannot be used is
/// replaced, since turning the CSS off or on again is how the person repairs it.
pub fn write_free_form_switch(store_dir: &Path, enabled: bool) -> crate::Result<()> {
    let path = store_dir.join(FREE_FORM_SWITCH_FILE);
    let io = |source| crate::Error::Io {
        path: path.clone(),
        source,
    };
    fs::create_dir_all(store_dir).map_err(io)?;
    let text = format!("{{ \"version\": 1, \"enabled\": {enabled} }}\n");
    let temporary = store_dir.join(format!(
        ".{FREE_FORM_SWITCH_FILE}.{}.tmp",
        uuid::Uuid::new_v4()
    ));
    fs::write(&temporary, text).map_err(io)?;
    fs::rename(&temporary, &path).map_err(|error| {
        let _ = fs::remove_file(&temporary);
        io(error)
    })
}

/// What the renderer receives for the free-form stylesheet: never the raw file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
pub struct FreeFormCssLoad {
    /// The switch is on for this device.
    pub enabled: bool,
    /// The serialized stylesheet, without the `user-override` wrapper. Empty when nothing applies.
    pub css: String,
    pub diagnostics: Vec<CssDiagnostic>,
    /// The new text was refused as a whole (section 15), so a stylesheet already applied stays.
    pub keep_previous: bool,
}

impl FreeFormCssLoad {
    fn nothing(enabled: bool, diagnostics: Vec<CssDiagnostic>) -> Self {
        Self {
            enabled,
            css: String::new(),
            diagnostics,
            keep_previous: false,
        }
    }
}

/// Loads the vault's stylesheet when this device's switch is on (sections 11, 12, 15). A
/// missing or off switch applies nothing whatever the file holds, and the file is not read.
/// A file that cannot be read now (placeholder, invalid UTF-8) is an error, not an empty
/// stylesheet, so the caller keeps what it applied before.
pub fn load_free_form_css(
    vault_root: &Path,
    store_dir: Option<&Path>,
) -> crate::Result<FreeFormCssLoad> {
    match read_free_form_switch(store_dir) {
        FreeFormSwitch::Off => return Ok(FreeFormCssLoad::nothing(false, Vec::new())),
        FreeFormSwitch::Invalid(problem) => {
            return Ok(FreeFormCssLoad::nothing(false, vec![problem]));
        }
        FreeFormSwitch::On => {}
    }
    let path = vault_root.join(FREE_FORM_STYLESHEET_PATH);
    let io = |source| crate::Error::Io {
        path: path.clone(),
        source,
    };
    let file = match fs::File::open(&path) {
        Ok(file) => file,
        // An absent file means nothing to apply and no diagnostic (section 10).
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(FreeFormCssLoad::nothing(true, Vec::new()));
        }
        Err(error) => return Err(io(error)),
    };
    let mut bytes = Vec::new();
    file.take(MAX_FREE_FORM_CSS_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(io)?;
    if bytes.len() > MAX_FREE_FORM_CSS_BYTES {
        return Ok(FreeFormCssLoad {
            enabled: true,
            css: String::new(),
            diagnostics: vec![too_large()],
            keep_previous: true,
        });
    }
    let source = String::from_utf8(bytes)
        .map_err(|_| crate::Error::InvalidEncoding(FREE_FORM_STYLESHEET_PATH.to_owned()))?;
    let read = read_free_form_css(&source);
    Ok(FreeFormCssLoad {
        enabled: true,
        css: read.css,
        diagnostics: read.diagnostics,
        keep_previous: false,
    })
}

#[cfg(test)]
mod tests {
    use super::read_free_form_css;

    fn codes(css: &str) -> Vec<String> {
        read_free_form_css(css)
            .diagnostics
            .into_iter()
            .map(|diagnostic| diagnostic.code)
            .collect()
    }

    #[test]
    fn skips_an_oversized_stylesheet_whole() {
        let css = format!(".item {{ color: red; }}{}", " ".repeat(256 * 1024));
        let loaded = read_free_form_css(&css);

        assert!(loaded.css.is_empty());
        assert_eq!(codes(&css), ["css.too_large"]);
    }

    #[test]
    fn accepts_a_stylesheet_at_the_byte_limit() {
        let mut css = String::from(".item { color: red; }");
        css.push_str(&" ".repeat(256 * 1024 - css.len()));

        let loaded = read_free_form_css(&css);

        assert_eq!(css.len(), 256 * 1024);
        assert!(loaded.css.contains(".item"));
        assert!(loaded.diagnostics.is_empty());
    }

    #[test]
    fn handles_empty_input_and_a_utf8_bom() {
        let empty = read_free_form_css("");
        assert!(empty.css.is_empty());
        assert!(empty.diagnostics.is_empty());

        let with_bom = read_free_form_css("\u{feff}.item { color: red; }");
        assert!(with_bom.css.contains(".item"));
        assert!(!with_bom.css.contains('\u{feff}'));
        assert!(with_bom.diagnostics.is_empty());
    }

    #[test]
    fn preserves_unicode_and_reports_crlf_lines() {
        let loaded = read_free_form_css(
            ".item { content: \"café 雪\"; }\r\n@media (min-width: 1px);\r\n.entry { color: blue; }",
        );

        assert!(loaded.css.contains("café 雪"));
        assert!(loaded.css.contains(".entry"));
        let malformed = loaded
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == "css.parse_error")
            .expect("malformed rule diagnostic");
        assert_eq!(malformed.line, Some(2));
    }

    #[test]
    fn drops_blocked_at_rules_and_keeps_allowed_rules() {
        let loaded = read_free_form_css(
            r#"@import url("https://example.test/theme.css");
@namespace svg url("https://example.test/svg");
@media (min-width: 1px) { .item { color: red; } }
@supports (display: grid) { .entry { display: grid; } }
@starting-style { .topic { opacity: 0; } }"#,
        );

        assert!(!loaded.css.contains("@import"));
        assert!(!loaded.css.contains("@namespace"));
        assert!(loaded.css.contains("@starting-style"));
        assert!(loaded.css.contains(".item"));
        assert!(loaded.css.contains(".entry"));
        assert_eq!(
            loaded
                .diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.code == "css.blocked_at_rule")
                .count(),
            2
        );
    }

    #[test]
    fn permits_data_and_theme_asset_urls_but_drops_other_addresses() {
        let loaded = read_free_form_css(
            r#".data { background-image: url("data:image/png;base64,AA=="); }
.asset { background-image: url("free-form/texture.png"); }
.remote { background-image: url("https://example.test/image.png"); }
.parent { background-image: url("../image.png"); }
.absolute { background-image: url("//example.test/image.png"); }
.file { background-image: url("file:///tmp/image.png"); }
.windows { background-image: url("C:/private.png"); }
.unc { background-image: url("\\\\server\\share.png"); }
.rooted { background-image: url("/tmp/image.png"); }
.encoded-parent { background-image: url("free-form/%2e%2e/private.png"); }
.wrong-data { background-image: url("data:text/plain,not-an-image"); }
:root { --external-image: url("https://example.test/custom-property.png"); }"#,
        );

        assert!(loaded.css.contains("data:image/png"));
        assert!(loaded.css.contains("free-form/texture.png"));
        for blocked in [
            "https://example.test/image.png",
            "../image.png",
            "//example.test/image.png",
            "file:///tmp/image.png",
            "C:/private.png",
            r"\\\\server\\share.png",
            "/tmp/image.png",
            "free-form/%2e%2e/private.png",
            "data:text/plain,not-an-image",
            "https://example.test/custom-property.png",
        ] {
            assert!(
                !loaded.css.contains(blocked),
                "serialized CSS retained {blocked}"
            );
        }
        assert_eq!(
            loaded
                .diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.code == "css.blocked_url")
                .count(),
            10
        );
    }

    #[test]
    fn decodes_escaped_url_functions_and_rejects_dynamic_addresses() {
        let loaded = read_free_form_css(
            r#".escaped { background-image: u\72l("https://example.test/a.png"); }
.variable { background-image: url(var(--asset)); }
.variable-set { background-image: image-set(var(--asset) 1x); }
.environment { background-image: image-set(env(asset) 1x); }
.attribute { background-image: image-set(attr(data-source) 1x); }
.cross-fade { background-image: cross-fade(env(asset), url("free-form/safe.png")); }
.image-function { background-image: image(attr(data-source)); }
.remote-set { background-image: image-set("https://example.test/image.png" 1x); }
.literal { background-image: image-set("free-form/a.png" 1x); }"#,
        );

        assert!(!loaded.css.contains("https://example.test/a.png"));
        assert!(!loaded.css.contains("url(var(--asset))"));
        assert!(!loaded.css.contains("image-set(var(--asset)"));
        assert!(!loaded.css.contains("env(asset)"));
        assert!(!loaded.css.contains("attr(data-source)"));
        assert!(!loaded.css.contains("https://example.test/image.png"));
        assert!(loaded.css.contains("free-form/a.png"));
        assert_eq!(
            loaded
                .diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.code == "css.blocked_url")
                .count(),
            8
        );
    }

    #[test]
    fn validates_every_font_face_source() {
        let loaded = read_free_form_css(
            r#"@font-face { font-family: item; src: local("Alpha"); }
@font-face { font-family: entry; src: url("data:font/woff2;base64,AA=="); }
@font-face { font-family: topic; src: url("free-form/font.woff2") format("woff2"); }
@font-face { font-family: owner; src: url("https://example.test/font.woff2"); }
@font-face { font-family: group; src: local("Alpha"), url("../font.woff2"); }
@font-face { font-family: status; src: url("data:image/png;base64,AA=="); }
@font-face { font-family: owner; src: url(var(--font-source)); }"#,
        );

        assert_eq!(
            loaded.css.matches("@font-face").count(),
            3,
            "CSS: {}; diagnostics: {:?}",
            loaded.css,
            loaded.diagnostics
        );
        assert!(loaded.css.contains("local(\"Alpha\")"));
        assert!(loaded.css.contains("data:font/woff2"));
        assert!(loaded.css.contains("free-form/font.woff2"));
        assert_eq!(
            loaded
                .diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.code == "css.blocked_at_rule")
                .count(),
            4,
            "diagnostics: {:?}",
            loaded.diagnostics
        );
    }

    #[test]
    fn drops_a_malformed_rule_and_reports_its_line() {
        let loaded = read_free_form_css("@media (min-width: 1px);\n.valid { color: blue; }");

        assert!(!loaded.css.contains("@media"));
        assert!(loaded.css.contains(".valid"));
        let diagnostic = loaded
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == "css.parse_error")
            .expect("malformed rule diagnostic");
        assert_eq!(diagnostic.line, Some(1));
    }

    #[test]
    fn drops_a_malformed_font_face_with_a_parse_diagnostic() {
        let loaded = read_free_form_css(
            "@font-face { font-family: item; src: url(\"free-form/font.woff2\"); invalid declaration; }\n.valid { color: blue; }",
        );

        assert!(!loaded.css.contains("@font-face"));
        assert!(loaded.css.contains(".valid"));
        assert!(
            loaded
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "css.parse_error")
        );
    }

    #[test]
    fn ignores_charset_without_a_diagnostic() {
        let loaded = read_free_form_css("@charset \"UTF-8\"; .item { color: red; }");

        assert!(!loaded.css.contains("@charset"));
        assert!(loaded.css.contains(".item"));
        assert!(loaded.diagnostics.is_empty());
    }

    #[test]
    fn keeps_declarations_in_nested_at_rules() {
        let loaded =
            read_free_form_css(".item { @media (min-width: 1px) { color: red; } color: blue; }");

        assert!(loaded.css.contains("@media (min-width: 1px)"));
        assert!(loaded.css.contains("color: red"));
        assert!(loaded.css.contains("color: blue"));
        assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
    }

    #[test]
    fn keeps_other_at_rules_but_scans_their_addresses() {
        let loaded = read_free_form_css(
            "@page { margin: 1in; }\n@view-transition { navigation: auto; }\n@counter-style item { symbols: url(\"https://example.test/a.png\"); system: cyclic; }\n@supports (background: url(https://example.test/a.png)) { .entry { color: red; } }",
        );

        assert!(loaded.css.contains("@page"));
        assert!(loaded.css.contains("@view-transition"));
        assert!(!loaded.css.contains("example.test"));
        assert!(loaded.css.contains("system: cyclic"));
        assert_eq!(
            codes_of(&loaded),
            ["css.blocked_url", "css.blocked_at_rule"]
        );
    }

    #[test]
    fn a_rule_that_does_not_parse_drops_alone() {
        let loaded = read_free_form_css(
            ".one { color: red; }\n@media (min-width: 1px);\n.two { color: blue; }\n.three { color: green; ??? }\n.four { color: black; }",
        );

        for kept in [".one", ".two", ".three", ".four"] {
            assert!(loaded.css.contains(kept), "dropped {kept}: {}", loaded.css);
        }
        assert!(!loaded.css.contains("@media"));
    }

    fn codes_of(loaded: &super::FreeFormCss) -> Vec<&str> {
        loaded.diagnostics.iter().map(|d| d.code.as_str()).collect()
    }

    mod switch {
        use super::super::{
            FREE_FORM_STYLESHEET_PATH, FREE_FORM_SWITCH_FILE, FreeFormSwitch, load_free_form_css,
            read_free_form_switch, write_free_form_switch,
        };
        use std::fs;

        struct Fixture {
            vault: tempfile::TempDir,
            store: tempfile::TempDir,
        }

        fn fixture(stylesheet: Option<&[u8]>, switch: Option<&str>) -> Fixture {
            let fixture = Fixture {
                vault: tempfile::tempdir().unwrap(),
                store: tempfile::tempdir().unwrap(),
            };
            if let Some(bytes) = stylesheet {
                let path = fixture.vault.path().join(FREE_FORM_STYLESHEET_PATH);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, bytes).unwrap();
            }
            if let Some(text) = switch {
                fs::write(fixture.store.path().join(FREE_FORM_SWITCH_FILE), text).unwrap();
            }
            fixture
        }

        fn load(fixture: &Fixture) -> super::super::FreeFormCssLoad {
            load_free_form_css(fixture.vault.path(), Some(fixture.store.path())).unwrap()
        }

        const SHEET: &[u8] = b".item { color: red; }";

        #[test]
        fn a_missing_or_off_switch_applies_nothing_whatever_the_file_holds() {
            for switch in [None, Some(r#"{ "version": 1, "enabled": false }"#)] {
                let loaded = load(&fixture(Some(SHEET), switch));
                assert!(!loaded.enabled);
                assert!(loaded.css.is_empty());
                assert!(loaded.diagnostics.is_empty());
            }
            let fixture = fixture(Some(SHEET), None);
            assert!(
                load_free_form_css(fixture.vault.path(), None)
                    .unwrap()
                    .css
                    .is_empty()
            );
        }

        #[test]
        fn an_invalid_switch_keeps_the_css_off_with_one_error() {
            for text in [
                "not json",
                r#"{ "version": 2, "enabled": true }"#,
                r#"{ "enabled": true }"#,
                r#"{ "version": 1, "enabled": "yes" }"#,
                "[]",
            ] {
                let fixture = fixture(Some(SHEET), Some(text));
                assert!(matches!(
                    read_free_form_switch(Some(fixture.store.path())),
                    FreeFormSwitch::Invalid(_)
                ));
                let loaded = load(&fixture);
                assert!(!loaded.enabled && loaded.css.is_empty(), "{text}");
                assert_eq!(loaded.diagnostics.len(), 1);
                assert_eq!(loaded.diagnostics[0].code, "css.state_invalid");
            }
        }

        #[test]
        fn an_on_switch_applies_the_serialized_file_and_an_absent_file_is_silent() {
            let on = Some(r#"{ "version": 1, "enabled": true }"#);
            let loaded = load(&fixture(Some(SHEET), on));
            assert!(loaded.enabled && !loaded.keep_previous);
            assert!(loaded.css.contains(".item"));

            let absent = load(&fixture(None, on));
            assert!(absent.enabled && absent.css.is_empty() && absent.diagnostics.is_empty());
        }

        #[test]
        fn an_oversized_file_is_skipped_whole_and_asks_to_keep_the_previous_version() {
            let big = vec![b' '; 256 * 1024 + 1];
            let loaded = load(&fixture(
                Some(&big),
                Some(r#"{ "version": 1, "enabled": true }"#),
            ));
            assert!(loaded.keep_previous && loaded.css.is_empty());
            assert_eq!(loaded.diagnostics[0].code, "css.too_large");
        }

        #[test]
        fn a_file_that_cannot_be_read_is_an_error_not_an_empty_stylesheet() {
            let fixture = fixture(
                Some(&[0xff, 0xfe, b'{']),
                Some(r#"{ "version": 1, "enabled": true }"#),
            );
            assert!(load_free_form_css(fixture.vault.path(), Some(fixture.store.path())).is_err());
        }

        #[test]
        fn the_switch_round_trips_and_leaves_no_temporary_file() {
            let store = tempfile::tempdir().unwrap();
            assert_eq!(
                read_free_form_switch(Some(store.path())),
                FreeFormSwitch::Off
            );
            write_free_form_switch(store.path(), true).unwrap();
            assert_eq!(
                read_free_form_switch(Some(store.path())),
                FreeFormSwitch::On
            );
            write_free_form_switch(store.path(), false).unwrap();
            assert_eq!(
                read_free_form_switch(Some(store.path())),
                FreeFormSwitch::Off
            );
            let names: Vec<_> = fs::read_dir(store.path())
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            assert_eq!(names, [FREE_FORM_SWITCH_FILE]);

            // Turning it on again repairs an unusable file.
            fs::write(store.path().join(FREE_FORM_SWITCH_FILE), "garbage").unwrap();
            write_free_form_switch(store.path(), true).unwrap();
            assert_eq!(
                read_free_form_switch(Some(store.path())),
                FreeFormSwitch::On
            );
        }
    }
}
