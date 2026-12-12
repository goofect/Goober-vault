//! Visual rules from `.notes-app/rules/*.toml` (W3.1).
//!
//! A `[[rule]]` entry names a condition in the Stage 3 expression grammar and the vetted
//! `data-*` attributes it sets on rendered blocks, board cards, and graph nodes. Files load
//! in filename order, and entries keep their order within a file, so an earlier rule wins a
//! conflicting attribute when rules are evaluated (W3.2). The same files may also hold
//! `[[derive]]` entries (6.2, `derivations.rs`) and `[[morph]]` entries (D114); this loader
//! reads neither, and [`read_rule_files`] is the shared way to walk the files in order.
//!
//! The app names no rule, attribute, or property: every attribute comes from a rule file,
//! and attribute values are literals from the file, never text from a note.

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

/// Reads at most one byte beyond the rule-file limit, so an oversized file is not
/// allocated in full before it is rejected. Shared by each loader of rule TOML.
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

/// Where a rule's attributes may be applied (W3, Appendix B).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RuleTarget {
    Block,
    Card,
    GraphNode,
}

impl RuleTarget {
    pub const ALL: [RuleTarget; 3] = [RuleTarget::Block, RuleTarget::Card, RuleTarget::GraphNode];

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "block" => Some(Self::Block),
            "card" => Some(Self::Card),
            "graph-node" => Some(Self::GraphNode),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Block => "block",
            Self::Card => "card",
            Self::GraphNode => "graph-node",
        }
    }
}

/// One loaded `[[rule]]` entry.
#[derive(Debug, Clone)]
pub struct VisualRule {
    pub id: String,
    pub when: String,
    /// Attribute name to literal value, as declared. Names are validated `data-*` names.
    pub set: BTreeMap<String, String>,
    /// Where the attributes apply. Every target when the file names none.
    pub targets: Vec<RuleTarget>,
    /// Vault-relative path of the file, with forward slashes.
    pub path: String,
    /// 1-based line of the entry's `[[rule]]` header.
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
                let line = line.trim();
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

/// Reports unknown properties in declared morph conditions. Morph rendering is handled
/// separately, but the rules directory shares one property vocabulary (W3).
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

/// True for a name the rule may set: `data-` followed by a lowercase name that a browser
/// accepts as a data attribute and that maps cleanly to `dataset`.
pub fn is_vetted_attribute_name(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("data-") else {
        return false;
    };
    let mut chars = rest.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_lowercase() || c.is_ascii_digit())
        && rest
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.'))
        && !rest.ends_with('-')
        && !rest.contains("--")
}

/// One attribute a rule sets on a note or block, and where it applies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct RuleAttribute {
    /// A vetted `data-*` name from the rule file.
    pub name: String,
    /// The literal value from the rule file, never text from a note.
    pub value: String,
    pub rule_id: String,
    /// `block`, `card`, or `graph-node`.
    pub targets: Vec<String>,
}

/// The rule attributes of one note or block, and the problems met evaluating them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct RuleEvaluation {
    pub attributes: Vec<RuleAttribute>,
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

    /// The attributes that apply to `target`, name to value.
    pub fn for_target(&self, target: RuleTarget) -> BTreeMap<&str, &str> {
        self.attributes
            .iter()
            .filter(|attribute| attribute.targets.iter().any(|t| t == target.as_str()))
            .map(|attribute| (attribute.name.as_str(), attribute.value.as_str()))
            .collect()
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

    /// Rules whose attributes apply to `target`, in load order.
    pub fn for_target(&self, target: RuleTarget) -> impl Iterator<Item = &VisualRule> {
        self.rules
            .iter()
            .filter(move |rule| rule.targets.contains(&target))
    }

    /// True when any rule reads `today()`, so its results can change at local midnight
    /// without any note changing.
    pub fn uses_today(&self) -> bool {
        self.rules.iter().any(|rule| rule.program.calls("today"))
    }

    /// One file-level warning per rule that references one or more unknown property
    /// keys. Candidate-level evaluation emits its own single warning for each affected
    /// note; this keeps the file warning independent of the row count.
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
                        "rule_unknown_property",
                        format!(
                            "Warning: Rule '{}' refers to unknown property key(s): {}.",
                            rule.id,
                            unknown.join(", ")
                        ),
                        Some(&rule.id),
                    )
                })
            })
            .collect()
    }

    /// Evaluates every rule for one note or block (W3.2). `engine` holds the schema
    /// formulas of the entity, so `property("x")` of a formula field reads its value.
    /// A rule applies when its condition is true. When two applying rules give one
    /// attribute different values for the same target, the earlier rule wins and an info
    /// diagnostic names both. A condition that fails or is not true or false yields one
    /// warning for that rule, never one per evaluation.
    pub fn evaluate(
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
            if let Some(problem) = result.diagnostics.first() {
                evaluation.warn(rule, &problem.message);
                continue;
            }
            match result.value {
                FormulaValue::Bool(true) => applying.push(rule),
                FormulaValue::Bool(false) | FormulaValue::Null => {}
                _ => evaluation.warn(rule, "the condition is not true or false"),
            }
        }
        // (attribute, target) -> (value, rule) of the earliest applying rule.
        let mut winners = BTreeMap::<(&str, RuleTarget), (&str, &VisualRule)>::new();
        let mut reported = HashSet::new();
        for rule in &applying {
            for target in &rule.targets {
                for (name, value) in &rule.set {
                    match winners.get(&(name.as_str(), *target)) {
                        None => {
                            winners.insert((name.as_str(), *target), (value.as_str(), rule));
                        }
                        Some((kept, earlier))
                            if *kept != value.as_str()
                                && reported.insert((
                                    name.as_str(),
                                    earlier.id.as_str(),
                                    rule.id.as_str(),
                                )) =>
                        {
                            evaluation.diagnostics.push(FormulaDiagnostic {
                                code: "rule_attribute_conflict".into(),
                                message: format!(
                                    "Rules '{}' and '{}' both set '{name}'; '{}' comes first in file order and wins.",
                                    earlier.id, rule.id, earlier.id
                                ),
                                severity: FormulaSeverity::Info,
                            });
                        }
                        Some(_) => {}
                    }
                }
            }
        }
        let mut grouped = BTreeMap::<(&str, &str, usize), (String, Vec<String>)>::new();
        for ((name, target), (value, rule)) in winners {
            grouped
                .entry((name, value, rule.order))
                .or_insert_with(|| (rule.id.clone(), Vec::new()))
                .1
                .push(target.as_str().to_string());
        }
        evaluation.attributes = grouped
            .into_iter()
            .map(|((name, value, _), (rule_id, targets))| RuleAttribute {
                name: name.to_string(),
                value: value.to_string(),
                rule_id,
                targets,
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
        let Some(entries) = file.document.get("rule") else {
            return;
        };
        let Some(entries) = entries.as_array() else {
            self.diagnostics.push(diagnostic(
                Some(path),
                None,
                "rule_invalid_shape",
                format!("'rule' in {path} must be an array of tables, written [[rule]]."),
                None,
            ));
            return;
        };
        let lines = file.table_lines("rule");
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
                "rule_invalid_shape",
                format!("A rule in {path} must be a table."),
                None,
            );
            return None;
        };
        let id = table.get("id").and_then(toml::Value::as_str);
        let when = table.get("when").and_then(toml::Value::as_str);
        let set = table.get("set").and_then(toml::Value::as_table);
        let (Some(id), Some(when), Some(set)) = (id, when, set) else {
            report(
                "rule_invalid_shape",
                format!("A rule in {path} requires string 'id', string 'when', and table 'set'."),
                id,
            );
            return None;
        };
        if id.trim().is_empty() {
            report(
                "rule_invalid_shape",
                format!("A rule in {path} needs a non-empty 'id'."),
                None,
            );
            return None;
        }
        let known = ["id", "when", "set", "targets"];
        let unknown = table
            .keys()
            .filter(|key| !known.contains(&key.as_str()))
            .cloned()
            .collect::<Vec<_>>();
        if !unknown.is_empty() {
            report(
                "rule_unknown_key",
                format!(
                    "Rule '{id}' has unknown key(s): {}. Allowed keys are id, when, set, and targets.",
                    unknown.join(", ")
                ),
                Some(id),
            );
            return None;
        }
        if set.is_empty() {
            report(
                "rule_invalid_shape",
                format!("Rule '{id}' needs at least one attribute in 'set'."),
                Some(id),
            );
            return None;
        }
        let mut attributes = BTreeMap::new();
        for (name, value) in set {
            if !is_vetted_attribute_name(name) {
                report(
                    "rule_invalid_attribute",
                    format!(
                        "Rule '{id}' sets '{name}', which is not a data attribute name. Names start with 'data-' and use lowercase letters, digits, '-', '_', or '.'."
                    ),
                    Some(id),
                );
                return None;
            }
            let Some(value) = value.as_str() else {
                report(
                    "rule_invalid_value",
                    format!("Rule '{id}' sets '{name}' to a value that is not a string."),
                    Some(id),
                );
                return None;
            };
            attributes.insert(name.clone(), value.to_string());
        }
        let targets = match table.get("targets") {
            None => RuleTarget::ALL.to_vec(),
            Some(value) => {
                let Some(items) = value.as_array() else {
                    report(
                        "rule_invalid_target",
                        format!("Rule '{id}' 'targets' must be an array of strings."),
                        Some(id),
                    );
                    return None;
                };
                let mut targets = Vec::new();
                for item in items {
                    match item.as_str().and_then(RuleTarget::parse) {
                        Some(target) if !targets.contains(&target) => targets.push(target),
                        Some(_) => {}
                        None => {
                            report(
                                "rule_invalid_target",
                                format!(
                                    "Rule '{id}' names unknown target {item}. Targets are block, card, and graph-node."
                                ),
                                Some(id),
                            );
                            return None;
                        }
                    }
                }
                if targets.is_empty() {
                    report(
                        "rule_invalid_target",
                        format!("Rule '{id}' 'targets' is empty."),
                        Some(id),
                    );
                    return None;
                }
                targets.sort();
                targets
            }
        };
        if !seen_ids.insert(id.to_string()) {
            report(
                "rule_duplicate_id",
                format!(
                    "Rule ID '{id}' is declared more than once; the first declaration is used."
                ),
                Some(id),
            );
            return None;
        }
        let program = match FormulaProgram::compile(when) {
            Ok(program) => program,
            Err(error) => {
                report(
                    "rule_invalid_expression",
                    format!("Rule '{id}' could not compile: {error}"),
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
                "rule_unavailable_name",
                format!(
                    "Rule '{id}' refers to undeclared predicate(s): {}.",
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
            set: attributes,
            targets,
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
    fn missing_folder_loads_nothing_and_reports_nothing() {
        let root = tempfile::tempdir().unwrap();
        let registry = RuleRegistry::load(root.path());
        assert!(registry.rules.is_empty());
        assert!(registry.diagnostics.is_empty());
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
    fn visual_and_derivation_loaders_report_oversized_files_without_loading_them() {
        let root = vault_with(&[("10-large.toml", "")]);
        fs::write(
            root.path().join(RULES_DIR).join("10-large.toml"),
            vec![b'x'; MAX_RULE_FILE_BYTES + 1],
        )
        .unwrap();

        let (_, visual_diagnostics) = read_rule_files(root.path());
        assert_eq!(visual_diagnostics[0].code, "rules_size_limit");
        let derivations = crate::derivations::DerivationRegistry::load(root.path());
        assert_eq!(derivations.diagnostics[0].code, "rules_size_limit");
    }

    #[test]
    fn loads_rules_in_filename_then_entry_order() {
        let root = vault_with(&[
            (
                "20-second.toml",
                "[[rule]]\nid = \"c\"\nwhen = 'property(\"status\") == \"open\"'\nset = { \"data-state\" = \"open\" }\n",
            ),
            (
                "10-first.toml",
                "[[rule]]\nid = \"a\"\nwhen = 'property(\"level\") == \"high\"'\nset = { \"data-level\" = \"high\" }\n\n[[rule]] # second\nid = \"b\"\nwhen = 'in_degree > 15'\nset = { \"data-hub\" = \"true\" }\ntargets = [\"graph-node\"]\n",
            ),
            ("notes.txt", "[[rule]]\nid = \"ignored\"\n"),
        ]);
        let registry = RuleRegistry::load(root.path());
        assert!(
            registry.diagnostics.is_empty(),
            "{:?}",
            registry.diagnostics
        );
        let ids = registry
            .rules
            .iter()
            .map(|r| r.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["a", "b", "c"]);
        assert_eq!(
            registry.rules.iter().map(|r| r.order).collect::<Vec<_>>(),
            [0, 1, 2]
        );
        assert_eq!(registry.rules[0].path, ".notes-app/rules/10-first.toml");
        assert_eq!(registry.rules[0].line, 1);
        assert_eq!(registry.rules[1].line, 6);
        assert_eq!(registry.rules[0].targets, RuleTarget::ALL.to_vec());
        assert_eq!(registry.rules[1].targets, vec![RuleTarget::GraphNode]);
        assert_eq!(
            registry
                .for_target(RuleTarget::GraphNode)
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            ["a", "b", "c"]
        );
        assert_eq!(
            registry
                .for_target(RuleTarget::Card)
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            ["a", "c"]
        );
    }

    #[test]
    fn filename_order_is_byte_order_of_the_name() {
        let root = vault_with(&[
            (
                "9-b.toml",
                "[[rule]]\nid = \"nine\"\nwhen = 'in_degree > 1'\nset = { \"data-x\" = \"1\" }\n",
            ),
            (
                "10-a.toml",
                "[[rule]]\nid = \"ten\"\nwhen = 'in_degree > 1'\nset = { \"data-y\" = \"1\" }\n",
            ),
        ]);
        let registry = RuleRegistry::load(root.path());
        let ids = registry
            .rules
            .iter()
            .map(|r| r.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["ten", "nine"]);
    }

    #[test]
    fn derive_and_morph_entries_are_left_to_their_own_loaders() {
        let root = vault_with(&[(
            "mixed.toml",
            "[[derive]]\nid = \"d\"\nwhen = 'in_degree > 1'\nset = { group = \"Alpha\" }\n\n[[morph]]\nid = \"m\"\nwhen = 'property(\"group\") == \"Alpha\"'\nmorph = \"columns\"\n\n[[rule]]\nid = \"r\"\nwhen = 'in_degree > 1'\nset = { \"data-linked\" = \"true\" }\n",
        )]);
        let registry = RuleRegistry::load(root.path());
        assert!(
            registry.diagnostics.is_empty(),
            "{:?}",
            registry.diagnostics
        );
        assert_eq!(registry.rules.len(), 1);
        assert_eq!(registry.rules[0].id, "r");
        assert_eq!(registry.rules[0].line, 11);
    }

    #[test]
    fn a_broken_file_is_reported_once_and_other_files_still_load() {
        let root = vault_with(&[
            ("10-broken.toml", "[[rule]\nid = \"x\"\n"),
            (
                "20-good.toml",
                "[[rule]]\nid = \"good\"\nwhen = 'in_degree > 1'\nset = { \"data-x\" = \"1\" }\n",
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
    fn attribute_names_must_be_vetted_data_attributes() {
        for name in ["data-level", "data-a1", "data-x_y", "data-x.y", "data-1"] {
            assert!(is_vetted_attribute_name(name), "{name}");
        }
        for name in [
            "level",
            "data-",
            "data-Level",
            "data--x",
            "data-x-",
            "data-x y",
            "data-x\"",
            "style",
            "onclick",
            "data-x=1",
            "aria-x",
            "data-ü",
        ] {
            assert!(!is_vetted_attribute_name(name), "{name}");
        }
        let root = vault_with(&[(
            "rules.toml",
            "[[rule]]\nid = \"bad\"\nwhen = 'in_degree > 1'\nset = { style = \"color: red\" }\n\n[[rule]]\nid = \"good\"\nwhen = 'in_degree > 1'\nset = { \"data-ok\" = \"yes\" }\n",
        )]);
        let registry = RuleRegistry::load(root.path());
        assert_eq!(codes(&registry), ["rule_invalid_attribute"]);
        assert_eq!(registry.diagnostics[0].rule_id.as_deref(), Some("bad"));
        assert_eq!(registry.diagnostics[0].line, Some(1));
        assert_eq!(registry.rules.len(), 1);
        assert_eq!(registry.rules[0].id, "good");
    }

    #[test]
    fn values_are_string_literals() {
        let root = vault_with(&[(
            "rules.toml",
            "[[rule]]\nid = \"n\"\nwhen = 'in_degree > 1'\nset = { \"data-n\" = 3 }\n",
        )]);
        let registry = RuleRegistry::load(root.path());
        assert_eq!(codes(&registry), ["rule_invalid_value"]);
        assert!(registry.rules.is_empty());
    }

    #[test]
    fn shape_target_key_and_duplicate_errors_disable_only_that_rule() {
        let root = vault_with(&[
            (
                "10-a.toml",
                concat!(
                    "[[rule]]\nid = \"no-set\"\nwhen = 'in_degree > 1'\n\n",
                    "[[rule]]\nid = \"empty-set\"\nwhen = 'in_degree > 1'\nset = {}\n\n",
                    "[[rule]]\nid = \"bad-target\"\nwhen = 'in_degree > 1'\nset = { \"data-a\" = \"1\" }\ntargets = [\"page\"]\n\n",
                    "[[rule]]\nid = \"no-targets\"\nwhen = 'in_degree > 1'\nset = { \"data-a\" = \"1\" }\ntargets = []\n\n",
                    "[[rule]]\nid = \"extra\"\nwhen = 'in_degree > 1'\nset = { \"data-a\" = \"1\" }\nstyle = \"x\"\n\n",
                    "[[rule]]\nid = \"same\"\nwhen = 'in_degree > 1'\nset = { \"data-a\" = \"1\" }\n",
                ),
            ),
            (
                "20-b.toml",
                "[[rule]]\nid = \"same\"\nwhen = 'in_degree > 2'\nset = { \"data-b\" = \"1\" }\n",
            ),
        ]);
        let registry = RuleRegistry::load(root.path());
        assert_eq!(
            codes(&registry),
            [
                "rule_invalid_shape",
                "rule_invalid_shape",
                "rule_invalid_target",
                "rule_invalid_target",
                "rule_unknown_key",
                "rule_duplicate_id",
            ]
        );
        assert_eq!(
            registry.diagnostics[5].path.as_deref(),
            Some(".notes-app/rules/20-b.toml")
        );
        assert_eq!(registry.rules.len(), 1);
        assert_eq!(registry.rules[0].path, ".notes-app/rules/10-a.toml");
    }

    #[test]
    fn expressions_compile_with_the_stage_3_grammar_and_never_sql() {
        let root = vault_with(&[(
            "rules.toml",
            concat!(
                "[[rule]]\nid = \"sql\"\nwhen = 'SELECT * FROM notes'\nset = { \"data-a\" = \"1\" }\n\n",
                "[[rule]]\nid = \"relation\"\nwhen = 'incoming_count(\"undeclared\") > 1'\nset = { \"data-a\" = \"1\" }\n\n",
                "[[rule]]\nid = \"stale\"\nwhen = 'days_between(property(\"updated\"), today()) > 90'\nset = { \"data-stale\" = \"true\" }\n",
            ),
        )]);
        let registry = RuleRegistry::load(root.path());
        assert_eq!(
            codes(&registry),
            ["rule_invalid_expression", "rule_unavailable_name"]
        );
        assert_eq!(registry.rules.len(), 1);
        assert_eq!(registry.rules[0].id, "stale");
    }

    #[test]
    fn non_array_rule_key_is_reported_on_the_file() {
        let root = vault_with(&[("rules.toml", "rule = \"x\"\n")]);
        let registry = RuleRegistry::load(root.path());
        assert_eq!(codes(&registry), ["rule_invalid_shape"]);
        assert_eq!(registry.diagnostics[0].line, None);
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
    fn applying_rules_set_attributes_and_the_earlier_file_wins_a_conflict() {
        let root = vault_with(&[
            (
                "10-first.toml",
                "[[rule]]\nid = \"open\"\nwhen = 'property(\"status\") == \"open\"'\nset = { \"data-state\" = \"open\", \"data-tone\" = \"warm\" }\ntargets = [\"card\", \"block\"]\n",
            ),
            (
                "20-second.toml",
                "[[rule]]\nid = \"also\"\nwhen = 'property(\"status\") == \"open\"'\nset = { \"data-state\" = \"busy\" }\ntargets = [\"card\"]\n\n[[rule]]\nid = \"closed\"\nwhen = 'property(\"status\") == \"closed\"'\nset = { \"data-state\" = \"closed\" }\n",
            ),
        ]);
        let registry = RuleRegistry::load(root.path());
        assert!(
            registry.diagnostics.is_empty(),
            "{:?}",
            registry.diagnostics
        );
        let mut engine = FormulaEngine::default();
        let result = registry.evaluate(
            &mut engine,
            &data(&[("status", "open")], "2026-12-11"),
            None,
        );

        let state = result
            .attributes
            .iter()
            .find(|attribute| attribute.name == "data-state")
            .unwrap();
        assert_eq!(state.value, "open");
        assert_eq!(state.rule_id, "open");
        assert_eq!(state.targets, vec!["block", "card"]);
        assert!(
            result
                .attributes
                .iter()
                .all(|attribute| attribute.value != "busy" && attribute.value != "closed")
        );
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].code, "rule_attribute_conflict");
        assert_eq!(result.diagnostics[0].severity, FormulaSeverity::Info);
        assert!(result.diagnostics[0].message.contains("'open'"));

        let card = result.for_target(RuleTarget::Card);
        assert_eq!(card.get("data-state"), Some(&"open"));
        assert_eq!(card.get("data-tone"), Some(&"warm"));
        let none = registry.evaluate(
            &mut engine,
            &data(&[("status", "other")], "2026-12-11"),
            None,
        );
        assert!(none.attributes.is_empty());
        assert!(none.diagnostics.is_empty());
    }

    #[test]
    fn today_rules_change_with_the_date_and_report_their_use() {
        let root = vault_with(&[(
            "10-due.toml",
            "[[rule]]\nid = \"overdue\"\nwhen = 'property(\"due\") < today()'\nset = { \"data-overdue\" = \"true\" }\ntargets = [\"card\"]\n",
        )]);
        let registry = RuleRegistry::load(root.path());
        assert!(registry.uses_today());
        let mut engine = FormulaEngine::default();
        let before = registry.evaluate(
            &mut engine,
            &data(&[("due", "2026-12-11")], "2026-12-11"),
            None,
        );
        assert!(before.attributes.is_empty(), "{before:?}");
        let after = registry.evaluate(
            &mut engine,
            &data(&[("due", "2026-12-11")], "2026-12-12"),
            None,
        );
        assert_eq!(after.attributes.len(), 1);
        assert_eq!(after.attributes[0].name, "data-overdue");
        assert_eq!(after.attributes[0].targets, vec!["card"]);
    }

    #[test]
    fn a_condition_that_is_not_true_or_false_warns_once_and_sets_nothing() {
        let root = vault_with(&[(
            "10-odd.toml",
            "[[rule]]\nid = \"odd\"\nwhen = 'property(\"status\")'\nset = { \"data-state\" = \"x\" }\n",
        )]);
        let registry = RuleRegistry::load(root.path());
        assert!(!registry.uses_today());
        let mut engine = FormulaEngine::default();
        let result = registry.evaluate(
            &mut engine,
            &data(&[("status", "open")], "2026-12-11"),
            None,
        );
        assert!(result.attributes.is_empty());
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].code, "rule_evaluation_failed");
        assert_eq!(result.diagnostics[0].severity, FormulaSeverity::Warning);
        assert!(result.diagnostics[0].message.contains("'odd'"));
    }

    #[test]
    fn unknown_rule_properties_warn_but_known_optional_properties_may_be_missing() {
        let root = vault_with(&[(
            "10-properties.toml",
            concat!(
                "[[rule]]\nid = \"unknown\"\nwhen = 'property(\"statuz\") == \"Alpha\" and property(\"missing\") == \"Bravo\"'\nset = { \"data-unknown\" = \"yes\" }\n\n",
                "[[rule]]\nid = \"optional\"\nwhen = 'property(\"status\") == \"Alpha\"'\nset = { \"data-optional\" = \"yes\" }\n",
            ),
        )]);
        let registry = RuleRegistry::load(root.path());
        let known = BTreeSet::from(["status".to_string()]);
        let mut engine = FormulaEngine::default();
        let result = registry.evaluate(
            &mut engine,
            &FormulaData {
                entity_id: "item".into(),
                today: "2026-12-11".into(),
                ..FormulaData::default()
            },
            Some(&known),
        );

        assert!(result.attributes.is_empty());
        assert_eq!(result.diagnostics.len(), 1);
        assert_eq!(result.diagnostics[0].code, "rule_evaluation_failed");
        assert!(
            result.diagnostics[0]
                .message
                .contains("unknown property key(s)")
        );
        assert!(result.diagnostics[0].message.contains("missing, statuz"));
        assert!(result.diagnostics[0].message.contains("unknown"));

        let file_diagnostics = registry.unknown_property_diagnostics(&known);
        assert_eq!(file_diagnostics.len(), 1);
        assert_eq!(file_diagnostics[0].code, "rule_unknown_property");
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
}
