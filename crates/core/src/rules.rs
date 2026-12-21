//! Visual rules from `.notes-app/rules/*.toml` (W3).
//!
//! A `[[style]]` entry names a condition in the Stage 3 expression grammar and typed visual
//! tokens to set on notes, blocks, rows, cards, or nodes. Files load in filename order and
//! later matching entries override individual tokens (W3). The same files may also hold
//! `[[derive]]` entries (REQ-PRP-20, `derivations.rs`), `[[derive_edge]]` entries (`inference_rules.rs`) and
//! `[[morph]]` entries (D114); this loader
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
                .filter(|key| !["style", "derive", "morph", "derive_edge"].contains(&key.as_str()))
                .cloned()
                .collect::<Vec<_>>();
            if !unknown.is_empty() {
                self.diagnostics.push(diagnostic(
                    Some(path),
                    None,
                    "rules_unknown_section",
                    format!(
                        "Unknown section(s) in {path}: {}. Allowed sections are style, derive, derive_edge, and morph.",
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
mod tests;
