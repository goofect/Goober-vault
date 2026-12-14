//! Bounded formula parser and evaluator. Formula source is never treated as SQL.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use crate::{Error, Result};

const MAX_BYTES: usize = 4096;
const MAX_NODES: usize = 128;
pub(crate) const MAX_DEPTH: usize = 16;
const MAX_FILTERS: usize = 4;
pub(crate) const MAX_CELL_SCAN: usize = 10_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum FormulaValue {
    Null,
    Bool(bool),
    Number(f64),
    Text(String),
    Date(String),
    List(Vec<FormulaValue>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum FormulaSeverity {
    Info,
    Warning,
}

impl FormulaValue {
    pub fn from_json(value: &Value) -> Self {
        match value {
            Value::Null => Self::Null,
            Value::Bool(v) => Self::Bool(*v),
            Value::Number(v) => v.as_f64().map(Self::Number).unwrap_or(Self::Null),
            Value::String(v) if is_date(v) => Self::Date(v.clone()),
            Value::String(v) => Self::Text(v.clone()),
            Value::Array(values) => Self::List(values.iter().map(Self::from_json).collect()),
            _ => Self::Null,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct FormulaDiagnostic {
    pub code: String,
    pub message: String,
    pub severity: FormulaSeverity,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct FormulaResult {
    pub value: FormulaValue,
    pub diagnostics: Vec<FormulaDiagnostic>,
}

#[derive(Debug, Clone, Default)]
pub struct FormulaCandidate {
    pub entity_id: String,
    pub properties: BTreeMap<String, FormulaValue>,
    pub metrics: BTreeMap<String, FormulaValue>,
    pub collections: FormulaCollections,
    pub task_complete: Option<bool>,
    /// Why this candidate cannot be evaluated. A filter that meets one is null with this
    /// diagnostic, never a count over the rest.
    pub blocked: Option<FormulaDiagnostic>,
    /// The same for single keys: only a filter that reads one is null.
    pub failed: BTreeMap<String, FormulaDiagnostic>,
}

/// Diagnostics that leave a value unknown, so a rollup over it would be partial.
pub(crate) fn stops_rollup(code: &str) -> bool {
    matches!(
        code,
        "cycle"
            | "formula_cycle"
            | "scan_limit"
            | "candidate_unavailable"
            | "formula_depth"
            | "derived_conflict"
    )
}

#[derive(Debug, Clone, Default)]
pub struct FormulaCollections {
    pub structural_children: Vec<FormulaCandidate>,
    /// `None` means the schema did not bind this collection to a declared predicate.
    pub relational_children: Option<Vec<FormulaCandidate>>,
    pub tasks: Vec<FormulaCandidate>,
    pub incoming: BTreeMap<String, Vec<FormulaCandidate>>,
    pub outgoing: BTreeMap<String, Vec<FormulaCandidate>>,
    pub ancestors: BTreeMap<String, Vec<FormulaCandidate>>,
    pub descendants: BTreeMap<String, Vec<FormulaCandidate>>,
    pub related: BTreeMap<String, Vec<FormulaCandidate>>,
    pub nearest: BTreeMap<(String, String), FormulaNearest>,
}

impl FormulaCollections {
    pub(crate) fn candidates_mut(
        &mut self,
        collection: &Collection,
    ) -> Option<&mut Vec<FormulaCandidate>> {
        match collection {
            Collection::StructuralChildren => Some(&mut self.structural_children),
            Collection::RelationalChildren => self.relational_children.as_mut(),
            Collection::Tasks => Some(&mut self.tasks),
            Collection::Incoming(name) => self.incoming.get_mut(name),
            Collection::Outgoing(name) => self.outgoing.get_mut(name),
            Collection::Ancestors(name) => self.ancestors.get_mut(name),
            Collection::Descendants(name) => self.descendants.get_mut(name),
            Collection::Related(name) => self.related.get_mut(name),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct FormulaNearest {
    pub value: Option<FormulaValue>,
    pub conflict_notes: Vec<String>,
    pub conflicted_notes: Vec<String>,
    /// Notes on the walk that could not be read (D145).
    pub skipped_notes: Vec<String>,
    pub scan_limited: bool,
    /// Set when the walk itself is over the limit.
    pub candidate_count: usize,
    pub cycle: bool,
}

#[derive(Debug, Clone, Default)]
pub struct FormulaData {
    pub entity_id: String,
    pub properties: BTreeMap<String, FormulaValue>,
    /// Schema formula fields whose asserted value takes precedence over their formula.
    pub formula_overrides: BTreeSet<String>,
    /// Fields blocked by a property conflict or `!unset`.
    pub formula_blocked: BTreeSet<String>,
    /// Fields where two derived values disagree.
    pub formula_conflicts: BTreeSet<String>,
    pub metrics: BTreeMap<String, FormulaValue>,
    pub collections: FormulaCollections,
    /// Local date supplied by the caller, formatted `YYYY-MM-DD`.
    pub today: String,
}

#[derive(Debug, Clone, PartialEq)]
enum Expr {
    Literal(FormulaValue),
    Property(String),
    Name(String),
    Unary {
        op: String,
        rhs: Box<Expr>,
    },
    Binary {
        op: String,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    Call {
        name: String,
        args: Vec<Expr>,
    },
    Quantifier {
        operation: CollectionOperation,
        collection: Collection,
        predicate: Box<Expr>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CollectionOperation {
    Count,
    Any,
    All,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Collection {
    StructuralChildren,
    RelationalChildren,
    Tasks,
    Incoming(String),
    Outgoing(String),
    Ancestors(String),
    Descendants(String),
    Related(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StaticType {
    Boolean,
    Number,
    Text,
    Date,
    List,
}

fn static_type(expr: &Expr) -> Option<StaticType> {
    match expr {
        Expr::Literal(FormulaValue::Bool(_)) => Some(StaticType::Boolean),
        Expr::Literal(FormulaValue::Number(_)) => Some(StaticType::Number),
        Expr::Literal(FormulaValue::Text(_)) => Some(StaticType::Text),
        Expr::Literal(FormulaValue::Date(_)) => Some(StaticType::Date),
        Expr::Literal(FormulaValue::List(_)) => Some(StaticType::List),
        Expr::Literal(FormulaValue::Null) | Expr::Property(_) | Expr::Name(_) => None,
        Expr::Unary { op, rhs } => match op.as_str() {
            "not" => Some(StaticType::Boolean),
            "-" => Some(StaticType::Number),
            _ => static_type(rhs),
        },
        Expr::Binary { op, .. }
            if ["and", "or", "==", "!=", "<", "<=", ">", ">="].contains(&op.as_str()) =>
        {
            Some(StaticType::Boolean)
        }
        Expr::Binary { .. } => Some(StaticType::Number),
        Expr::Quantifier { operation, .. } => match operation {
            CollectionOperation::Count => Some(StaticType::Number),
            CollectionOperation::Any | CollectionOperation::All => Some(StaticType::Boolean),
        },
        Expr::Call { name, args } => match name.as_str() {
            "today" => Some(StaticType::Date),
            "days_between" | "min" | "max" | "incoming_count" | "outgoing_count" => {
                Some(StaticType::Number)
            }
            "if" if args.len() == 3 => {
                let a = static_type(&args[1]);
                let b = static_type(&args[2]);
                if a.is_some() && a == b { a } else { None }
            }
            "coalesce" => args.iter().find_map(static_type),
            _ => None,
        },
    }
}

fn validate_static_types(expr: &Expr) -> Result<()> {
    match expr {
        Expr::Unary { op, rhs } => {
            validate_static_types(rhs)?;
            let expected = if op == "not" {
                StaticType::Boolean
            } else {
                StaticType::Number
            };
            if static_type(rhs).is_some_and(|ty| ty != expected) {
                return Err(Error::Formula(format!(
                    "operator {op} received an incompatible value"
                )));
            }
            Ok(())
        }
        Expr::Binary { op, lhs, rhs } => {
            validate_static_types(lhs)?;
            validate_static_types(rhs)?;
            let left = static_type(lhs);
            let right = static_type(rhs);
            let expected = match op.as_str() {
                "and" | "or" => Some(StaticType::Boolean),
                "+" | "-" | "*" | "/" => Some(StaticType::Number),
                _ => None,
            };
            if let Some(expected) = expected
                && (left.is_some_and(|ty| ty != expected) || right.is_some_and(|ty| ty != expected))
            {
                return Err(Error::Formula(format!(
                    "operator {op} received an incompatible value"
                )));
            }
            if ["==", "!="].contains(&op.as_str())
                && left.is_some()
                && right.is_some()
                && left != right
            {
                return Err(Error::Formula(
                    "comparison operands must have compatible types".into(),
                ));
            }
            if ["<", "<=", ">", ">="].contains(&op.as_str())
                && left.is_some()
                && right.is_some()
                && (left != right
                    || !matches!(
                        left,
                        Some(StaticType::Number | StaticType::Text | StaticType::Date)
                    ))
            {
                return Err(Error::Formula(
                    "ordered comparison operands must be numbers, text, or dates of the same type"
                        .into(),
                ));
            }
            Ok(())
        }
        Expr::Call { name, args } => {
            for arg in args {
                validate_static_types(arg)?;
            }
            match name.as_str() {
                "if" if args.len() == 3 => {
                    if static_type(&args[0]).is_some_and(|ty| ty != StaticType::Boolean) {
                        return Err(Error::Formula("if condition must be boolean".into()));
                    }
                    let then_type = static_type(&args[1]);
                    let else_type = static_type(&args[2]);
                    if then_type.is_some() && else_type.is_some() && then_type != else_type {
                        return Err(Error::Formula(
                            "if branches must have compatible types".into(),
                        ));
                    }
                }
                "if" => return Err(Error::Formula("if expects three arguments".into())),
                "today" if !args.is_empty() => {
                    return Err(Error::Formula("today expects no arguments".into()));
                }
                "days_between" if args.len() != 2 => {
                    return Err(Error::Formula("days_between expects two dates".into()));
                }
                "days_between" => {
                    for arg in args {
                        if static_type(arg).is_some_and(|ty| ty != StaticType::Date) {
                            return Err(Error::Formula("days_between expects two dates".into()));
                        }
                    }
                }
                "min" | "max" if args.is_empty() => {
                    return Err(Error::Formula(format!(
                        "{name} expects at least one number"
                    )));
                }
                "min" | "max" => {
                    if args
                        .iter()
                        .any(|arg| static_type(arg).is_some_and(|ty| ty != StaticType::Number))
                    {
                        return Err(Error::Formula(format!("{name} expects numeric values")));
                    }
                }
                "coalesce" if args.is_empty() => {
                    return Err(Error::Formula("coalesce expects at least one value".into()));
                }
                "coalesce" => {
                    let mut result_type = None;
                    for ty in args.iter().filter_map(static_type) {
                        if result_type.is_some_and(|previous| previous != ty) {
                            return Err(Error::Formula(
                                "coalesce values must have compatible types".into(),
                            ));
                        }
                        result_type = Some(ty);
                    }
                }
                "is_empty"
                    if args.len() != 1 || !matches!(args.first(), Some(Expr::Property(_))) =>
                {
                    return Err(Error::Formula("is_empty expects property(\"key\")".into()));
                }
                "is_empty" => {}
                "incoming_count" | "outgoing_count" => {
                    if !matches!(args.as_slice(), [Expr::Literal(FormulaValue::Text(_))]) {
                        return Err(Error::Formula(format!(
                            "{name} expects one declared predicate name"
                        )));
                    }
                }
                "nearest" => {
                    if !matches!(
                        args.as_slice(),
                        [
                            Expr::Literal(FormulaValue::Text(_)),
                            Expr::Literal(FormulaValue::Text(_))
                        ]
                    ) {
                        return Err(Error::Formula(
                            "nearest expects a predicate name and property key".into(),
                        ));
                    }
                }
                "today" => {}
                _ => return Err(Error::Formula(format!("unknown function {name}"))),
            }
            Ok(())
        }
        Expr::Quantifier { predicate, .. } => {
            validate_static_types(predicate)?;
            if static_type(predicate).is_some_and(|ty| ty != StaticType::Boolean) {
                return Err(Error::Formula(
                    "collection filter expressions must be boolean".into(),
                ));
            }
            Ok(())
        }
        Expr::Literal(_) | Expr::Property(_) | Expr::Name(_) => Ok(()),
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(f64),
    String(String),
    Ident(String),
    Op(String),
    LParen,
    RParen,
    Comma,
    End,
}

fn lex(source: &str) -> Result<Vec<Token>> {
    let mut out = Vec::new();
    let chars: Vec<char> = source.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c == '"' || c == '\'' {
            let quote = c;
            i += 1;
            let mut value = String::new();
            let mut closed = false;
            while i < chars.len() {
                let ch = chars[i];
                i += 1;
                if ch == quote {
                    closed = true;
                    break;
                }
                if ch == '\\' {
                    let Some(escaped) = chars.get(i).copied() else {
                        break;
                    };
                    i += 1;
                    value.push(match escaped {
                        'n' => '\n',
                        'r' => '\r',
                        't' => '\t',
                        other => other,
                    });
                } else {
                    value.push(ch);
                }
            }
            if !closed {
                return Err(Error::Formula("unterminated string literal".into()));
            }
            out.push(Token::String(value));
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && chars.get(i + 1).is_some_and(char::is_ascii_digit)) {
            let start = i;
            i += 1;
            while i < chars.len()
                && (chars[i].is_ascii_digit() || matches!(chars[i], '.' | 'e' | 'E' | '+' | '-'))
            {
                if matches!(chars[i], '+' | '-') && !matches!(chars[i - 1], 'e' | 'E') {
                    break;
                }
                i += 1;
            }
            let raw: String = chars[start..i].iter().collect();
            let number = raw
                .parse::<f64>()
                .map_err(|_| Error::Formula(format!("invalid number {raw}")))?;
            if !number.is_finite() {
                return Err(Error::Formula("number must be finite".into()));
            }
            out.push(Token::Number(number));
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            i += 1;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            match word.as_str() {
                "and" | "or" | "not" => out.push(Token::Op(word)),
                _ => out.push(Token::Ident(word)),
            }
            continue;
        }
        let two = chars.get(i..i + 2).map(|s| s.iter().collect::<String>());
        if let Some(op) = two.filter(|s| ["==", "!=", "<=", ">="].contains(&s.as_str())) {
            i += 2;
            out.push(Token::Op(op));
            continue;
        }
        i += 1;
        out.push(match c {
            '(' => Token::LParen,
            ')' => Token::RParen,
            ',' => Token::Comma,
            '+' | '-' | '*' | '/' | '<' | '>' => Token::Op(c.to_string()),
            _ => return Err(Error::Formula(format!("unexpected character {c:?}"))),
        });
    }
    out.push(Token::End);
    Ok(out)
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    nodes: usize,
    filter_depth: usize,
}

impl Parser {
    fn peek(&self) -> &Token {
        &self.tokens[self.at]
    }
    fn take(&mut self) -> Token {
        let token = self.tokens[self.at].clone();
        // Never step past the final `End`, so a second read after the end cannot panic.
        if token != Token::End {
            self.at += 1;
        }
        token
    }
    fn node(&mut self, node: Expr, depth: usize) -> Result<Expr> {
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err(Error::Formula("expression exceeds 128 AST nodes".into()));
        }
        if depth > MAX_DEPTH {
            return Err(Error::Formula("expression exceeds depth 16".into()));
        }
        Ok(node)
    }

    fn parse(mut self) -> Result<Expr> {
        let expr = self.expression(0, 0)?;
        if self.peek() != &Token::End {
            return Err(Error::Formula("unexpected text after expression".into()));
        }
        Ok(expr)
    }

    fn expression(&mut self, min_bp: u8, depth: usize) -> Result<Expr> {
        // Refuse before recursing, so a long run of `(` or `-` cannot exhaust the stack
        // before any node is created.
        if depth > MAX_DEPTH {
            return Err(Error::Formula("expression exceeds depth 16".into()));
        }
        let first = self.take();
        let mut lhs = match first {
            Token::Number(n) => self.node(Expr::Literal(FormulaValue::Number(n)), depth)?,
            Token::String(s) => self.node(
                Expr::Literal(if is_date(&s) {
                    FormulaValue::Date(s)
                } else {
                    FormulaValue::Text(s)
                }),
                depth,
            )?,
            Token::Ident(name) if name == "true" => {
                self.node(Expr::Literal(FormulaValue::Bool(true)), depth)?
            }
            Token::Ident(name) if name == "false" => {
                self.node(Expr::Literal(FormulaValue::Bool(false)), depth)?
            }
            Token::Ident(name) if name == "null" => {
                self.node(Expr::Literal(FormulaValue::Null), depth)?
            }
            Token::Ident(name) => self.identifier(name, depth)?,
            Token::Op(op) if op == "-" || op == "not" => {
                let rhs = self.expression(13, depth + 1)?;
                self.node(
                    Expr::Unary {
                        op,
                        rhs: Box::new(rhs),
                    },
                    depth,
                )?
            }
            Token::LParen => {
                let value = self.expression(0, depth + 1)?;
                if self.take() != Token::RParen {
                    return Err(Error::Formula("expected ')'".into()));
                }
                value
            }
            _ => return Err(Error::Formula("expected a value".into())),
        };
        while let Token::Op(op) = self.peek() {
            let (left_bp, right_bp) = match op.as_str() {
                "or" => (1, 2),
                "and" => (3, 4),
                "==" | "!=" | "<" | "<=" | ">" | ">=" => (5, 6),
                "+" | "-" => (7, 8),
                "*" | "/" => (9, 10),
                _ => break,
            };
            if left_bp < min_bp {
                break;
            }
            let op = match self.take() {
                Token::Op(op) => op,
                _ => unreachable!(),
            };
            let rhs = self.expression(right_bp, depth + 1)?;
            lhs = self.node(
                Expr::Binary {
                    op,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                depth,
            )?;
        }
        Ok(lhs)
    }

    fn identifier(&mut self, name: String, depth: usize) -> Result<Expr> {
        if self.peek() != &Token::LParen {
            return self.node(Expr::Name(name), depth);
        }
        self.take();
        if ["count", "any", "all"].contains(&name.as_str()) {
            let collection_name = match self.take() {
                Token::Ident(v) => v,
                _ => return Err(Error::Formula(format!("{name} expects a collection"))),
            };
            let collection = match collection_name.as_str() {
                "structural_children" => Collection::StructuralChildren,
                "relational_children" => Collection::RelationalChildren,
                "tasks" => Collection::Tasks,
                "incoming" | "outgoing" | "ancestors" | "descendants" | "related" => {
                    if self.take() != Token::LParen {
                        return Err(Error::Formula(format!(
                            "{collection_name} expects a declared predicate"
                        )));
                    }
                    let predicate = match self.take() {
                        Token::String(value) | Token::Ident(value) => value,
                        _ => {
                            return Err(Error::Formula(format!(
                                "{collection_name} expects a declared predicate"
                            )));
                        }
                    };
                    if predicate.is_empty() || self.take() != Token::RParen {
                        return Err(Error::Formula(format!(
                            "{collection_name} expects one predicate name"
                        )));
                    }
                    match collection_name.as_str() {
                        "incoming" => Collection::Incoming(predicate),
                        "outgoing" => Collection::Outgoing(predicate),
                        "ancestors" => Collection::Ancestors(predicate),
                        "descendants" => Collection::Descendants(predicate),
                        _ => Collection::Related(predicate),
                    }
                }
                _ => {
                    return Err(Error::Formula(format!(
                        "unknown collection {collection_name}"
                    )));
                }
            };
            if self.take() != Token::Ident("where".into()) {
                return Err(Error::Formula(format!(
                    "{name} collection requires 'where'"
                )));
            }
            self.filter_depth += 1;
            if self.filter_depth > MAX_FILTERS {
                return Err(Error::Formula(
                    "expression exceeds four nested collection filters".into(),
                ));
            }
            let predicate = self.expression(0, depth + 1)?;
            self.filter_depth -= 1;
            if self.take() != Token::RParen {
                return Err(Error::Formula("expected ')' after count filter".into()));
            }
            let operation = match name.as_str() {
                "count" => CollectionOperation::Count,
                "any" => CollectionOperation::Any,
                _ => CollectionOperation::All,
            };
            return self.node(
                Expr::Quantifier {
                    operation,
                    collection,
                    predicate: Box::new(predicate),
                },
                depth,
            );
        }
        let mut args = Vec::new();
        if self.peek() != &Token::RParen {
            loop {
                args.push(self.expression(0, depth + 1)?);
                if self.peek() != &Token::Comma {
                    break;
                }
                self.take();
            }
        }
        if self.take() != Token::RParen {
            return Err(Error::Formula("expected ')' after arguments".into()));
        }
        if name == "property" {
            if let [Expr::Literal(FormulaValue::Text(key))] = args.as_slice() {
                return self.node(Expr::Property(key.clone()), depth);
            }
            return Err(Error::Formula("property() expects one string key".into()));
        }
        if ![
            "min",
            "max",
            "coalesce",
            "if",
            "today",
            "days_between",
            "is_empty",
            "incoming_count",
            "outgoing_count",
            "nearest",
        ]
        .contains(&name.as_str())
        {
            return Err(Error::Formula(format!("unknown function {name}")));
        }
        self.node(Expr::Call { name, args }, depth)
    }
}

fn parse(source: &str) -> Result<Expr> {
    if source.len() > MAX_BYTES {
        return Err(Error::Formula("expression exceeds 4,096 bytes".into()));
    }
    let expr = Parser {
        tokens: lex(source)?,
        at: 0,
        nodes: 0,
        filter_depth: 0,
    }
    .parse()?;
    validate_static_types(&expr)?;
    validate_metric_names(&expr)?;
    Ok(expr)
}

fn validate_metric_names(expression: &Expr) -> Result<()> {
    const METRICS: &[&str] = &[
        "backlink_count",
        "in_degree",
        "diagnostic_count",
        "structural_child_count",
        "relational_child_count",
        "task_count",
        "completed_task_count",
        "task_progress",
    ];
    match expression {
        Expr::Name(name) if !METRICS.contains(&name.as_str()) => {
            Err(Error::Formula(format!("unknown metric {name}")))
        }
        Expr::Unary { rhs, .. } => validate_metric_names(rhs),
        Expr::Binary { lhs, rhs, .. } => {
            validate_metric_names(lhs)?;
            validate_metric_names(rhs)
        }
        Expr::Call { args, .. } => {
            for argument in args {
                validate_metric_names(argument)?;
            }
            Ok(())
        }
        Expr::Quantifier { predicate, .. } => validate_metric_names(predicate),
        Expr::Literal(_) | Expr::Property(_) | Expr::Name(_) => Ok(()),
    }
}

#[derive(Debug, Clone)]
pub struct FormulaProgram {
    ast: Expr,
}

impl FormulaProgram {
    pub fn compile(source: &str) -> Result<Self> {
        Ok(Self {
            ast: parse(source)?,
        })
    }

    pub fn referenced_properties(&self) -> BTreeSet<String> {
        let mut properties = BTreeSet::new();
        collect_property_references(&self.ast, &mut properties);
        properties
    }

    /// The outermost collection filters: each collection and its `where`.
    pub(crate) fn collection_filters(&self) -> Vec<(Collection, FormulaProgram)> {
        fn walk(expression: &Expr, filters: &mut Vec<(Collection, FormulaProgram)>) {
            match expression {
                Expr::Unary { rhs, .. } => walk(rhs, filters),
                Expr::Binary { lhs, rhs, .. } => {
                    walk(lhs, filters);
                    walk(rhs, filters);
                }
                Expr::Call { args, .. } => args.iter().for_each(|arg| walk(arg, filters)),
                Expr::Quantifier {
                    collection,
                    predicate,
                    ..
                } => filters.push((
                    collection.clone(),
                    FormulaProgram {
                        ast: (**predicate).clone(),
                    },
                )),
                Expr::Literal(_) | Expr::Property(_) | Expr::Name(_) => {}
            }
        }
        let mut filters = Vec::new();
        walk(&self.ast, &mut filters);
        filters
    }

    /// True when the program reads more of an entity than its properties: a metric, a
    /// collection, or `nearest`.
    pub(crate) fn needs_entity_data(&self) -> bool {
        fn walk(expression: &Expr) -> bool {
            match expression {
                Expr::Name(_) | Expr::Quantifier { .. } => true,
                Expr::Call { name, args } => {
                    matches!(
                        name.as_str(),
                        "incoming_count" | "outgoing_count" | "nearest"
                    ) || args.iter().any(walk)
                }
                Expr::Unary { rhs, .. } => walk(rhs),
                Expr::Binary { lhs, rhs, .. } => walk(lhs) || walk(rhs),
                Expr::Literal(_) | Expr::Property(_) => false,
            }
        }
        walk(&self.ast)
    }

    /// Declared predicates and schema-bound collections referenced by this formula.
    pub fn relation_references(&self) -> FormulaRelationReferences {
        let mut references = FormulaRelationReferences::default();
        collect_relation_references(&self.ast, &mut references);
        references
    }

    /// True when the formula calls the function `name` anywhere, for example `today`, so
    /// a caller knows the result can change when the local date does.
    pub fn calls(&self, name: &str) -> bool {
        fn walk(expression: &Expr, name: &str) -> bool {
            match expression {
                Expr::Call { name: called, args } => {
                    called == name || args.iter().any(|argument| walk(argument, name))
                }
                Expr::Unary { rhs, .. } => walk(rhs, name),
                Expr::Binary { lhs, rhs, .. } => walk(lhs, name) || walk(rhs, name),
                Expr::Quantifier { predicate, .. } => walk(predicate, name),
                Expr::Literal(_) | Expr::Property(_) | Expr::Name(_) => false,
            }
        }
        walk(&self.ast, name)
    }

    /// Maximum number of nested relation traversals in one formula path. A `nearest`
    /// call is one traversal whose own closure remains bounded by its predicate.
    pub fn relation_hop_depth(&self) -> usize {
        fn depth(expression: &Expr, current: usize) -> usize {
            match expression {
                Expr::Unary { rhs, .. } => depth(rhs, current),
                Expr::Binary { lhs, rhs, .. } => depth(lhs, current).max(depth(rhs, current)),
                Expr::Call { name, args } => {
                    let next = if matches!(
                        name.as_str(),
                        "incoming_count" | "outgoing_count" | "nearest"
                    ) {
                        current + 1
                    } else {
                        current
                    };
                    args.iter()
                        .map(|argument| depth(argument, next))
                        .max()
                        .unwrap_or(next)
                }
                Expr::Quantifier {
                    collection,
                    predicate,
                    ..
                } => {
                    let next = if matches!(
                        collection,
                        Collection::RelationalChildren
                            | Collection::Incoming(_)
                            | Collection::Outgoing(_)
                            | Collection::Ancestors(_)
                            | Collection::Descendants(_)
                            | Collection::Related(_)
                    ) {
                        current + 1
                    } else {
                        current
                    };
                    depth(predicate, next)
                }
                Expr::Literal(_) | Expr::Property(_) | Expr::Name(_) => current,
            }
        }
        depth(&self.ast, 0)
    }
}

/// Returns the unavailable metric name when compilation failed because a formula
/// references a metric outside the grammar's supported set.
pub fn unknown_metric_name(error: &crate::error::Error) -> Option<&str> {
    match error {
        crate::error::Error::Formula(message) => message.strip_prefix("unknown metric "),
        _ => None,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FormulaRelationReferences {
    pub predicates: BTreeSet<String>,
    pub relational_children: bool,
    pub nearest_properties: BTreeSet<(String, String)>,
}

fn collect_relation_references(expression: &Expr, references: &mut FormulaRelationReferences) {
    match expression {
        Expr::Unary { rhs, .. } => collect_relation_references(rhs, references),
        Expr::Binary { lhs, rhs, .. } => {
            collect_relation_references(lhs, references);
            collect_relation_references(rhs, references);
        }
        Expr::Call { name, args } => {
            if matches!(
                name.as_str(),
                "incoming_count" | "outgoing_count" | "nearest"
            ) && let Some(Expr::Literal(FormulaValue::Text(predicate))) = args.first()
            {
                references.predicates.insert(predicate.clone());
            }
            if name == "nearest"
                && let [
                    Expr::Literal(FormulaValue::Text(predicate)),
                    Expr::Literal(FormulaValue::Text(key)),
                ] = args.as_slice()
            {
                references
                    .nearest_properties
                    .insert((predicate.clone(), key.clone()));
            }
            for argument in args {
                collect_relation_references(argument, references);
            }
        }
        Expr::Quantifier {
            collection,
            predicate,
            ..
        } => {
            match collection {
                Collection::RelationalChildren => references.relational_children = true,
                Collection::Incoming(name)
                | Collection::Outgoing(name)
                | Collection::Ancestors(name)
                | Collection::Descendants(name)
                | Collection::Related(name) => {
                    references.predicates.insert(name.clone());
                }
                Collection::StructuralChildren | Collection::Tasks => {}
            }
            collect_relation_references(predicate, references);
        }
        Expr::Name(name) if name == "relational_child_count" => {
            references.relational_children = true;
        }
        Expr::Literal(_) | Expr::Property(_) | Expr::Name(_) => {}
    }
}

fn collect_property_references(expression: &Expr, properties: &mut BTreeSet<String>) {
    match expression {
        Expr::Property(key) => {
            properties.insert(key.clone());
        }
        Expr::Unary { rhs, .. } => collect_property_references(rhs, properties),
        Expr::Binary { lhs, rhs, .. } => {
            collect_property_references(lhs, properties);
            collect_property_references(rhs, properties);
        }
        Expr::Call { args, .. } => {
            for arg in args {
                collect_property_references(arg, properties);
            }
        }
        Expr::Quantifier { predicate, .. } => collect_property_references(predicate, properties),
        Expr::Literal(_) | Expr::Name(_) => {}
    }
}

#[derive(Default)]
pub struct FormulaEngine {
    programs: HashMap<String, FormulaProgram>,
}

impl FormulaEngine {
    pub fn insert(&mut self, formula_id: impl Into<String>, source: &str) -> Result<()> {
        self.programs
            .insert(formula_id.into(), FormulaProgram::compile(source)?);
        Ok(())
    }

    /// Adds an already compiled program, so a caller that keeps programs does not parse
    /// the same source again for every row.
    pub fn insert_program(&mut self, formula_id: impl Into<String>, program: FormulaProgram) {
        self.programs.insert(formula_id.into(), program);
    }

    pub fn evaluate(&self, formula_id: &str, data: &FormulaData) -> Result<FormulaResult> {
        let program = self
            .programs
            .get(formula_id)
            .ok_or_else(|| Error::Formula(format!("unknown formula {formula_id}")))?;
        if contains_formula_key(&data.formula_conflicts, formula_id) {
            return Ok(FormulaResult {
                value: FormulaValue::Null,
                diagnostics: vec![FormulaDiagnostic {
                    code: "derived_conflict".into(),
                    message: format!(
                        "More than one derivation produces a different value for '{formula_id}'."
                    ),
                    severity: FormulaSeverity::Warning,
                }],
            });
        }
        if contains_formula_key(&data.formula_blocked, formula_id) {
            return Ok(FormulaResult {
                value: FormulaValue::Null,
                diagnostics: Vec::new(),
            });
        }
        if contains_formula_key(&data.formula_overrides, formula_id) {
            return Ok(FormulaResult {
                value: formula_property(data, formula_id),
                diagnostics: vec![formula_override_diagnostic(formula_id)],
            });
        }
        let mut state = EvalState {
            engine: self,
            data,
            diagnostics: Vec::new(),
            stack: HashSet::new(),
        };
        let value = state.eval(
            &program.ast,
            &data.entity_id,
            &data.properties,
            &data.metrics,
            &data.collections,
            0,
        );
        Ok(FormulaResult {
            value,
            diagnostics: state.diagnostics,
        })
    }

    pub fn contains(&self, formula_id: &str) -> bool {
        self.programs.contains_key(formula_id)
    }

    pub fn evaluate_property(&self, key: &str, data: &FormulaData) -> FormulaResult {
        let mut state = EvalState {
            engine: self,
            data,
            diagnostics: Vec::new(),
            stack: HashSet::new(),
        };
        let value = state.property(
            key,
            &data.entity_id,
            &data.properties,
            &data.metrics,
            &data.collections,
            0,
        );
        FormulaResult {
            value,
            diagnostics: state.diagnostics,
        }
    }
}

struct EvalState<'a> {
    engine: &'a FormulaEngine,
    data: &'a FormulaData,
    diagnostics: Vec<FormulaDiagnostic>,
    stack: HashSet<(String, String)>,
}

struct EvalContext<'a> {
    entity: &'a str,
    properties: &'a BTreeMap<String, FormulaValue>,
    metrics: &'a BTreeMap<String, FormulaValue>,
    collections: &'a FormulaCollections,
    depth: usize,
}

impl EvalState<'_> {
    fn diag(&mut self, code: &str, message: impl Into<String>) {
        self.diagnostics.push(FormulaDiagnostic {
            code: code.into(),
            message: message.into(),
            severity: FormulaSeverity::Warning,
        });
    }

    fn property(
        &mut self,
        key: &str,
        entity: &str,
        properties: &BTreeMap<String, FormulaValue>,
        metrics: &BTreeMap<String, FormulaValue>,
        collections: &FormulaCollections,
        depth: usize,
    ) -> FormulaValue {
        let program = (entity == self.data.entity_id)
            .then(|| self.engine.programs.get(key))
            .flatten();
        let Some(program) = program else {
            return properties.get(key).cloned().unwrap_or(FormulaValue::Null);
        };
        if contains_formula_key(&self.data.formula_conflicts, key) {
            self.diagnostics.push(FormulaDiagnostic {
                code: "derived_conflict".into(),
                message: format!(
                    "More than one derivation produces a different value for '{key}'."
                ),
                severity: FormulaSeverity::Warning,
            });
            return FormulaValue::Null;
        }
        if contains_formula_key(&self.data.formula_blocked, key) {
            return FormulaValue::Null;
        }
        if contains_formula_key(&self.data.formula_overrides, key) {
            self.diagnostics.push(formula_override_diagnostic(key));
            return formula_property(self.data, key);
        }
        // The engine holds the current entity's formulas. A candidate's properties already
        // carry the values of its own.
        let stack_key = (entity.to_string(), key.to_string());
        if !self.stack.insert(stack_key.clone()) {
            self.diag(
                "formula_cycle",
                format!("recursive formula at {entity}.{key}"),
            );
            return FormulaValue::Null;
        }
        let value = self.eval(
            &program.ast,
            entity,
            properties,
            metrics,
            collections,
            depth + 1,
        );
        self.stack.remove(&stack_key);
        if value == FormulaValue::Null {
            formula_property(self.data, key)
        } else {
            value
        }
    }

    fn metric_value(
        &mut self,
        name: &str,
        entity: &str,
        metrics: &BTreeMap<String, FormulaValue>,
        collections: &FormulaCollections,
    ) -> FormulaValue {
        if let Some(value) = metrics.get(name) {
            return value.clone();
        }
        if entity != self.data.entity_id {
            return FormulaValue::Null;
        }
        match name {
            "structural_child_count" => {
                FormulaValue::Number(collections.structural_children.len() as f64)
            }
            "relational_child_count" => collections
                .relational_children
                .as_ref()
                .map(|children| FormulaValue::Number(children.len() as f64))
                .unwrap_or(FormulaValue::Null),
            "task_count" => FormulaValue::Number(collections.tasks.len() as f64),
            "completed_task_count" => FormulaValue::Number(
                collections
                    .tasks
                    .iter()
                    .filter(|task| task.task_complete == Some(true))
                    .count() as f64,
            ),
            "task_progress" => {
                if collections.tasks.is_empty() {
                    self.diagnostics.push(FormulaDiagnostic {
                        code: "empty_task_rollup".into(),
                        message: "task_progress is null because this entity has no counted tasks"
                            .into(),
                        severity: FormulaSeverity::Info,
                    });
                    FormulaValue::Null
                } else {
                    let done = collections
                        .tasks
                        .iter()
                        .filter(|task| task.task_complete == Some(true))
                        .count();
                    FormulaValue::Number(done as f64 / collections.tasks.len() as f64)
                }
            }
            "incoming_count" | "outgoing_count" => FormulaValue::Null,
            _ => FormulaValue::Null,
        }
    }

    fn eval(
        &mut self,
        expr: &Expr,
        entity: &str,
        properties: &BTreeMap<String, FormulaValue>,
        metrics: &BTreeMap<String, FormulaValue>,
        collections: &FormulaCollections,
        depth: usize,
    ) -> FormulaValue {
        if depth > MAX_DEPTH {
            self.diag("formula_depth", "formula evaluation exceeded depth 16");
            return FormulaValue::Null;
        }
        match expr {
            Expr::Literal(v) => v.clone(),
            Expr::Property(key) => {
                self.property(key, entity, properties, metrics, collections, depth)
            }
            Expr::Name(name) => match name.as_str() {
                "backlink_count"
                | "in_degree"
                | "structural_child_count"
                | "relational_child_count"
                | "task_count"
                | "completed_task_count"
                | "task_progress"
                | "diagnostic_count" => self.metric_value(name, entity, metrics, collections),
                _ => FormulaValue::Null,
            },
            Expr::Unary { op, rhs } => {
                let rhs = self.eval(rhs, entity, properties, metrics, collections, depth + 1);
                match (op.as_str(), rhs) {
                    ("-", FormulaValue::Number(v)) => FormulaValue::Number(-v),
                    ("not", FormulaValue::Bool(v)) => FormulaValue::Bool(!v),
                    (_, FormulaValue::Null) => FormulaValue::Null,
                    _ => {
                        self.diag(
                            "type_error",
                            format!("operator {op} received an incompatible value"),
                        );
                        FormulaValue::Null
                    }
                }
            }
            Expr::Binary { op, lhs, rhs } if op == "and" => {
                match self.eval(lhs, entity, properties, metrics, collections, depth + 1) {
                    FormulaValue::Bool(false) => FormulaValue::Bool(false),
                    FormulaValue::Bool(true) => {
                        match self.eval(rhs, entity, properties, metrics, collections, depth + 1) {
                            v @ FormulaValue::Bool(_) => v,
                            FormulaValue::Null => FormulaValue::Null,
                            _ => {
                                self.diag("type_error", "and expects booleans");
                                FormulaValue::Null
                            }
                        }
                    }
                    FormulaValue::Null => FormulaValue::Null,
                    _ => {
                        self.diag("type_error", "and expects booleans");
                        FormulaValue::Null
                    }
                }
            }
            Expr::Binary { op, lhs, rhs } if op == "or" => {
                match self.eval(lhs, entity, properties, metrics, collections, depth + 1) {
                    FormulaValue::Bool(true) => FormulaValue::Bool(true),
                    FormulaValue::Bool(false) => {
                        match self.eval(rhs, entity, properties, metrics, collections, depth + 1) {
                            v @ FormulaValue::Bool(_) => v,
                            FormulaValue::Null => FormulaValue::Null,
                            _ => {
                                self.diag("type_error", "or expects booleans");
                                FormulaValue::Null
                            }
                        }
                    }
                    FormulaValue::Null => FormulaValue::Null,
                    _ => {
                        self.diag("type_error", "or expects booleans");
                        FormulaValue::Null
                    }
                }
            }
            Expr::Binary { op, lhs, rhs } => {
                let left = self.eval(lhs, entity, properties, metrics, collections, depth + 1);
                let right = self.eval(rhs, entity, properties, metrics, collections, depth + 1);
                self.binary(op, left, right)
            }
            Expr::Quantifier {
                operation,
                collection,
                predicate,
            } => {
                let candidates = match collection {
                    Collection::StructuralChildren => Some(&collections.structural_children),
                    Collection::RelationalChildren => collections.relational_children.as_ref(),
                    Collection::Tasks => Some(&collections.tasks),
                    Collection::Incoming(name) => collections.incoming.get(name),
                    Collection::Outgoing(name) => collections.outgoing.get(name),
                    Collection::Ancestors(name) => collections.ancestors.get(name),
                    Collection::Descendants(name) => collections.descendants.get(name),
                    Collection::Related(name) => collections.related.get(name),
                };
                let Some(candidates) = candidates else {
                    return FormulaValue::Null;
                };
                if candidates.len() > MAX_CELL_SCAN {
                    self.diag(
                        "scan_limit",
                        format!(
                            "collection filter has {} candidates, over the 10,000 per-cell limit",
                            candidates.len()
                        ),
                    );
                    return FormulaValue::Null;
                }
                let mut count = 0usize;
                let mut saw_null = false;
                for candidate in candidates {
                    let problem = candidate.blocked.as_ref().or_else(|| {
                        if candidate.failed.is_empty() {
                            return None;
                        }
                        let mut read = BTreeSet::new();
                        collect_property_references(predicate, &mut read);
                        read.iter().find_map(|key| candidate.failed.get(key))
                    });
                    if let Some(diagnostic) = problem {
                        self.diagnostics.push(diagnostic.clone());
                        return FormulaValue::Null;
                    }
                    let before = self.diagnostics.len();
                    let outcome = self.eval(
                        predicate,
                        &candidate.entity_id,
                        &candidate.properties,
                        &candidate.metrics,
                        &candidate.collections,
                        depth + 1,
                    );
                    if self.diagnostics[before..]
                        .iter()
                        .any(|diagnostic| stops_rollup(&diagnostic.code))
                    {
                        return FormulaValue::Null;
                    }
                    match outcome {
                        FormulaValue::Bool(true) => match operation {
                            CollectionOperation::Count => count += 1,
                            CollectionOperation::Any => return FormulaValue::Bool(true),
                            CollectionOperation::All => {}
                        },
                        FormulaValue::Bool(false) => {
                            if *operation == CollectionOperation::All {
                                return FormulaValue::Bool(false);
                            }
                        }
                        FormulaValue::Null => saw_null = true,
                        _ => {
                            self.diag("type_error", "collection filters must return a boolean");
                            return FormulaValue::Null;
                        }
                    }
                }
                match operation {
                    CollectionOperation::Count => FormulaValue::Number(count as f64),
                    CollectionOperation::Any if saw_null => FormulaValue::Null,
                    CollectionOperation::Any => FormulaValue::Bool(false),
                    CollectionOperation::All if saw_null => FormulaValue::Null,
                    CollectionOperation::All => FormulaValue::Bool(true),
                }
            }
            Expr::Call { name, args } => self.call(
                name,
                args,
                EvalContext {
                    entity,
                    properties,
                    metrics,
                    collections,
                    depth,
                },
            ),
        }
    }

    fn binary(&mut self, op: &str, a: FormulaValue, b: FormulaValue) -> FormulaValue {
        if a == FormulaValue::Null || b == FormulaValue::Null {
            return FormulaValue::Null;
        }
        match (op, a, b) {
            ("+", FormulaValue::Number(a), FormulaValue::Number(b)) => FormulaValue::Number(a + b),
            ("-", FormulaValue::Number(a), FormulaValue::Number(b)) => FormulaValue::Number(a - b),
            ("*", FormulaValue::Number(a), FormulaValue::Number(b)) => FormulaValue::Number(a * b),
            ("/", FormulaValue::Number(_), FormulaValue::Number(0.0)) => {
                self.diag("division_by_zero", "division by zero returns null");
                FormulaValue::Null
            }
            ("/", FormulaValue::Number(a), FormulaValue::Number(b)) => FormulaValue::Number(a / b),
            ("==" | "!=", a, b) if std::mem::discriminant(&a) == std::mem::discriminant(&b) => {
                FormulaValue::Bool((a == b) == (op == "=="))
            }
            ("<" | "<=" | ">" | ">=", FormulaValue::Number(a), FormulaValue::Number(b)) => {
                FormulaValue::Bool(compare(op, a.total_cmp(&b)))
            }
            ("<" | "<=" | ">" | ">=", FormulaValue::Text(a), FormulaValue::Text(b))
            | ("<" | "<=" | ">" | ">=", FormulaValue::Date(a), FormulaValue::Date(b)) => {
                FormulaValue::Bool(compare(op, a.cmp(&b)))
            }
            _ => {
                self.diag(
                    "type_error",
                    format!("operator {op} received incompatible values"),
                );
                FormulaValue::Null
            }
        }
    }

    fn call(&mut self, name: &str, args: &[Expr], context: EvalContext<'_>) -> FormulaValue {
        let EvalContext {
            entity,
            properties,
            metrics,
            collections,
            depth,
        } = context;
        match name {
            "if" if args.len() == 3 => {
                match self.eval(
                    &args[0],
                    entity,
                    properties,
                    metrics,
                    collections,
                    depth + 1,
                ) {
                    FormulaValue::Bool(true) => self.eval(
                        &args[1],
                        entity,
                        properties,
                        metrics,
                        collections,
                        depth + 1,
                    ),
                    FormulaValue::Bool(false) => self.eval(
                        &args[2],
                        entity,
                        properties,
                        metrics,
                        collections,
                        depth + 1,
                    ),
                    FormulaValue::Null => FormulaValue::Null,
                    _ => {
                        self.diag("type_error", "if condition must be boolean");
                        FormulaValue::Null
                    }
                }
            }
            "coalesce" if !args.is_empty() => {
                for arg in args {
                    let value = self.eval(arg, entity, properties, metrics, collections, depth + 1);
                    if value != FormulaValue::Null {
                        return value;
                    }
                }
                FormulaValue::Null
            }
            "today" if args.is_empty() => {
                if is_date(&self.data.today) {
                    FormulaValue::Date(self.data.today.clone())
                } else {
                    self.diag("date_error", "today() requires a local date from the host");
                    FormulaValue::Null
                }
            }
            "is_empty" if args.len() == 1 => {
                match self.eval(
                    &args[0],
                    entity,
                    properties,
                    metrics,
                    collections,
                    depth + 1,
                ) {
                    FormulaValue::Null => FormulaValue::Bool(true),
                    FormulaValue::Text(value) => FormulaValue::Bool(value.is_empty()),
                    FormulaValue::List(values) => FormulaValue::Bool(values.is_empty()),
                    FormulaValue::Bool(_) | FormulaValue::Number(_) | FormulaValue::Date(_) => {
                        FormulaValue::Bool(false)
                    }
                }
            }
            "incoming_count" | "outgoing_count" if args.len() == 1 => {
                let Expr::Literal(FormulaValue::Text(predicate)) = &args[0] else {
                    return FormulaValue::Null;
                };
                let collection = if name == "incoming_count" {
                    collections.incoming.get(predicate)
                } else {
                    collections.outgoing.get(predicate)
                };
                collection
                    .map(|items| FormulaValue::Number(items.len() as f64))
                    .unwrap_or(FormulaValue::Null)
            }
            "nearest" if args.len() == 2 => {
                let (
                    Expr::Literal(FormulaValue::Text(predicate)),
                    Expr::Literal(FormulaValue::Text(key)),
                ) = (&args[0], &args[1])
                else {
                    return FormulaValue::Null;
                };
                match collections.nearest.get(&(predicate.clone(), key.clone())) {
                    Some(result) => {
                        if !result.conflicted_notes.is_empty() {
                            self.diag(
                                "nearest_candidate_conflict",
                                format!(
                                    "nearest() skipped notes with conflicted file-root values for '{key}': {}",
                                    result.conflicted_notes.join(", ")
                                ),
                            );
                        }
                        if !result.skipped_notes.is_empty() {
                            let count = result.skipped_notes.len();
                            let first = &result.skipped_notes[..count.min(5)];
                            self.diagnostics.push(FormulaDiagnostic {
                                code: "nearest_skipped_notes".into(),
                                message: format!(
                                    "nearest() for '{key}' skipped {count} unreadable note(s): {}",
                                    first.join(", ")
                                ),
                                severity: FormulaSeverity::Info,
                            });
                        }
                        if result.scan_limited {
                            self.diag(
                                "scan_limit",
                                match result.candidate_count {
                                    0 => "nearest() exceeds the 10,000 candidate per-cell limit"
                                        .into(),
                                    count => format!(
                                        "nearest() has {count} candidates, over the 10,000 per-cell limit"
                                    ),
                                },
                            );
                            FormulaValue::Null
                        } else if result.cycle {
                            self.diag(
                                "cycle",
                                format!("nearest() for '{key}' crosses a dependency cycle"),
                            );
                            FormulaValue::Null
                        } else if !result.conflict_notes.is_empty() {
                            self.diag(
                                "nearest_conflict",
                                format!(
                                    "nearest() found different values at the same distance on: {}",
                                    result.conflict_notes.join(", ")
                                ),
                            );
                            FormulaValue::Null
                        } else {
                            result.value.clone().unwrap_or(FormulaValue::Null)
                        }
                    }
                    None => FormulaValue::Null,
                }
            }
            "min" | "max" if !args.is_empty() => {
                let mut values = Vec::new();
                for arg in args {
                    match self.eval(arg, entity, properties, metrics, collections, depth + 1) {
                        FormulaValue::Number(v) => values.push(v),
                        FormulaValue::Null => return FormulaValue::Null,
                        _ => {
                            self.diag("type_error", format!("{name} expects numeric values"));
                            return FormulaValue::Null;
                        }
                    }
                }
                let result = if name == "min" {
                    values.into_iter().reduce(f64::min)
                } else {
                    values.into_iter().reduce(f64::max)
                };
                result
                    .map(FormulaValue::Number)
                    .unwrap_or(FormulaValue::Null)
            }
            "days_between" if args.len() == 2 => {
                let a = self.eval(
                    &args[0],
                    entity,
                    properties,
                    metrics,
                    collections,
                    depth + 1,
                );
                let b = self.eval(
                    &args[1],
                    entity,
                    properties,
                    metrics,
                    collections,
                    depth + 1,
                );
                match (a, b) {
                    (FormulaValue::Date(a), FormulaValue::Date(b)) => {
                        match (civil_day(&a), civil_day(&b)) {
                            (Some(a), Some(b)) => FormulaValue::Number((b - a) as f64),
                            _ => FormulaValue::Null,
                        }
                    }
                    (FormulaValue::Null, _) | (_, FormulaValue::Null) => FormulaValue::Null,
                    _ => {
                        self.diag("type_error", "days_between expects two dates");
                        FormulaValue::Null
                    }
                }
            }
            "if" | "coalesce" | "min" | "max" | "today" | "days_between" | "is_empty"
            | "incoming_count" | "outgoing_count" => {
                self.diag("arity", format!("invalid arguments to {name}"));
                FormulaValue::Null
            }
            _ => FormulaValue::Null,
        }
    }
}

fn contains_formula_key(keys: &BTreeSet<String>, key: &str) -> bool {
    keys.contains(&key.to_lowercase())
}

fn formula_property(data: &FormulaData, key: &str) -> FormulaValue {
    data.properties
        .iter()
        .find(|(property, _)| property.eq_ignore_ascii_case(key))
        .map(|(_, value)| value.clone())
        .unwrap_or(FormulaValue::Null)
}

fn formula_override_diagnostic(key: &str) -> FormulaDiagnostic {
    FormulaDiagnostic {
        code: "derived_authored_wins".into(),
        message: format!(
            "Formula field '{key}' was not evaluated because an authored or app value takes precedence."
        ),
        severity: FormulaSeverity::Info,
    }
}

fn compare(op: &str, ordering: std::cmp::Ordering) -> bool {
    match op {
        "<" => ordering.is_lt(),
        "<=" => !ordering.is_gt(),
        ">" => ordering.is_gt(),
        ">=" => !ordering.is_lt(),
        _ => false,
    }
}

fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
}

// Howard Hinnant's civil-date conversion, with a Gregorian validity check.
fn civil_day(s: &str) -> Option<i64> {
    if !is_date(s) {
        return None;
    }
    let year: i64 = s[0..4].parse().ok()?;
    let month: i64 = s[5..7].parse().ok()?;
    let day: i64 = s[8..10].parse().ok()?;
    if !(1..=12).contains(&month) {
        return None;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if day < 1 || day > days[(month - 1) as usize] {
        return None;
    }
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146097 + doe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_evaluates_lazy_typed_formulas_and_rollups() {
        let mut engine = FormulaEngine::default();
        engine
            .insert(
                "fixture_formula",
                "if(property(\"fixture_field\") == \"ready\", 1, 0) + count(tasks where property(\"task_done\") == true)",
            )
            .unwrap();
        let mut data = FormulaData {
            entity_id: "note".into(),
            today: "2026-12-07".into(),
            ..Default::default()
        };
        data.properties
            .insert("fixture_field".into(), FormulaValue::Text("ready".into()));
        data.collections.tasks.push(FormulaCandidate {
            entity_id: "t1".into(),
            properties: BTreeMap::from([("task_done".into(), FormulaValue::Bool(true))]),
            ..Default::default()
        });
        let result = engine.evaluate("fixture_formula", &data).unwrap();
        assert_eq!(result.value, FormulaValue::Number(2.0));
        assert!(result.diagnostics.is_empty());
    }

    #[test]
    fn reports_cycles_null_errors_and_collection_limits_without_partial_counts() {
        let mut engine = FormulaEngine::default();
        engine.insert("a", "property(\"b\")").unwrap();
        engine.insert("b", "property(\"a\")").unwrap();
        let data = FormulaData {
            entity_id: "n".into(),
            ..Default::default()
        };
        let result = engine.evaluate_property("a", &data);
        assert_eq!(result.value, FormulaValue::Null);
        assert!(result.diagnostics.iter().any(|d| d.code == "formula_cycle"));
        assert!(FormulaProgram::compile("count(tasks where true)").is_ok());
        assert!(FormulaProgram::compile(&"x".repeat(MAX_BYTES + 1)).is_err());
    }

    #[test]
    fn date_functions_use_iso_dates() {
        let mut engine = FormulaEngine::default();
        engine
            .insert("days", "days_between(\"2026-12-01\", today())")
            .unwrap();
        let data = FormulaData {
            today: "2026-12-07".into(),
            ..Default::default()
        };
        assert_eq!(
            engine.evaluate("days", &data).unwrap().value,
            FormulaValue::Number(6.0)
        );
    }

    #[test]
    fn rejects_incompatible_if_branches_and_only_limits_nested_filters() {
        assert!(FormulaProgram::compile("if(true, 1, \"text\")").is_err());
        assert!(FormulaProgram::compile(
            "count(tasks where count(tasks where count(tasks where count(tasks where count(tasks where true == true) > 0) > 0) > 0) > 0) > 0)"
        )
        .is_err());
        assert!(FormulaProgram::compile(
            "count(tasks where true == true) + count(tasks where false == true) + count(tasks where null == true) + count(tasks where 1 == 1) + count(tasks where 2 == 2)"
        )
        .is_ok());
    }

    #[test]
    fn rejects_deep_nesting_before_recursing_and_truncated_input_without_panicking() {
        let nested = format!("{}1{}", "(".repeat(2000), ")".repeat(2000));
        assert!(FormulaProgram::compile(&nested).is_err());
        assert!(FormulaProgram::compile(&"-".repeat(4000)).is_err());
        for source in [
            "count(",
            "count(ancestors(",
            "count(tasks where",
            "if(",
            "(1",
        ] {
            assert!(FormulaProgram::compile(source).is_err(), "{source}");
        }
    }

    #[test]
    fn evaluates_quantifiers_closure_collections_and_empty_properties() {
        let mut engine = FormulaEngine::default();
        engine
            .insert(
                "child_count",
                "count(structural_children where property(\"fixture_flag\") == true)",
            )
            .unwrap();
        engine
            .insert(
                "has_ancestor",
                "any(ancestors(\"declared_relation\") where property(\"fixture_flag\") == true)",
            )
            .unwrap();
        engine
            .insert(
                "all_related",
                "all(related(declared_relation) where property(\"fixture_flag\") == true)",
            )
            .unwrap();
        engine
            .insert("empty", "is_empty(property(\"fixture_list\"))")
            .unwrap();

        let candidate = |id: &str, flag| FormulaCandidate {
            entity_id: id.into(),
            properties: BTreeMap::from([("fixture_flag".into(), FormulaValue::Bool(flag))]),
            ..Default::default()
        };
        let mut data = FormulaData {
            entity_id: "root".into(),
            properties: BTreeMap::from([("fixture_list".into(), FormulaValue::List(vec![]))]),
            ..Default::default()
        };
        data.collections.structural_children =
            vec![candidate("child-a", true), candidate("child-b", false)];
        data.collections.ancestors.insert(
            "declared_relation".into(),
            vec![candidate("ancestor", true)],
        );
        data.collections
            .related
            .insert("declared_relation".into(), vec![candidate("related", true)]);

        assert_eq!(
            engine.evaluate("child_count", &data).unwrap().value,
            FormulaValue::Number(1.0)
        );
        assert_eq!(
            engine.evaluate("has_ancestor", &data).unwrap().value,
            FormulaValue::Bool(true)
        );
        assert_eq!(
            engine.evaluate("all_related", &data).unwrap().value,
            FormulaValue::Bool(true)
        );
        assert_eq!(
            engine.evaluate("empty", &data).unwrap().value,
            FormulaValue::Bool(true)
        );
    }

    #[test]
    fn keeps_unbound_relational_collection_unavailable_and_caps_each_collection_scan() {
        let mut engine = FormulaEngine::default();
        engine
            .insert(
                "unbound_collection_count",
                "count(relational_children where true)",
            )
            .unwrap();
        engine
            .insert("has_child", "any(structural_children where true)")
            .unwrap();
        let mut data = FormulaData {
            entity_id: "root".into(),
            ..Default::default()
        };
        let unavailable = engine.evaluate("unbound_collection_count", &data).unwrap();
        assert_eq!(unavailable.value, FormulaValue::Null);
        assert!(unavailable.diagnostics.is_empty());

        data.collections.structural_children = (0..=MAX_CELL_SCAN)
            .map(|index| FormulaCandidate {
                entity_id: format!("child-{index}"),
                ..Default::default()
            })
            .collect();
        let limited = engine.evaluate("has_child", &data).unwrap();
        assert_eq!(limited.value, FormulaValue::Null);
        assert_eq!(limited.diagnostics[0].code, "scan_limit");
    }

    #[test]
    fn equality_between_different_types_is_null_with_a_type_error() {
        let mut data = FormulaData::default();
        data.properties
            .insert("text".into(), FormulaValue::Text("1".into()));
        for source in ["property(\"text\") == 1", "property(\"text\") != 1"] {
            let mut engine = FormulaEngine::default();
            engine.insert("f", source).unwrap();
            let result = engine.evaluate("f", &data).unwrap();
            assert_eq!(result.value, FormulaValue::Null, "{source}");
            assert_eq!(result.diagnostics[0].code, "type_error", "{source}");
        }
    }

    #[test]
    fn rejects_invalid_static_operator_types_and_function_arity() {
        assert!(FormulaProgram::compile("1 and true").is_err());
        assert!(FormulaProgram::compile("if(1, 2, 3)").is_err());
        assert!(FormulaProgram::compile("today(\"extra\")").is_err());
        assert!(FormulaProgram::compile("days_between(1, 2)").is_err());
        assert!(FormulaProgram::compile("min()").is_err());
        assert!(FormulaProgram::compile("any(tasks where 3)").is_err());
    }
}
