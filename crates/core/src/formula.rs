//! Bounded formula parser and evaluator. Formula source is never treated as SQL.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::Value;

use crate::{Error, Result};

const MAX_BYTES: usize = 4096;
const MAX_NODES: usize = 128;
const MAX_DEPTH: usize = 16;
const MAX_FILTERS: usize = 4;
const MAX_CELL_SCAN: usize = 10_000;

#[derive(Debug, Clone, PartialEq)]
pub enum FormulaValue {
    Null,
    Bool(bool),
    Number(f64),
    Text(String),
    Date(String),
}

impl FormulaValue {
    pub fn from_json(value: &Value) -> Self {
        match value {
            Value::Null => Self::Null,
            Value::Bool(v) => Self::Bool(*v),
            Value::Number(v) => v.as_f64().map(Self::Number).unwrap_or(Self::Null),
            Value::String(v) if is_date(v) => Self::Date(v.clone()),
            Value::String(v) => Self::Text(v.clone()),
            _ => Self::Null,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormulaDiagnostic {
    pub code: String,
    pub message: String,
    pub severity: &'static str,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FormulaResult {
    pub value: FormulaValue,
    pub diagnostics: Vec<FormulaDiagnostic>,
}

#[derive(Debug, Clone, Default)]
pub struct FormulaCandidate {
    pub entity_id: String,
    pub properties: BTreeMap<String, FormulaValue>,
    pub metrics: BTreeMap<String, FormulaValue>,
}

#[derive(Debug, Clone, Default)]
pub struct FormulaData {
    pub entity_id: String,
    pub properties: BTreeMap<String, FormulaValue>,
    pub metrics: BTreeMap<String, FormulaValue>,
    pub structural_children: Vec<FormulaCandidate>,
    pub relational_children: Vec<FormulaCandidate>,
    pub tasks: Vec<FormulaCandidate>,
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
    Count {
        collection: String,
        predicate: Box<Expr>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StaticType {
    Boolean,
    Number,
    Text,
    Date,
}

fn static_type(expr: &Expr) -> Option<StaticType> {
    match expr {
        Expr::Literal(FormulaValue::Bool(_)) => Some(StaticType::Boolean),
        Expr::Literal(FormulaValue::Number(_)) => Some(StaticType::Number),
        Expr::Literal(FormulaValue::Text(_)) => Some(StaticType::Text),
        Expr::Literal(FormulaValue::Date(_)) => Some(StaticType::Date),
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
        Expr::Count { .. } => Some(StaticType::Number),
        Expr::Call { name, args } => match name.as_str() {
            "today" => Some(StaticType::Date),
            "days_between" | "min" | "max" => Some(StaticType::Number),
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
        Expr::Unary { rhs, .. } => validate_static_types(rhs),
        Expr::Binary { lhs, rhs, .. } => {
            validate_static_types(lhs)?;
            validate_static_types(rhs)
        }
        Expr::Call { name, args } => {
            for arg in args {
                validate_static_types(arg)?;
            }
            if name == "if" && args.len() == 3 {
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
            Ok(())
        }
        Expr::Count { predicate, .. } => validate_static_types(predicate),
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
        self.at += 1;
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
        if name == "count" {
            let collection = match self.take() {
                Token::Ident(v)
                    if ["structural_children", "relational_children", "tasks"]
                        .contains(&v.as_str()) =>
                {
                    v
                }
                _ => {
                    return Err(Error::Formula(
                        "count expects structural_children, relational_children, or tasks".into(),
                    ));
                }
            };
            if self.take() != Token::Ident("where".into()) {
                return Err(Error::Formula("count collection requires 'where'".into()));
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
            return self.node(
                Expr::Count {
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
        if !["min", "max", "coalesce", "if", "today", "days_between"].contains(&name.as_str()) {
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
    Ok(expr)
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

    pub fn evaluate(&self, formula_id: &str, data: &FormulaData) -> Result<FormulaResult> {
        let program = self
            .programs
            .get(formula_id)
            .ok_or_else(|| Error::Formula(format!("unknown formula {formula_id}")))?;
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
            0,
        );
        Ok(FormulaResult {
            value,
            diagnostics: state.diagnostics,
        })
    }

    pub fn evaluate_property(&self, key: &str, data: &FormulaData) -> FormulaResult {
        let mut state = EvalState {
            engine: self,
            data,
            diagnostics: Vec::new(),
            stack: HashSet::new(),
        };
        let value = state.property(key, &data.entity_id, &data.properties, &data.metrics, 0);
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

impl EvalState<'_> {
    fn diag(&mut self, code: &str, message: impl Into<String>) {
        self.diagnostics.push(FormulaDiagnostic {
            code: code.into(),
            message: message.into(),
            severity: "warning",
        });
    }

    fn property(
        &mut self,
        key: &str,
        entity: &str,
        properties: &BTreeMap<String, FormulaValue>,
        metrics: &BTreeMap<String, FormulaValue>,
        depth: usize,
    ) -> FormulaValue {
        let Some(program) = self.engine.programs.get(key) else {
            return properties.get(key).cloned().unwrap_or(FormulaValue::Null);
        };
        let stack_key = (entity.to_string(), key.to_string());
        if !self.stack.insert(stack_key.clone()) {
            self.diag(
                "formula_cycle",
                format!("recursive formula at {entity}.{key}"),
            );
            return FormulaValue::Null;
        }
        let value = self.eval(&program.ast, entity, properties, metrics, depth + 1);
        self.stack.remove(&stack_key);
        value
    }

    fn metric_value(
        &mut self,
        name: &str,
        entity: &str,
        metrics: &BTreeMap<String, FormulaValue>,
    ) -> FormulaValue {
        if let Some(value) = metrics.get(name).or_else(|| self.data.metrics.get(name)) {
            return value.clone();
        }
        if entity != self.data.entity_id {
            return FormulaValue::Null;
        }
        match name {
            "structural_child_count" => {
                FormulaValue::Number(self.data.structural_children.len() as f64)
            }
            "relational_child_count" => {
                FormulaValue::Number(self.data.relational_children.len() as f64)
            }
            "task_count" => FormulaValue::Number(self.data.tasks.len() as f64),
            "completed_task_count" => FormulaValue::Number(
                self.data
                    .tasks
                    .iter()
                    .filter(|task| {
                        matches!(
                            task.metrics
                                .get("done")
                                .or_else(|| task.properties.get("done")),
                            Some(FormulaValue::Bool(true))
                        )
                    })
                    .count() as f64,
            ),
            "task_progress" => {
                if self.data.tasks.is_empty() {
                    self.diagnostics.push(FormulaDiagnostic {
                        code: "empty_task_rollup".into(),
                        message: "task_progress is null because this entity has no counted tasks"
                            .into(),
                        severity: "info",
                    });
                    FormulaValue::Null
                } else {
                    let done = self
                        .data
                        .tasks
                        .iter()
                        .filter(|task| {
                            matches!(
                                task.metrics
                                    .get("done")
                                    .or_else(|| task.properties.get("done")),
                                Some(FormulaValue::Bool(true))
                            )
                        })
                        .count();
                    FormulaValue::Number(done as f64 / self.data.tasks.len() as f64)
                }
            }
            _ => FormulaValue::Null,
        }
    }

    fn eval(
        &mut self,
        expr: &Expr,
        entity: &str,
        properties: &BTreeMap<String, FormulaValue>,
        metrics: &BTreeMap<String, FormulaValue>,
        depth: usize,
    ) -> FormulaValue {
        if depth > MAX_DEPTH {
            self.diag("formula_depth", "formula evaluation exceeded depth 16");
            return FormulaValue::Null;
        }
        match expr {
            Expr::Literal(v) => v.clone(),
            Expr::Property(key) => self.property(key, entity, properties, metrics, depth),
            Expr::Name(name) => match name.as_str() {
                "backlink_count"
                | "in_degree"
                | "structural_child_count"
                | "relational_child_count"
                | "task_count"
                | "completed_task_count"
                | "task_progress" => metrics
                    .get(name)
                    .cloned()
                    .unwrap_or_else(|| self.metric_value(name, entity, metrics)),
                _ => {
                    self.diag("unknown_name", format!("unknown value {name}"));
                    FormulaValue::Null
                }
            },
            Expr::Unary { op, rhs } => {
                let rhs = self.eval(rhs, entity, properties, metrics, depth + 1);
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
                match self.eval(lhs, entity, properties, metrics, depth + 1) {
                    FormulaValue::Bool(false) => FormulaValue::Bool(false),
                    FormulaValue::Bool(true) => {
                        match self.eval(rhs, entity, properties, metrics, depth + 1) {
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
                match self.eval(lhs, entity, properties, metrics, depth + 1) {
                    FormulaValue::Bool(true) => FormulaValue::Bool(true),
                    FormulaValue::Bool(false) => {
                        match self.eval(rhs, entity, properties, metrics, depth + 1) {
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
                let left = self.eval(lhs, entity, properties, metrics, depth + 1);
                let right = self.eval(rhs, entity, properties, metrics, depth + 1);
                self.binary(op, left, right)
            }
            Expr::Count {
                collection,
                predicate,
            } => {
                let candidates = match collection.as_str() {
                    "structural_children" => &self.data.structural_children,
                    "relational_children" => &self.data.relational_children,
                    _ => &self.data.tasks,
                };
                if candidates.len() > MAX_CELL_SCAN {
                    self.diag(
                        "scan_limit",
                        "collection filter exceeds the 10,000 candidate per-cell limit",
                    );
                    return FormulaValue::Null;
                }
                let mut count = 0usize;
                let mut invalid_result = false;
                for candidate in candidates {
                    match self.eval(
                        predicate,
                        &candidate.entity_id,
                        &candidate.properties,
                        &candidate.metrics,
                        depth + 1,
                    ) {
                        FormulaValue::Bool(true) => count += 1,
                        FormulaValue::Bool(false) | FormulaValue::Null => {}
                        _ => {
                            self.diag("type_error", "collection filters must return a boolean");
                            invalid_result = true;
                        }
                    }
                }
                if invalid_result {
                    FormulaValue::Null
                } else {
                    FormulaValue::Number(count as f64)
                }
            }
            Expr::Call { name, args } => self.call(name, args, entity, properties, metrics, depth),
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
            ("==", a, b) => FormulaValue::Bool(a == b),
            ("!=", a, b) => FormulaValue::Bool(a != b),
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

    fn call(
        &mut self,
        name: &str,
        args: &[Expr],
        entity: &str,
        properties: &BTreeMap<String, FormulaValue>,
        metrics: &BTreeMap<String, FormulaValue>,
        depth: usize,
    ) -> FormulaValue {
        match name {
            "if" if args.len() == 3 => {
                match self.eval(&args[0], entity, properties, metrics, depth + 1) {
                    FormulaValue::Bool(true) => {
                        self.eval(&args[1], entity, properties, metrics, depth + 1)
                    }
                    FormulaValue::Bool(false) => {
                        self.eval(&args[2], entity, properties, metrics, depth + 1)
                    }
                    FormulaValue::Null => FormulaValue::Null,
                    _ => {
                        self.diag("type_error", "if condition must be boolean");
                        FormulaValue::Null
                    }
                }
            }
            "coalesce" if !args.is_empty() => {
                for arg in args {
                    let value = self.eval(arg, entity, properties, metrics, depth + 1);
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
            "min" | "max" if !args.is_empty() => {
                let mut values = Vec::new();
                for arg in args {
                    match self.eval(arg, entity, properties, metrics, depth + 1) {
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
                let a = self.eval(&args[0], entity, properties, metrics, depth + 1);
                let b = self.eval(&args[1], entity, properties, metrics, depth + 1);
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
            "if" | "coalesce" | "min" | "max" | "today" | "days_between" => {
                self.diag("arity", format!("invalid arguments to {name}"));
                FormulaValue::Null
            }
            _ => FormulaValue::Null,
        }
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
        engine.insert("reading", "if(property(\"status\") == \"done\", 1, 0) + count(tasks where property(\"done\") == true)").unwrap();
        let mut data = FormulaData {
            entity_id: "note".into(),
            today: "2026-12-07".into(),
            ..Default::default()
        };
        data.properties
            .insert("status".into(), FormulaValue::Text("done".into()));
        data.tasks.push(FormulaCandidate {
            entity_id: "t1".into(),
            properties: BTreeMap::from([("done".into(), FormulaValue::Bool(true))]),
            ..Default::default()
        });
        let result = engine.evaluate("reading", &data).unwrap();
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
}
