//! Visual rules from `.notes-app/rules/*.toml` (W3).
//!
//! A `[[style]]` entry names a condition in the Stage 3 expression grammar and typed visual
//! tokens to set on notes, blocks, rows, cards, or nodes. Files load in filename order and
//! later matching entries override individual tokens (W3). The same files may also hold
//! `[[derive]]` entries (6.2, `derivations.rs`) and `[[morph]]` entries (D114); this loader
//! reads neither, and [`read_rule_files`] is the shared way to walk the files in order.
//!
//! The app names no rule or property. Style token names are a closed set, and values are
//! literals from the rule file, never text from a note or raw CSS declarations.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::formula::{
    FormulaData, FormulaDiagnostic, FormulaEngine, FormulaProgram, FormulaSeverity, FormulaValue,
};

/// The folder that holds rule files, relative to the vault root.
pub const RULES_DIR: &str = ".notes-app/rules";

/// Largest rule file read, matching the derivation loader.
const MAX_RULE_FILE_BYTES: usize = 1_048_576;

#[derive(Debug)]
pub(crate) enum RuleFileReadError {
    TooLarge,
    Io(io::Error),
}

/// Reads at most one byte past the rule-file limit before rejecting an oversized file.
pub(crate) fn read_bounded_rule_text(
    reader: &mut impl Read,
) -> std::result::Result<String, RuleFileReadError> {
    let mut bytes = Vec::with_capacity(8192);
    reader
        .take((MAX_RULE_FILE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(RuleFileReadError::Io)?;
    if bytes.len() > MAX_RULE_FILE_BYTES {
        return Err(RuleFileReadError::TooLarge);
    }
    String::from_utf8(bytes)
        .map_err(|error| RuleFileReadError::Io(io::Error::new(io::ErrorKind::InvalidData, error)))
}

fn read_rule_file(path: &Path) -> std::result::Result<String, RuleFileReadError> {
    let mut file = File::open(path).map_err(RuleFileReadError::Io)?;
    read_bounded_rule_text(&mut file)
}

/// Where a visual style may be applied (W3, Appendix B).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum RuleTarget {
    Note,
    Block,
    Row,
    Card,
    Node,
}

impl RuleTarget {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "note" => Some(Self::Note),
            "block" => Some(Self::Block),
            "row" => Some(Self::Row),
            "card" => Some(Self::Card),
            "node" => Some(Self::Node),
            _ => None,
        }
    }
}

/// Values emitted from the app's closed visual rule token set.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct RuleStyleTokens {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub accent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub surface: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub ink: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub border: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub badge_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub badge_icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub opacity: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub strikethrough: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub style_tag: Option<Vec<String>>,
}

impl RuleStyleTokens {
    fn is_empty(&self) -> bool {
        self.accent.is_none()
            && self.surface.is_none()
            && self.ink.is_none()
            && self.border.is_none()
            && self.badge_text.is_none()
            && self.badge_icon.is_none()
            && self.opacity.is_none()
            && self.strikethrough.is_none()
            && self.style_tag.is_none()
    }

    fn overlay(&mut self, later: &Self) {
        if later.accent.is_some() {
            self.accent.clone_from(&later.accent);
        }
        if later.surface.is_some() {
            self.surface.clone_from(&later.surface);
        }
        if later.ink.is_some() {
            self.ink.clone_from(&later.ink);
        }
        if later.border.is_some() {
            self.border.clone_from(&later.border);
        }
        if later.badge_text.is_some() {
            self.badge_text.clone_from(&later.badge_text);
        }
        if later.badge_icon.is_some() {
            self.badge_icon.clone_from(&later.badge_icon);
        }
        if later.opacity.is_some() {
            self.opacity = later.opacity;
        }
        if later.strikethrough.is_some() {
            self.strikethrough = later.strikethrough;
        }
    }
}

fn safe_style_text(value: &str) -> bool {
    let folded = value.to_ascii_lowercase();
    !value.trim().is_empty()
        && value.len() <= 256
        && !value.chars().any(char::is_control)
        && !value
            .chars()
            .any(|character| matches!(character, ';' | '{' | '}' | '\\'))
        && !folded.contains("url(")
        && !folded.contains("expression(")
        && !folded.contains("!important")
}

fn valid_style_tag(tag: &str) -> bool {
    let mut bytes = tag.bytes();
    matches!(bytes.next(), Some(first) if first.is_ascii_lowercase())
        && bytes.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && tag.len() <= 32
}

/// One style descriptor for a target, after rule evaluation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct RuleStyleDescriptor {
    pub target: RuleTarget,
    pub set: RuleStyleTokens,
}

/// One loaded `[[style]]` entry.
#[derive(Debug, Clone)]
pub struct VisualRule {
    pub id: String,
    pub when: String,
    pub set: RuleStyleTokens,
    pub target: RuleTarget,
    /// Vault-relative path of the file, with forward slashes.
    pub path: String,
    /// 1-based line of the entry's `[[style]]` header.
    pub line: u32,
    /// Position in load order: file order, then order within the file.
    pub order: usize,
    pub program: FormulaProgram,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleDiagnostic {
    pub code: String,
    pub message: String,
    pub rule_id: Option<String>,
    pub path: Option<String>,
    pub line: Option<u32>,
}

fn diagnostic(
    path: Option<&str>,
    line: Option<u32>,
    code: &str,
    message: impl Into<String>,
    rule_id: Option<&str>,
) -> RuleDiagnostic {
    RuleDiagnostic {
        code: code.into(),
        message: message.into(),
        rule_id: rule_id.map(str::to_string),
        path: path.map(str::to_string),
        line,
    }
}

/// One rule file that parsed as TOML, in load order.
#[derive(Debug, Clone)]
pub struct RuleFile {
    /// Vault-relative path with forward slashes.
    pub path: String,
    pub contents: String,
    pub document: toml::Value,
}

impl RuleFile {
    /// 1-based lines of each `[[name]]` header, in file order, so the n-th entry of an
    /// array of tables can be reported at its own header.
    pub fn table_lines(&self, name: &str) -> Vec<u32> {
        let header = format!("[[{name}]]");
        self.contents
            .lines()
            .enumerate()
            .filter_map(|(index, line)| {
                let line = line.strip_prefix('\u{feff}').unwrap_or(line).trim();
                let rest = line.strip_prefix(&header)?;
                let rest = rest.trim_start();
                (rest.is_empty() || rest.starts_with('#'))
                    .then(|| u32::try_from(index + 1).unwrap_or(u32::MAX))
            })
            .collect()
    }
}

fn line_at(contents: &str, offset: usize) -> u32 {
    contents
        .get(..offset.min(contents.len()))
        .unwrap_or_default()
        .bytes()
        .filter(|byte| *byte == b'\n')
        .count()
        .saturating_add(1)
        .try_into()
        .unwrap_or(u32::MAX)
}

/// Reads every `.toml` file in `.notes-app/rules` in filename order. A file that cannot be
/// read, is over the size limit, or does not parse is reported once and skipped; the rest
/// still load. A missing folder is not an error.
pub fn read_rule_files(root: &Path) -> (Vec<RuleFile>, Vec<RuleDiagnostic>) {
    let directory = root.join(RULES_DIR);
    let entries = match fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return (Vec::new(), Vec::new());
        }
        Err(error) => {
            return (
                Vec::new(),
                vec![diagnostic(
                    Some(RULES_DIR),
                    None,
                    "rules_unreadable",
                    format!("Could not read {RULES_DIR}: {error}"),
                    None,
                )],
            );
        }
    };
    let mut paths = entries
        .filter_map(std::result::Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && path.extension().is_some_and(|ext| ext == "toml"))
        .collect::<Vec<_>>();
    // Filename order is byte order of the name, so `10-a.toml` loads before `9-b.toml`.
    paths.sort_by(|a, b| a.file_name().cmp(&b.file_name()));

    let mut files = Vec::new();
    let mut diagnostics = Vec::new();
    for path in paths {
        let relative = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let contents = match read_rule_file(&path) {
            Ok(contents) => contents,
            Err(RuleFileReadError::TooLarge) => {
                diagnostics.push(diagnostic(
                    Some(&relative),
                    None,
                    "rules_size_limit",
                    format!("{relative} exceeds the 1 MiB rule file limit."),
                    None,
                ));
                continue;
            }
            Err(RuleFileReadError::Io(error)) => {
                diagnostics.push(diagnostic(
                    Some(&relative),
                    None,
                    "rules_unreadable",
                    format!("Could not read {relative}: {error}"),
                    None,
                ));
                continue;
            }
        };
        match toml::from_str::<toml::Value>(&contents) {
            Ok(document) => files.push(RuleFile {
                path: relative,
                contents,
                document,
            }),
            Err(error) => {
                let line = error.span().map(|span| line_at(&contents, span.start));
                diagnostics.push(diagnostic(
                    Some(&relative),
                    line,
                    "rules_invalid_toml",
                    format!("Could not parse {relative}: {error}"),
                    None,
                ));
            }
        }
    }
    (files, diagnostics)
}

/// The typed style descriptors of one item, and evaluation problems.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
pub struct RuleEvaluation {
    pub styles: Vec<RuleStyleDescriptor>,
    pub diagnostics: Vec<FormulaDiagnostic>,
}

impl RuleEvaluation {
    fn warn(&mut self, rule: &VisualRule, problem: &str) {
        self.diagnostics.push(FormulaDiagnostic {
            code: "rule_evaluation_failed".into(),
            message: format!(
                "Rule '{}' ({} line {}) did not apply: {problem}",
                rule.id, rule.path, rule.line
            ),
            severity: FormulaSeverity::Warning,
        });
    }

    fn warn_style_tag_limit(&mut self, rule: &VisualRule) {
        self.diagnostics.push(FormulaDiagnostic {
            code: "rule_style_tag_limit".into(),
            message: format!(
                "Style '{}' ({} line {}) exceeds the 8 style_tag limit; extra tags were ignored.",
                rule.id, rule.path, rule.line
            ),
            severity: FormulaSeverity::Warning,
        });
    }

    /// The final token set for `target`, if any rule matched it.
    pub fn for_target(&self, target: RuleTarget) -> Option<&RuleStyleTokens> {
        self.styles
            .iter()
            .find(|style| style.target == target)
            .map(|style| &style.set)
    }
}

/// The visual rules of a vault, in load order.
#[derive(Debug, Clone, Default)]
pub struct RuleRegistry {
    pub rules: Vec<VisualRule>,
    pub diagnostics: Vec<RuleDiagnostic>,
}

impl RuleRegistry {
    pub fn load(root: &Path) -> Self {
        let (files, diagnostics) = read_rule_files(root);
        let predicates = crate::predicates::PredicateRegistry::load(root).unwrap_or_default();
        let mut registry = Self {
            rules: Vec::new(),
            diagnostics,
        };
        let mut seen_ids = HashSet::new();
        for file in &files {
            registry.load_file(file, &predicates, &mut seen_ids);
        }
        registry
    }

    /// Rules that target the named visual surface, in load order.
    pub fn for_target(&self, target: RuleTarget) -> impl Iterator<Item = &VisualRule> {
        self.rules.iter().filter(move |rule| rule.target == target)
    }

    /// True when any rule reads `today()`, so its results can change at local midnight
    /// without any note changing.
    pub fn uses_today(&self) -> bool {
        self.rules.iter().any(|rule| rule.program.calls("today"))
    }

    /// One file-level warning per style that refers to unknown property keys.
    pub(crate) fn unknown_property_diagnostics(
        &self,
        known_properties: &BTreeSet<String>,
    ) -> Vec<RuleDiagnostic> {
        self.rules
            .iter()
            .filter_map(|rule| {
                let unknown = rule
                    .property_references()
                    .difference(known_properties)
                    .cloned()
                    .collect::<Vec<_>>();
                (!unknown.is_empty()).then(|| {
                    diagnostic(
                        Some(&rule.path),
                        Some(rule.line),
                        "style_unknown_property",
                        format!(
                            "Warning: Style '{}' refers to unknown property key(s): {}.",
                            rule.id,
                            unknown.join(", ")
                        ),
                        Some(&rule.id),
                    )
                })
            })
            .collect()
    }

    /// Evaluates every style for one note or block. Later matching styles override individual
    /// tokens; `style_tag` values accumulate.
    pub fn evaluate(&self, engine: &mut FormulaEngine, data: &FormulaData) -> RuleEvaluation {
        self.evaluate_with_known_properties(engine, data, None)
    }

    pub(crate) fn evaluate_with_known_properties(
        &self,
        engine: &mut FormulaEngine,
        data: &FormulaData,
        known_properties: Option<&BTreeSet<String>>,
    ) -> RuleEvaluation {
        let mut evaluation = RuleEvaluation::default();
        if self.rules.is_empty() {
            return evaluation;
        }
        let mut applying = Vec::new();
        for rule in &self.rules {
            if let Some(known_properties) = known_properties {
                let unknown = rule
                    .property_references()
                    .difference(known_properties)
                    .cloned()
                    .collect::<Vec<_>>();
                if !unknown.is_empty() {
                    evaluation.warn(
                        rule,
                        &format!("unknown property key(s): {}", unknown.join(", ")),
                    );
                    continue;
                }
            }
            let condition_id = format!("__rule_when_{}", rule.id);
            engine.insert_program(condition_id.clone(), rule.program.clone());
            let result = match engine.evaluate(&condition_id, data) {
                Ok(result) => result,
                Err(error) => {
                    evaluation.warn(rule, &error.to_string());
                    continue;
                }
            };
            // Info notes, such as a rollup over no tasks, are not failures.
            if let Some(problem) = result
                .diagnostics
                .iter()
                .find(|diagnostic| diagnostic.severity != FormulaSeverity::Info)
            {
                evaluation.warn(rule, &problem.message);
                continue;
            }
            match result.value {
                FormulaValue::Bool(true) => applying.push(rule),
                FormulaValue::Bool(false) | FormulaValue::Null => {}
                _ => evaluation.warn(rule, "the condition is not true or false"),
            }
        }
        let mut styles = BTreeMap::<RuleTarget, RuleStyleTokens>::new();
        let mut warned_tag_limit = HashSet::new();
        for rule in &applying {
            let style = styles.entry(rule.target).or_default();
            style.overlay(&rule.set);
            let mut tag_limit_reached = false;
            if let Some(tags) = &rule.set.style_tag {
                let accumulated = style.style_tag.get_or_insert_with(Vec::new);
                for tag in tags {
                    if accumulated.contains(tag) {
                        continue;
                    }
                    if accumulated.len() == 8 {
                        tag_limit_reached = true;
                    } else {
                        accumulated.push(tag.clone());
                    }
                }
            }
            if tag_limit_reached && warned_tag_limit.insert(rule.id.as_str()) {
                evaluation.warn_style_tag_limit(rule);
            }
        }
        evaluation.styles = styles
            .into_iter()
            .filter_map(|(target, set)| {
                (!set.is_empty()).then_some(RuleStyleDescriptor { target, set })
            })
            .collect();
        evaluation
    }

    fn load_file(
        &mut self,
        file: &RuleFile,
        predicates: &crate::predicates::PredicateRegistry,
        seen_ids: &mut HashSet<String>,
    ) {
        let path = file.path.as_str();
        if let Some(table) = file.document.as_table() {
            let unknown = table
                .keys()
                .filter(|key| !["style", "derive", "morph"].contains(&key.as_str()))
                .cloned()
                .collect::<Vec<_>>();
            if !unknown.is_empty() {
                self.diagnostics.push(diagnostic(
                    Some(path),
                    None,
                    "rules_unknown_section",
                    format!(
                        "Unknown section(s) in {path}: {}. Allowed sections are style, derive, and morph.",
                        unknown.join(", ")
                    ),
                    None,
                ));
            }
        }
        let Some(entries) = file.document.get("style") else {
            return;
        };
        let Some(entries) = entries.as_array() else {
            self.diagnostics.push(diagnostic(
                Some(path),
                None,
                "style_invalid_shape",
                format!("'style' in {path} must be an array of tables, written [[style]]."),
                None,
            ));
            return;
        };
        let lines = file.table_lines("style");
        for (index, entry) in entries.iter().enumerate() {
            let line = lines.get(index).copied().unwrap_or(1);
            if let Some(rule) = self.load_entry(entry, path, line, predicates, seen_ids) {
                self.rules.push(rule);
            }
        }
    }

    fn load_entry(
        &mut self,
        entry: &toml::Value,
        path: &str,
        line: u32,
        predicates: &crate::predicates::PredicateRegistry,
        seen_ids: &mut HashSet<String>,
    ) -> Option<VisualRule> {
        let mut report = |code: &str, message: String, id: Option<&str>| {
            self.diagnostics
                .push(diagnostic(Some(path), Some(line), code, message, id));
        };
        let Some(table) = entry.as_table() else {
            report(
                "style_invalid_shape",
                format!("A style in {path} must be a table."),
                None,
            );
            return None;
        };
        let id = table.get("id").and_then(toml::Value::as_str);
        let when = table.get("when").and_then(toml::Value::as_str);
        let target = table
            .get("target")
            .and_then(toml::Value::as_str)
            .and_then(RuleTarget::parse);
        let set = table.get("set").and_then(toml::Value::as_table);
        let (Some(id), Some(when), Some(target), Some(set)) = (id, when, target, set) else {
            report(
                "style_invalid_shape",
                format!(
                    "A style in {path} requires string 'id', string 'when', a known 'target', and table 'set'."
                ),
                id,
            );
            return None;
        };
        if id.trim().is_empty() {
            report(
                "style_invalid_shape",
                format!("A style in {path} needs a non-empty 'id'."),
                None,
            );
            return None;
        }
        let known = ["id", "when", "target", "set"];
        let unknown = table
            .keys()
            .filter(|key| !known.contains(&key.as_str()))
            .cloned()
            .collect::<Vec<_>>();
        if !unknown.is_empty() {
            report(
                "style_unknown_key",
                format!(
                    "Style '{id}' has unknown key(s): {}. Allowed keys are id, when, target, and set.",
                    unknown.join(", ")
                ),
                Some(id),
            );
            return None;
        }
        if set.is_empty() {
            report(
                "style_invalid_shape",
                format!("Style '{id}' needs at least one visual token in 'set'."),
                Some(id),
            );
            return None;
        }
        let mut style = RuleStyleTokens::default();
        for (token, value) in set {
            if token == "style_tag" {
                let mut tags = Vec::new();
                if let Some(tag) = value.as_str() {
                    if valid_style_tag(tag) {
                        tags.push(tag.to_string());
                    } else {
                        report(
                            "style_invalid_tag",
                            format!(
                                "Style '{id}' ignores an invalid style_tag value; names must match ^[a-z][a-z0-9-]{{0,31}}$."
                            ),
                            Some(id),
                        );
                    }
                } else if let Some(values) = value.as_array() {
                    for value in values {
                        if let Some(tag) = value.as_str() {
                            if valid_style_tag(tag) {
                                tags.push(tag.to_string());
                            } else {
                                report(
                                    "style_invalid_tag",
                                    format!(
                                        "Style '{id}' ignores an invalid style_tag value; names must match ^[a-z][a-z0-9-]{{0,31}}$."
                                    ),
                                    Some(id),
                                );
                            }
                        } else {
                            report(
                                "style_invalid_tag",
                                format!(
                                    "Style '{id}' ignores a non-name style_tag value; names must match ^[a-z][a-z0-9-]{{0,31}}$."
                                ),
                                Some(id),
                            );
                        }
                    }
                } else {
                    report(
                        "style_invalid_tag",
                        format!(
                            "Style '{id}' ignores an invalid style_tag value; expected a name or an array of names."
                        ),
                        Some(id),
                    );
                }
                if !tags.is_empty() {
                    style.style_tag = Some(tags);
                }
                continue;
            }
            let mut invalid = || {
                report(
                    "style_invalid_token_value",
                    format!(
                        "Style '{id}' gives '{token}' a value of the wrong type or unsafe form."
                    ),
                    Some(id),
                );
            };
            match token.as_str() {
                "accent" | "surface" | "ink" | "border" | "badge_text" | "badge_icon" => {
                    let Some(value) = value.as_str().filter(|value| safe_style_text(value)) else {
                        invalid();
                        return None;
                    };
                    match token.as_str() {
                        "accent" => style.accent = Some(value.to_string()),
                        "surface" => style.surface = Some(value.to_string()),
                        "ink" => style.ink = Some(value.to_string()),
                        "border" => style.border = Some(value.to_string()),
                        "badge_text" => style.badge_text = Some(value.to_string()),
                        "badge_icon" => style.badge_icon = Some(value.to_string()),
                        _ => unreachable!(),
                    }
                }
                "opacity" => {
                    let number = value
                        .as_float()
                        .or_else(|| value.as_integer().map(|integer| integer as f64));
                    let Some(number) =
                        number.filter(|number| number.is_finite() && (0.0..=1.0).contains(number))
                    else {
                        invalid();
                        return None;
                    };
                    style.opacity = Some(number);
                }
                "strikethrough" => {
                    let Some(value) = value.as_bool() else {
                        invalid();
                        return None;
                    };
                    style.strikethrough = Some(value);
                }
                _ => {
                    report(
                        "style_unknown_token",
                        format!("Style '{id}' sets unknown token '{token}'."),
                        Some(id),
                    );
                    return None;
                }
            }
        }
        if !seen_ids.insert(id.to_string()) {
            report(
                "style_duplicate_id",
                format!(
                    "Style ID '{id}' is declared more than once; the first declaration is used."
                ),
                Some(id),
            );
            return None;
        }
        let program = match FormulaProgram::compile(when) {
            Ok(program) => program,
            Err(error) => {
                report(
                    "style_invalid_expression",
                    format!("Style '{id}' could not compile: {error}"),
                    Some(id),
                );
                return None;
            }
        };
        let unavailable = program
            .relation_references()
            .predicates
            .into_iter()
            .filter(|predicate| !predicates.definitions.contains_key(predicate))
            .collect::<Vec<_>>();
        if !unavailable.is_empty() {
            report(
                "style_unavailable_name",
                format!(
                    "Style '{id}' refers to undeclared predicate(s): {}.",
                    unavailable.join(", ")
                ),
                Some(id),
            );
            return None;
        }
        let order = self.rules.len();
        Some(VisualRule {
            id: id.to_string(),
            when: when.to_string(),
            set: style,
            target,
            path: path.to_string(),
            line,
            order,
            program,
        })
    }
}

impl VisualRule {
    fn property_references(&self) -> BTreeSet<String> {
        let mut properties = self.program.referenced_properties();
        properties.extend(
            self.program
                .relation_references()
                .nearest_properties
                .into_iter()
                .map(|(_, property)| property),
        );
        properties
    }
}

/// Reports property references in declared morph conditions against the vault's known keys.
pub(crate) fn unknown_morph_property_diagnostics(
    root: &Path,
    known_properties: &BTreeSet<String>,
) -> Vec<RuleDiagnostic> {
    let (files, _) = read_rule_files(root);
    let mut diagnostics = Vec::new();
    for file in files {
        let Some(morphs) = file.document.get("morph").and_then(toml::Value::as_array) else {
            continue;
        };
        let lines = file.table_lines("morph");
        for (index, entry) in morphs.iter().enumerate() {
            let Some(table) = entry.as_table() else {
                continue;
            };
            let Some(id) = table.get("id").and_then(toml::Value::as_str) else {
                continue;
            };
            let Some(source) = table.get("when").and_then(toml::Value::as_str) else {
                continue;
            };
            let Ok(program) = FormulaProgram::compile(source) else {
                continue;
            };
            let mut references = program.referenced_properties();
            references.extend(
                program
                    .relation_references()
                    .nearest_properties
                    .into_iter()
                    .map(|(_, property)| property),
            );
            let unknown = references
                .difference(known_properties)
                .cloned()
                .collect::<Vec<_>>();
            if !unknown.is_empty() {
                diagnostics.push(diagnostic(
                    Some(&file.path),
                    Some(lines.get(index).copied().unwrap_or(1)),
                    "morph_unknown_property",
                    format!(
                        "Warning: Morph '{id}' refers to unknown property key(s): {}.",
                        unknown.join(", ")
                    ),
                    Some(id),
                ));
            }
        }
    }
    diagnostics
}

#[cfg(test)]
mod tests {
    use super::*;

    struct CountingReader {
        remaining: usize,
        bytes_read: usize,
    }

    impl Read for CountingReader {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let count = buffer.len().min(self.remaining);
            buffer[..count].fill(b'x');
            self.remaining -= count;
            self.bytes_read += count;
            Ok(count)
        }
    }

    fn vault_with(files: &[(&str, &str)]) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        let rules = root.path().join(RULES_DIR);
        fs::create_dir_all(&rules).unwrap();
        for (name, contents) in files {
            fs::write(rules.join(name), contents).unwrap();
        }
        root
    }

    fn codes(registry: &RuleRegistry) -> Vec<&str> {
        registry
            .diagnostics
            .iter()
            .map(|issue| issue.code.as_str())
            .collect()
    }

    #[test]
    fn rule_text_reader_stops_at_one_byte_past_the_limit() {
        let mut reader = CountingReader {
            remaining: MAX_RULE_FILE_BYTES + 100,
            bytes_read: 0,
        };
        assert!(matches!(
            read_bounded_rule_text(&mut reader),
            Err(RuleFileReadError::TooLarge)
        ));
        assert_eq!(reader.bytes_read, MAX_RULE_FILE_BYTES + 1);
    }

    #[test]
    fn oversized_rule_files_are_reported_and_skipped() {
        let root = vault_with(&[("10-large.toml", "")]);
        fs::write(
            root.path().join(RULES_DIR).join("10-large.toml"),
            vec![b'x'; MAX_RULE_FILE_BYTES + 1],
        )
        .unwrap();
        let (files, diagnostics) = read_rule_files(root.path());
        assert!(files.is_empty());
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code, "rules_size_limit");
    }

    #[test]
    fn unknown_style_properties_warn_but_known_optional_properties_may_be_missing() {
        let root = vault_with(&[(
            "10-properties.toml",
            concat!(
                "[[style]]\nid = \"unknown\"\nwhen = 'property(\"statuz\") == \"Alpha\" and property(\"missing\") == \"Bravo\"'\ntarget = \"note\"\nset = { accent = \"red\" }\n\n",
                "[[style]]\nid = \"optional\"\nwhen = 'property(\"status\") == \"Alpha\"'\ntarget = \"note\"\nset = { accent = \"blue\" }\n",
            ),
        )]);
        let registry = RuleRegistry::load(root.path());
        let known = BTreeSet::from(["status".to_string()]);
        let mut engine = FormulaEngine::default();
        let result = registry.evaluate_with_known_properties(
            &mut engine,
            &FormulaData {
                entity_id: "item".into(),
                today: "2026-12-11".into(),
                ..FormulaData::default()
            },
            Some(&known),
        );

        assert!(result.styles.is_empty());
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].code, "rule_evaluation_failed");
        assert!(
            result.diagnostics[0]
                .message
                .contains("unknown property key(s): missing, statuz")
        );
        let file_diagnostics = registry.unknown_property_diagnostics(&known);
        assert_eq!(file_diagnostics.len(), 1);
        assert_eq!(file_diagnostics[0].code, "style_unknown_property");
        assert_eq!(
            file_diagnostics[0].path.as_deref(),
            Some(".notes-app/rules/10-properties.toml")
        );
        assert_eq!(file_diagnostics[0].line, Some(1));
        assert!(file_diagnostics[0].message.contains("missing, statuz"));
    }

    #[test]
    fn unknown_morph_properties_are_reported_on_the_rule_file() {
        let root = vault_with(&[(
            "10-morph.toml",
            "[[morph]]\nid = 'item-morph'\nwhen = 'property(\"missing\") == \"Alpha\"'\nmorph = 'columns'\n",
        )]);
        let known = BTreeSet::from(["status".to_string()]);
        let diagnostics = unknown_morph_property_diagnostics(root.path(), &known);

        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code, "morph_unknown_property");
        assert_eq!(
            diagnostics[0].path.as_deref(),
            Some(".notes-app/rules/10-morph.toml")
        );
        assert_eq!(diagnostics[0].line, Some(1));
        assert!(
            diagnostics[0]
                .message
                .contains("unknown property key(s): missing")
        );
    }

    fn data(properties: &[(&str, &str)], today: &str) -> FormulaData {
        FormulaData {
            entity_id: "Record.md".into(),
            properties: properties
                .iter()
                .map(|(key, value)| {
                    (
                        key.to_string(),
                        FormulaValue::from_json(&serde_json::Value::String(value.to_string())),
                    )
                })
                .collect(),
            today: today.into(),
            ..FormulaData::default()
        }
    }

    #[test]
    fn missing_folder_loads_nothing_and_reports_nothing() {
        let root = tempfile::tempdir().unwrap();
        let registry = RuleRegistry::load(root.path());
        assert!(registry.rules.is_empty());
        assert!(registry.diagnostics.is_empty());
    }

    #[test]
    fn loads_styles_in_filename_then_entry_order_with_exact_targets() {
        let root = vault_with(&[
            (
                "20-second.toml",
                r#"[[style]]
id = "c"
when = 'property("status") == "open"'
target = "node"
set = { accent = "red" }
"#,
            ),
            (
                "10-first.toml",
                r#"[[style]]
id = "a"
when = 'property("level") == "high"'
target = "card"
set = { accent = "blue" }

[[style]] # second
id = "b"
when = 'in_degree > 15'
target = "node"
set = { opacity = 0.5 }
"#,
            ),
            ("notes.txt", "[[style]]\nid = \"ignored\"\n"),
        ]);
        let registry = RuleRegistry::load(root.path());
        assert!(
            registry.diagnostics.is_empty(),
            "{:?}",
            registry.diagnostics
        );
        assert_eq!(
            registry
                .rules
                .iter()
                .map(|rule| rule.id.as_str())
                .collect::<Vec<_>>(),
            ["a", "b", "c"]
        );
        assert_eq!(
            registry
                .rules
                .iter()
                .map(|rule| rule.order)
                .collect::<Vec<_>>(),
            [0, 1, 2]
        );
        assert_eq!(registry.rules[0].path, ".notes-app/rules/10-first.toml");
        assert_eq!(registry.rules[1].line, 7);
        assert_eq!(registry.rules[0].target, RuleTarget::Card);
        assert_eq!(registry.rules[1].target, RuleTarget::Node);
        assert_eq!(
            registry
                .for_target(RuleTarget::Node)
                .map(|rule| rule.id.as_str())
                .collect::<Vec<_>>(),
            ["b", "c"]
        );
        assert_eq!(registry.for_target(RuleTarget::Note).count(), 0);
    }

    #[test]
    fn filename_order_is_byte_order_of_the_name() {
        let root = vault_with(&[
            (
                "9-b.toml",
                r#"[[style]]
id = "nine"
when = 'in_degree > 1'
target = "note"
set = { accent = "blue" }
"#,
            ),
            (
                "10-a.toml",
                r#"[[style]]
id = "ten"
when = 'in_degree > 1'
target = "note"
set = { accent = "red" }
"#,
            ),
        ]);
        let registry = RuleRegistry::load(root.path());
        assert_eq!(
            registry
                .rules
                .iter()
                .map(|rule| rule.id.as_str())
                .collect::<Vec<_>>(),
            ["ten", "nine"]
        );
    }

    #[test]
    fn derive_and_morph_entries_are_left_to_their_own_loaders() {
        let root = vault_with(&[(
            "mixed.toml",
            r#"[[derive]]
id = "d"
when = 'in_degree > 1'
set = { group = "Alpha" }

[[morph]]
id = "m"
when = 'property("group") == "Alpha"'
morph = "columns"

[[style]]
id = "s"
when = 'in_degree > 1'
target = "row"
set = { surface = "var(--surface)" }
"#,
        )]);
        let registry = RuleRegistry::load(root.path());
        assert!(
            registry.diagnostics.is_empty(),
            "{:?}",
            registry.diagnostics
        );
        assert_eq!(registry.rules.len(), 1);
        assert_eq!(registry.rules[0].id, "s");
        assert_eq!(registry.rules[0].line, 11);
    }

    #[test]
    fn old_rule_section_is_rejected_without_loading_legacy_attributes() {
        let root = vault_with(&[(
            "old.toml",
            r#"[[rule]]
id = "old"
when = '1 == 1'
set = { "data-level" = "high" }
"#,
        )]);
        let registry = RuleRegistry::load(root.path());
        assert!(registry.rules.is_empty());
        assert_eq!(codes(&registry), ["rules_unknown_section"]);
    }

    #[test]
    fn style_section_must_be_an_array_of_tables() {
        let root = vault_with(&[("bad.toml", "style = \"not an array of tables\"\n")]);
        let registry = RuleRegistry::load(root.path());
        assert!(registry.rules.is_empty());
        assert_eq!(codes(&registry), ["style_invalid_shape"]);
        assert_eq!(registry.diagnostics[0].line, None);
    }

    #[test]
    fn a_broken_file_is_reported_once_and_other_files_still_load() {
        let root = vault_with(&[
            ("10-broken.toml", "[[style]\nid = \"x\"\n"),
            (
                "20-good.toml",
                r#"[[style]]
id = "good"
when = 'in_degree > 1'
target = "block"
set = { border = "red" }
"#,
            ),
        ]);
        let registry = RuleRegistry::load(root.path());
        assert_eq!(codes(&registry), ["rules_invalid_toml"]);
        assert_eq!(
            registry.diagnostics[0].path.as_deref(),
            Some(".notes-app/rules/10-broken.toml")
        );
        assert_eq!(registry.diagnostics[0].line, Some(1));
        assert_eq!(registry.rules.len(), 1);
    }

    #[test]
    fn style_shapes_targets_keys_and_values_are_closed_and_typed() {
        let root = vault_with(&[(
            "rules.toml",
            concat!(
                "[[style]]\nid = \"no-set\"\nwhen = '1 == 1'\ntarget = \"note\"\n\n",
                "[[style]]\nid = \"bad-target\"\nwhen = '1 == 1'\ntarget = \"graph-node\"\nset = { accent = \"red\" }\n\n",
                "[[style]]\nid = \"bad-key\"\nwhen = '1 == 1'\ntarget = \"note\"\nset = { color = \"red\" }\n\n",
                "[[style]]\nid = \"bad-opacity\"\nwhen = '1 == 1'\ntarget = \"note\"\nset = { opacity = 2 }\n\n",
                "[[style]]\nid = \"bad-css\"\nwhen = '1 == 1'\ntarget = \"note\"\nset = { surface = \"red; color: blue\" }\n\n",
                "[[style]]\nid = \"extra\"\nwhen = '1 == 1'\ntarget = \"note\"\nset = { accent = \"red\" }\nextra = true\n\n",
                "[[style]]\nid = \"good\"\nwhen = '1 == 1'\ntarget = \"note\"\nset = { accent = \"var(--color-danger)\", strikethrough = true }\n",
            ),
        )]);
        let registry = RuleRegistry::load(root.path());
        assert_eq!(
            codes(&registry),
            [
                "style_invalid_shape",
                "style_invalid_shape",
                "style_unknown_token",
                "style_invalid_token_value",
                "style_invalid_token_value",
                "style_unknown_key",
            ]
        );
        assert_eq!(registry.rules.len(), 1);
        assert_eq!(registry.rules[0].id, "good");
    }

    #[test]
    fn duplicate_style_ids_and_unknown_top_level_sections_are_reported() {
        let root = vault_with(&[
            (
                "10-a.toml",
                r#"[[style]]
id = "same"
when = '1 == 1'
target = "note"
set = { accent = "red" }
"#,
            ),
            (
                "20-b.toml",
                r#"[[style]]
id = "same"
when = '1 == 1'
target = "row"
set = { ink = "blue" }

[unknown]
"#,
            ),
        ]);
        let registry = RuleRegistry::load(root.path());
        assert_eq!(
            codes(&registry),
            ["rules_unknown_section", "style_duplicate_id"]
        );
        assert_eq!(registry.rules.len(), 1);
    }

    #[test]
    fn expressions_compile_with_stage_3_grammar_and_never_sql() {
        let root = vault_with(&[(
            "rules.toml",
            concat!(
                "[[style]]\nid = \"sql\"\nwhen = 'SELECT * FROM notes'\ntarget = \"note\"\nset = { accent = \"red\" }\n\n",
                "[[style]]\nid = \"relation\"\nwhen = 'incoming_count(\"undeclared\") > 1'\ntarget = \"note\"\nset = { accent = \"red\" }\n\n",
                "[[style]]\nid = \"stale\"\nwhen = 'days_between(property(\"updated\"), today()) > 90'\ntarget = \"row\"\nset = { opacity = 0.5 }\n",
            ),
        )]);
        let registry = RuleRegistry::load(root.path());
        assert_eq!(
            codes(&registry),
            ["style_invalid_expression", "style_unavailable_name"]
        );
        assert_eq!(registry.rules.len(), 1);
        assert_eq!(registry.rules[0].id, "stale");
    }

    #[test]
    fn later_matching_styles_override_individual_tokens_in_file_order() {
        let root = vault_with(&[
            (
                "10-first.toml",
                r#"[[style]]
id = "open"
when = 'property("status") == "open"'
target = "card"
set = { accent = "blue", surface = "white", opacity = 0.8 }
"#,
            ),
            (
                "20-second.toml",
                r#"[[style]]
id = "also"
when = 'property("status") == "open"'
target = "card"
set = { accent = "red", strikethrough = true }

[[style]]
id = "closed"
when = 'property("status") == "closed"'
target = "card"
set = { accent = "gray" }
"#,
            ),
        ]);
        let registry = RuleRegistry::load(root.path());
        assert!(
            registry.diagnostics.is_empty(),
            "{:?}",
            registry.diagnostics
        );
        let mut engine = FormulaEngine::default();
        let result = registry.evaluate(&mut engine, &data(&[("status", "open")], "2026-12-11"));
        let card = result.for_target(RuleTarget::Card).unwrap();
        assert_eq!(card.accent.as_deref(), Some("red"));
        assert_eq!(card.surface.as_deref(), Some("white"));
        assert_eq!(card.opacity, Some(0.8));
        assert_eq!(card.strikethrough, Some(true));
        assert!(result.diagnostics.is_empty());

        let none = registry.evaluate(&mut engine, &data(&[("status", "other")], "2026-12-11"));
        assert!(none.styles.is_empty());
    }

    #[test]
    fn style_tag_names_are_validated_without_dropping_the_other_tokens() {
        let root = vault_with(&[(
            "rules.toml",
            concat!(
                "[[style]]\nid = \"array\"\nwhen = '1 == 1'\ntarget = \"node\"\n",
                "set = { accent = \"red\", style_tag = [\"a\", \"a1-b\", \"Upper\", \"1start\", \"bad_name\", \"abcdefghijklmnopqrstuvwxyzabcdefg\"] }\n\n",
                "[[style]]\nid = \"single\"\nwhen = '1 == 1'\ntarget = \"row\"\n",
                "set = { style_tag = \"single\" }\n",
            ),
        )]);
        let registry = RuleRegistry::load(root.path());
        assert_eq!(registry.rules.len(), 2);
        assert_eq!(
            registry
                .diagnostics
                .iter()
                .map(|diagnostic| diagnostic.code.as_str())
                .collect::<Vec<_>>(),
            [
                "style_invalid_tag",
                "style_invalid_tag",
                "style_invalid_tag",
                "style_invalid_tag"
            ]
        );
        assert!(registry.diagnostics.iter().all(|diagnostic| {
            diagnostic.path.as_deref() == Some(".notes-app/rules/rules.toml")
                && diagnostic.line == Some(1)
        }));

        let mut engine = FormulaEngine::default();
        let result = registry.evaluate(&mut engine, &data(&[], "2026-12-11"));
        let node = result.for_target(RuleTarget::Node).unwrap();
        assert_eq!(node.accent.as_deref(), Some("red"));
        assert_eq!(
            node.style_tag.as_deref(),
            Some(["a".to_string(), "a1-b".to_string()].as_slice())
        );
        assert_eq!(
            result
                .for_target(RuleTarget::Row)
                .unwrap()
                .style_tag
                .as_deref(),
            Some(["single".to_string()].as_slice())
        );
    }

    #[test]
    fn style_tags_handle_crlf_unicode_names_and_empty_arrays() {
        let source = concat!(
            "[[style]]\r\n",
            "id = \"note\"\r\n",
            "when = '1 == 1'\r\n",
            "target = \"note\"\r\n",
            "set = { accent = \"red\", style_tag = [\"alpha\", \"éclair\"] }\r\n\r\n",
            "[[style]]\r\n",
            "id = \"empty\"\r\n",
            "when = '1 == 1'\r\n",
            "target = \"row\"\r\n",
            "set = { style_tag = [] }\r\n",
        );
        let source = format!("\u{feff}{source}");
        let root = vault_with(&[("10-style.toml", &source)]);
        let registry = RuleRegistry::load(root.path());

        assert_eq!(registry.rules.len(), 2);
        assert_eq!(codes(&registry), ["style_invalid_tag"]);
        assert_eq!(
            registry.diagnostics[0].path.as_deref(),
            Some(".notes-app/rules/10-style.toml")
        );
        assert_eq!(registry.diagnostics[0].line, Some(1));

        let mut engine = FormulaEngine::default();
        let result = registry.evaluate(&mut engine, &data(&[], "2026-12-11"));
        let note = result.for_target(RuleTarget::Note).unwrap();
        assert_eq!(note.accent.as_deref(), Some("red"));
        assert_eq!(
            note.style_tag.as_deref(),
            Some(["alpha".to_string()].as_slice())
        );
        assert!(result.for_target(RuleTarget::Row).is_none());
    }

    #[test]
    fn matching_style_tags_accumulate_in_order_deduplicate_and_stop_at_eight() {
        let root = vault_with(&[
            (
                "10-first.toml",
                "[[style]]\nid = \"first\"\nwhen = '1 == 1'\ntarget = \"node\"\nset = { accent = \"blue\", style_tag = [\"alpha\", \"beta\", \"alpha\", \"gamma\", \"delta\"] }\n",
            ),
            (
                "20-second.toml",
                "[[style]]\nid = \"second\"\nwhen = '1 == 1'\ntarget = \"node\"\nset = { accent = \"red\", style_tag = [\"epsilon\", \"beta\", \"zeta\", \"eta\", \"theta\", \"iota\"] }\n",
            ),
        ]);
        let registry = RuleRegistry::load(root.path());
        assert!(
            registry.diagnostics.is_empty(),
            "{:?}",
            registry.diagnostics
        );

        let mut engine = FormulaEngine::default();
        let result = registry.evaluate(&mut engine, &data(&[], "2026-12-11"));
        let node = result.for_target(RuleTarget::Node).unwrap();
        assert_eq!(node.accent.as_deref(), Some("red"));
        assert_eq!(
            node.style_tag.as_deref(),
            Some(
                [
                    "alpha".to_string(),
                    "beta".to_string(),
                    "gamma".to_string(),
                    "delta".to_string(),
                    "epsilon".to_string(),
                    "zeta".to_string(),
                    "eta".to_string(),
                    "theta".to_string(),
                ]
                .as_slice()
            )
        );
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].code, "rule_style_tag_limit");
        assert_eq!(result.diagnostics[0].severity, FormulaSeverity::Warning);
        assert!(
            result.diagnostics[0]
                .message
                .contains(".notes-app/rules/20-second.toml line 1")
        );
    }

    #[test]
    fn today_rules_change_with_the_date_and_report_their_use() {
        let root = vault_with(&[(
            "10-due.toml",
            r#"[[style]]
id = "overdue"
when = 'property("due") < today()'
target = "card"
set = { badge_text = "late" }
"#,
        )]);
        let registry = RuleRegistry::load(root.path());
        assert!(registry.uses_today());
        let mut engine = FormulaEngine::default();
        let before = registry.evaluate(&mut engine, &data(&[("due", "2026-12-11")], "2026-12-11"));
        assert!(before.styles.is_empty(), "{before:?}");
        let after = registry.evaluate(&mut engine, &data(&[("due", "2026-12-11")], "2026-12-12"));
        assert_eq!(
            after
                .for_target(RuleTarget::Card)
                .unwrap()
                .badge_text
                .as_deref(),
            Some("late")
        );
    }

    #[test]
    fn a_condition_that_is_not_true_or_false_warns_once_and_sets_nothing() {
        let root = vault_with(&[(
            "10-odd.toml",
            r#"[[style]]
id = "odd"
when = 'property("status")'
target = "block"
set = { accent = "red" }
"#,
        )]);
        let registry = RuleRegistry::load(root.path());
        assert!(!registry.uses_today());
        let mut engine = FormulaEngine::default();
        let result = registry.evaluate(&mut engine, &data(&[("status", "open")], "2026-12-11"));
        assert!(result.styles.is_empty());
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].code, "rule_evaluation_failed");
        assert_eq!(result.diagnostics[0].severity, FormulaSeverity::Warning);
        assert!(result.diagnostics[0].message.contains("'odd'"));
    }
}
