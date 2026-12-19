//! Exact propositional logic parser, truth table evaluator, tautology & SAT decision procedures
//! with concrete falsifying / satisfying assignments.

use std::collections::BTreeSet;

use crate::StructureError;

/// Maximum number of distinct propositional variables (`2^16 = 65536` truth table rows).
pub const MAX_LOGIC_VARS: usize = 16;

/// Propositional formula AST.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PropExpr {
    Const(bool),
    Var(String),
    Not(Box<PropExpr>),
    And(Box<PropExpr>, Box<PropExpr>),
    Or(Box<PropExpr>, Box<PropExpr>),
    Xor(Box<PropExpr>, Box<PropExpr>),
    Implies(Box<PropExpr>, Box<PropExpr>),
    Iff(Box<PropExpr>, Box<PropExpr>),
}

/// One row of a propositional truth table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TruthRow {
    pub assignment: Vec<bool>,
    pub value: bool,
}

/// Complete truth table for a propositional formula.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TruthTable {
    pub vars: Vec<String>,
    pub rows: Vec<TruthRow>,
}

/// Tautology check result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TautologyResult {
    pub is_tautology: bool,
    pub counterexample: Option<String>,
}

/// Satisfiability check result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SatResult {
    pub satisfiable: bool,
    pub model: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Tok {
    Ident(String),
    True,
    False,
    Not,
    And,
    Or,
    Xor,
    Implies,
    Iff,
    LParen,
    RParen,
}

fn lex_prop(src: &str) -> Result<Vec<Tok>, StructureError> {
    let mut toks = Vec::new();
    let chars: Vec<char> = src.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        match ch {
            '(' => {
                toks.push(Tok::LParen);
                i += 1;
            }
            ')' => {
                toks.push(Tok::RParen);
                i += 1;
            }
            '!' | '~' | '¬' => {
                toks.push(Tok::Not);
                i += 1;
            }
            '&' => {
                if i + 1 < chars.len() && chars[i + 1] == '&' {
                    i += 2;
                } else {
                    i += 1;
                }
                toks.push(Tok::And);
            }
            '∧' => {
                toks.push(Tok::And);
                i += 1;
            }
            '|' => {
                if i + 1 < chars.len() && chars[i + 1] == '|' {
                    i += 2;
                } else {
                    i += 1;
                }
                toks.push(Tok::Or);
            }
            '∨' => {
                toks.push(Tok::Or);
                i += 1;
            }
            '^' | '⊕' => {
                toks.push(Tok::Xor);
                i += 1;
            }
            '→' => {
                toks.push(Tok::Implies);
                i += 1;
            }
            '↔' => {
                toks.push(Tok::Iff);
                i += 1;
            }
            '-' | '=' if i + 1 < chars.len() && chars[i + 1] == '>' => {
                toks.push(Tok::Implies);
                i += 2;
            }
            '<' if i + 2 < chars.len()
                && (chars[i + 1] == '-' || chars[i + 1] == '=')
                && chars[i + 2] == '>' =>
            {
                toks.push(Tok::Iff);
                i += 3;
            }
            '/' if i + 1 < chars.len() && chars[i + 1] == '\\' => {
                toks.push(Tok::And);
                i += 2;
            }
            '\\' if i + 1 < chars.len() && chars[i + 1] == '/' => {
                toks.push(Tok::Or);
                i += 2;
            }
            '1' => {
                toks.push(Tok::True);
                i += 1;
            }
            '0' => {
                toks.push(Tok::False);
                i += 1;
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();
                match word.to_ascii_lowercase().as_str() {
                    "and" => toks.push(Tok::And),
                    "or" => toks.push(Tok::Or),
                    "not" => toks.push(Tok::Not),
                    "xor" => toks.push(Tok::Xor),
                    "implies" => toks.push(Tok::Implies),
                    "iff" => toks.push(Tok::Iff),
                    "true" | "t" => toks.push(Tok::True),
                    "false" | "f" => toks.push(Tok::False),
                    _ => toks.push(Tok::Ident(word)),
                }
            }
            other => {
                return Err(StructureError::InvalidLogic(format!(
                    "unexpected character `{other}` in propositional formula"
                )));
            }
        }
    }
    Ok(toks)
}

struct PropParser {
    toks: Vec<Tok>,
    pos: usize,
}

impl PropParser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn bump(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn parse_iff(&mut self) -> Result<PropExpr, StructureError> {
        let mut lhs = self.parse_implies()?;
        while matches!(self.peek(), Some(Tok::Iff)) {
            self.bump();
            let rhs = self.parse_implies()?;
            lhs = PropExpr::Iff(Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_implies(&mut self) -> Result<PropExpr, StructureError> {
        let lhs = self.parse_or()?;
        if matches!(self.peek(), Some(Tok::Implies)) {
            self.bump();
            // Right-associative `p -> q -> r = p -> (q -> r)`.
            let rhs = self.parse_implies()?;
            return Ok(PropExpr::Implies(Box::new(lhs), Box::new(rhs)));
        }
        Ok(lhs)
    }

    fn parse_or(&mut self) -> Result<PropExpr, StructureError> {
        let mut lhs = self.parse_xor()?;
        while matches!(self.peek(), Some(Tok::Or)) {
            self.bump();
            let rhs = self.parse_xor()?;
            lhs = PropExpr::Or(Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_xor(&mut self) -> Result<PropExpr, StructureError> {
        let mut lhs = self.parse_and()?;
        while matches!(self.peek(), Some(Tok::Xor)) {
            self.bump();
            let rhs = self.parse_and()?;
            lhs = PropExpr::Xor(Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_and(&mut self) -> Result<PropExpr, StructureError> {
        let mut lhs = self.parse_not()?;
        while matches!(self.peek(), Some(Tok::And)) {
            self.bump();
            let rhs = self.parse_not()?;
            lhs = PropExpr::And(Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_not(&mut self) -> Result<PropExpr, StructureError> {
        if matches!(self.peek(), Some(Tok::Not)) {
            self.bump();
            let inner = self.parse_not()?;
            return Ok(PropExpr::Not(Box::new(inner)));
        }
        self.parse_atom()
    }

    fn parse_atom(&mut self) -> Result<PropExpr, StructureError> {
        match self.bump() {
            Some(Tok::True) => Ok(PropExpr::Const(true)),
            Some(Tok::False) => Ok(PropExpr::Const(false)),
            Some(Tok::Ident(name)) => Ok(PropExpr::Var(name)),
            Some(Tok::LParen) => {
                let inner = self.parse_iff()?;
                if !matches!(self.bump(), Some(Tok::RParen)) {
                    return Err(StructureError::InvalidLogic(
                        "missing closing `)` in propositional formula".to_owned(),
                    ));
                }
                Ok(inner)
            }
            other => Err(StructureError::InvalidLogic(format!(
                "unexpected token `{other:?}` in propositional formula"
            ))),
        }
    }
}

/// Parses a propositional logic formula.
pub fn parse_prop(src: &str) -> Result<PropExpr, StructureError> {
    let toks = lex_prop(src)?;
    if toks.is_empty() {
        return Err(StructureError::InvalidLogic(
            "empty propositional formula".to_owned(),
        ));
    }
    let mut parser = PropParser { toks, pos: 0 };
    let expr = parser.parse_iff()?;
    if parser.pos != parser.toks.len() {
        return Err(StructureError::InvalidLogic(
            "unexpected trailing tokens in propositional formula".to_owned(),
        ));
    }
    Ok(expr)
}

fn collect_prop_vars(expr: &PropExpr, out: &mut BTreeSet<String>) {
    match expr {
        PropExpr::Const(_) => {}
        PropExpr::Var(v) => {
            out.insert(v.clone());
        }
        PropExpr::Not(a) => collect_prop_vars(a, out),
        PropExpr::And(a, b)
        | PropExpr::Or(a, b)
        | PropExpr::Xor(a, b)
        | PropExpr::Implies(a, b)
        | PropExpr::Iff(a, b) => {
            collect_prop_vars(a, out);
            collect_prop_vars(b, out);
        }
    }
}

fn eval_prop(expr: &PropExpr, vars: &[String], mask: usize) -> bool {
    match expr {
        PropExpr::Const(b) => *b,
        PropExpr::Var(name) => {
            let idx = vars.iter().position(|v| v == name).unwrap_or(0);
            let bit = vars.len() - 1 - idx;
            (mask >> bit) & 1 == 1
        }
        PropExpr::Not(a) => !eval_prop(a, vars, mask),
        PropExpr::And(a, b) => eval_prop(a, vars, mask) && eval_prop(b, vars, mask),
        PropExpr::Or(a, b) => eval_prop(a, vars, mask) || eval_prop(b, vars, mask),
        PropExpr::Xor(a, b) => eval_prop(a, vars, mask) ^ eval_prop(b, vars, mask),
        PropExpr::Implies(a, b) => !eval_prop(a, vars, mask) || eval_prop(b, vars, mask),
        PropExpr::Iff(a, b) => eval_prop(a, vars, mask) == eval_prop(b, vars, mask),
    }
}

fn format_assignment(vars: &[String], assignment: &[bool]) -> String {
    if vars.is_empty() {
        return "()".to_owned();
    }
    vars.iter()
        .zip(assignment.iter())
        .map(|(v, &b)| format!("{v} = {b}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Evaluates the complete truth table for `formula`.
pub fn truth_table(formula: &str) -> Result<TruthTable, StructureError> {
    let ast = parse_prop(formula)?;
    let mut set = BTreeSet::new();
    collect_prop_vars(&ast, &mut set);
    let vars: Vec<String> = set.into_iter().collect();
    if vars.len() > MAX_LOGIC_VARS {
        return Err(StructureError::Domain(format!(
            "propositional formula has {} variables (max {MAX_LOGIC_VARS})",
            vars.len()
        )));
    }
    let total = 1usize << vars.len();
    let mut rows = Vec::with_capacity(total);
    for mask in 0..total {
        let assignment: Vec<bool> = (0..vars.len())
            .map(|i| (mask >> (vars.len() - 1 - i)) & 1 == 1)
            .collect();
        let value = eval_prop(&ast, &vars, mask);
        rows.push(TruthRow { assignment, value });
    }
    Ok(TruthTable { vars, rows })
}

/// Decides whether `formula` is a tautology, returning a concrete falsifying assignment if not.
pub fn tautology(formula: &str) -> Result<TautologyResult, StructureError> {
    let tt = truth_table(formula)?;
    for row in &tt.rows {
        if !row.value {
            return Ok(TautologyResult {
                is_tautology: false,
                counterexample: Some(format_assignment(&tt.vars, &row.assignment)),
            });
        }
    }
    Ok(TautologyResult {
        is_tautology: true,
        counterexample: None,
    })
}

/// Decides whether `formula` is satisfiable, returning a concrete satisfying model if so.
pub fn sat(formula: &str) -> Result<SatResult, StructureError> {
    let tt = truth_table(formula)?;
    for row in &tt.rows {
        if row.value {
            return Ok(SatResult {
                satisfiable: true,
                model: Some(format_assignment(&tt.vars, &row.assignment)),
            });
        }
    }
    Ok(SatResult {
        satisfiable: false,
        model: None,
    })
}
