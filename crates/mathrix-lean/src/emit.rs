//! CoreIR and mathematical claim emitter producing valid, injection-safe Lean 4 theorem source.

use std::collections::BTreeSet;

use mathrix_ir::{
    Arena, BuiltinFn, Constant, EvalContext, ExprId, Func, Node, RelOp, SymbolTable, lower,
};
use mathrix_syntax::{ParseConfig, parse};

use crate::LeanError;

/// Forbidden Lean 4 meta/command/unsound keywords that MUST NEVER be accepted inside user claims
/// or untrusted Lean source passed to `lean --server`.
const FORBIDDEN_LEAN_KEYWORDS: &[&str] = &[
    "axiom",
    "sorry",
    "admit",
    "opaque",
    "unsafe",
    "partial",
    "macro",
    "syntax",
    "elab",
    "import",
    "open",
    "set_option",
    "attribute",
    "instance",
    "class",
    "structure",
    "inductive",
    "namespace",
    "section",
    "run_cmd",
    "extern",
    "implemented_by",
    "def",
    "theorem",
    "lemma",
    "by",
    "where",
    "IO",
];

/// Validates that a raw Lean 4 source snippet passed to `verify_lean4_source` does not contain
/// Lean metaprogramming / command execution / unsound escape hatches (`#eval`, `IO`, `axiom`,
/// `sorry`, `unsafe`, `elab`, `macro`, `syntax`, `extern`, `run_cmd`).
pub fn validate_lean4_source_safe(src: &str) -> Result<(), LeanError> {
    if src.contains('\0') {
        return Err(LeanError::InvalidClaim(
            "Lean source contains NUL byte".to_owned(),
        ));
    }
    if src.contains('#') {
        return Err(LeanError::InvalidClaim(
            "Lean `#` commands (e.g. `#eval`, `#print`) are forbidden".to_owned(),
        ));
    }
    for kw in [
        "axiom",
        "sorry",
        "admit",
        "unsafe",
        "opaque",
        "macro",
        "syntax",
        "elab",
        "import",
        "set_option",
        "run_cmd",
        "extern",
        "implemented_by",
        "IO",
    ] {
        if contains_word(src, kw) {
            return Err(LeanError::InvalidClaim(format!(
                "forbidden Lean 4 keyword `{kw}` rejected for safety"
            )));
        }
    }
    Ok(())
}

/// Validates that a user mathematical claim contains zero Lean 4 injection syntax or control chars.
fn validate_claim_safe(claim: &str) -> Result<(), LeanError> {
    if claim.is_empty() {
        return Err(LeanError::InvalidClaim("empty claim".to_owned()));
    }
    if claim.len() > 4096 {
        return Err(LeanError::InvalidClaim(
            "claim exceeds 4096 byte safety cap".to_owned(),
        ));
    }
    if claim.contains('\n') || claim.contains('\r') || claim.contains('\0') {
        return Err(LeanError::InvalidClaim(
            "multiline or control characters are forbidden in Lean claims".to_owned(),
        ));
    }
    for bad in ["#", ":=", "--", "/-", "-/", "\"", "'", "`", ";", "{", "}"] {
        if claim.contains(bad) {
            return Err(LeanError::InvalidClaim(format!(
                "forbidden Lean token `{bad}` in claim"
            )));
        }
    }
    for &kw in FORBIDDEN_LEAN_KEYWORDS {
        if contains_word(claim, kw) {
            return Err(LeanError::InvalidClaim(format!(
                "forbidden Lean keyword `{kw}` in claim"
            )));
        }
    }
    Ok(())
}

fn contains_word(haystack: &str, word: &str) -> bool {
    let bytes = haystack.as_bytes();
    let wlen = word.len();
    let mut pos = 0;
    while let Some(rel) = haystack[pos..].find(word) {
        let start = pos + rel;
        let end = start + wlen;
        let left_ok =
            start == 0 || !bytes[start - 1].is_ascii_alphanumeric() && bytes[start - 1] != b'_';
        let right_ok =
            end == bytes.len() || !bytes[end].is_ascii_alphanumeric() && bytes[end] != b'_';
        if left_ok && right_ok {
            return true;
        }
        pos = start + 1;
    }
    false
}

/// Emits a CoreIR expression into valid Lean 4 term syntax.
pub fn emit_lean4_expr(arena: &Arena, syms: &SymbolTable, id: ExprId) -> String {
    let use_real = contains_non_int(arena, id);
    emit_lean4_expr_typed(arena, syms, id, use_real)
}

fn emit_lean4_expr_typed(arena: &Arena, syms: &SymbolTable, id: ExprId, use_real: bool) -> String {
    match arena.get(id) {
        Node::Integer(i) => {
            if i.is_negative() {
                format!("({i})")
            } else {
                i.to_string()
            }
        }
        Node::Rational(r) => {
            let n = r.numer();
            let d = r.denom();
            let ty = if use_real { "Real" } else { "Rat" };
            format!("(({n} : {ty}) / ({d} : {ty}))")
        }
        Node::Symbol(s) => sanitize_lean_ident(syms.name(*s)),
        Node::Constant(c) => match c {
            Constant::Pi => "Real.pi".to_owned(),
            Constant::E => "Real.exp 1".to_owned(),
            Constant::EulerGamma => "Real.eulerMascheroni".to_owned(),
            Constant::I => "Complex.I".to_owned(),
            Constant::Infinity => "(⊤ : EReal)".to_owned(),
            // Never emit `sorry` for Undefined — emit an unbound marker so Lean rejects it!
            Constant::Undefined => "mathrix_undefined".to_owned(),
            Constant::True => "True".to_owned(),
            Constant::False => "False".to_owned(),
        },
        Node::Add(xs) => {
            let parts: Vec<String> = xs
                .iter()
                .map(|&c| emit_lean4_expr_typed(arena, syms, c, use_real))
                .collect();
            format!("({})", parts.join(" + "))
        }
        Node::Mul(xs) => {
            let parts: Vec<String> = xs
                .iter()
                .map(|&c| emit_lean4_expr_typed(arena, syms, c, use_real))
                .collect();
            format!("({})", parts.join(" * "))
        }
        Node::Pow(b, e) => {
            let bs = emit_lean4_expr_typed(arena, syms, *b, use_real);
            let es = emit_lean4_expr_typed(arena, syms, *e, use_real);
            format!("({bs} ^ {es})")
        }
        Node::Rel(op, l, r) => {
            let ls = emit_lean4_expr_typed(arena, syms, *l, use_real);
            let rs = emit_lean4_expr_typed(arena, syms, *r, use_real);
            let sym = match op {
                RelOp::Eq => "=",
                RelOp::Ne => "≠",
                RelOp::Lt => "<",
                RelOp::Le => "≤",
                RelOp::Gt => ">",
                RelOp::Ge => "≥",
            };
            format!("{ls} {sym} {rs}")
        }
        Node::Apply(Func::Builtin(bf), args) => {
            let rendered: Vec<String> = args
                .iter()
                .map(|&a| emit_lean4_expr_typed(arena, syms, a, use_real))
                .collect();
            let lean_fn = match bf {
                BuiltinFn::Abs => "abs",
                BuiltinFn::Sin => "Real.sin",
                BuiltinFn::Cos => "Real.cos",
                BuiltinFn::Tan => "Real.tan",
                BuiltinFn::Exp => "Real.exp",
                BuiltinFn::Ln => "Real.log",
                other => other.code_name(),
            };
            if rendered.is_empty() {
                lean_fn.to_owned()
            } else {
                format!("({lean_fn} {})", rendered.join(" "))
            }
        }
        Node::Apply(Func::User(s), args) => {
            let name = sanitize_lean_ident(syms.name(*s));
            if args.is_empty() {
                name
            } else {
                let rendered: Vec<String> = args
                    .iter()
                    .map(|&a| emit_lean4_expr_typed(arena, syms, a, use_real))
                    .collect();
                format!("({name} {})", rendered.join(" "))
            }
        }
        Node::Matrix { entries, .. } => {
            let rendered: Vec<String> = entries
                .iter()
                .map(|&a| emit_lean4_expr_typed(arena, syms, a, use_real))
                .collect();
            format!("![{}]", rendered.join(", "))
        }
        Node::Str(s) => format!("{s:?}"),
    }
}

/// Emits a valid Lean 4 `theorem` declaration from a lowered CoreIR node.
pub fn emit_lean4_theorem(
    theorem_name: &str,
    arena: &Arena,
    syms: &SymbolTable,
    claim_id: ExprId,
    tactic: Option<&str>,
) -> String {
    let safe_name = sanitize_lean_ident(theorem_name);
    let mut vars = BTreeSet::new();
    collect_vars(arena, syms, claim_id, &mut vars);
    let has_rat_or_real = contains_non_int(arena, claim_id);
    let is_nonlinear = contains_nonlinear(arena, claim_id);
    let var_ty = if has_rat_or_real { "Real" } else { "Int" };
    let binders = if vars.is_empty() {
        String::new()
    } else {
        let joined: Vec<String> = vars.into_iter().collect();
        format!(" ({} : {var_ty})", joined.join(" "))
    };
    let body = emit_lean4_expr_typed(arena, syms, claim_id, has_rat_or_real);
    let prop = match arena.get(claim_id) {
        Node::Rel(_, _, _) | Node::Constant(Constant::True | Constant::False) => body,
        _ => format!("{body} = {body}"),
    };
    let auto_tactic = select_tactic(
        arena,
        claim_id,
        binders.is_empty(),
        has_rat_or_real,
        is_nonlinear,
    );
    let proof_tactic = tactic.unwrap_or(auto_tactic);
    format!("theorem {safe_name}{binders} : {prop} := by\n  {proof_tactic}\n")
}

fn select_tactic(
    arena: &Arena,
    claim_id: ExprId,
    is_ground: bool,
    has_rat_or_real: bool,
    is_nonlinear: bool,
) -> &'static str {
    if is_ground && !has_rat_or_real {
        return "decide";
    }
    match arena.get(claim_id) {
        Node::Rel(RelOp::Eq, _, _) => {
            if is_nonlinear || has_rat_or_real {
                "ring"
            } else {
                "omega"
            }
        }
        Node::Rel(RelOp::Lt | RelOp::Le | RelOp::Gt | RelOp::Ge, _, _) => {
            if is_nonlinear {
                "nlinarith"
            } else if has_rat_or_real {
                "linarith"
            } else {
                "omega"
            }
        }
        _ => {
            if has_rat_or_real {
                "ring_nf"
            } else {
                "omega"
            }
        }
    }
}

/// Emits a valid, injection-safe Lean 4 `theorem` directly from a MathRix claim string
/// (algebraic equality, inequality, or propositional formula).
///
/// Rejects raw Lean pass-through, `#eval`, `axiom`, `sorry`, newlines, and unparseable syntax.
pub fn emit_lean4_from_claim(theorem_name: &str, claim: &str) -> Result<String, LeanError> {
    let trimmed = claim.trim();
    validate_claim_safe(trimmed)?;

    // Propositional logic claim (`->`, `<->`, `&`, `~`, unicode ops, or prefix `!`, NOT `3! = 6`).
    if looks_propositional_claim(trimmed) {
        return emit_prop_theorem(theorem_name, trimmed);
    }

    let normalized = trimmed.replace("==", "=");
    let parsed = parse(&normalized, &ParseConfig::default());
    if parsed.ast.has_errors() {
        return Err(LeanError::InvalidClaim(format!(
            "cannot parse mathematical claim `{trimmed}`"
        )));
    }
    let mut arena = Arena::default();
    let mut syms = SymbolTable::new();
    let id = lower(&parsed.ast, &mut arena, &mut syms, &EvalContext::default())
        .map_err(|e| LeanError::InvalidClaim(format!("cannot lower claim `{trimmed}`: {e}")))?;

    Ok(emit_lean4_theorem(theorem_name, &arena, &syms, id, None))
}

fn looks_propositional_claim(s: &str) -> bool {
    if s.contains("->")
        || s.contains("<->")
        || s.contains('&')
        || s.contains('~')
        || s.contains('∨')
        || s.contains('∧')
        || s.contains('¬')
        || s.contains('→')
        || s.contains('↔')
    {
        return true;
    }
    let has_cmp = s.contains('=') || s.contains('<') || s.contains('>');
    if !has_cmp && s.contains('|') {
        return true;
    }
    // Check `!` as prefix boolean negation ONLY (NOT postfix factorial `3!` and NOT `!=`).
    let bytes = s.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'!' {
            let prev = i.checked_sub(1).and_then(|k| bytes.get(k)).copied();
            let next = bytes.get(i + 1).copied();
            let is_postfix = matches!(prev, Some(b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' | b')'));
            if !is_postfix && matches!(next, Some(b'a'..=b'z' | b'A'..=b'Z' | b'(')) {
                return true;
            }
        }
    }
    false
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum PropTok {
    Ident(String),
    True,
    False,
    Not,
    And,
    Or,
    Imp,
    Iff,
    LParen,
    RParen,
}

#[derive(Clone, Debug)]
enum PropAst {
    Var(String),
    Const(bool),
    Not(Box<PropAst>),
    And(Box<PropAst>, Box<PropAst>),
    Or(Box<PropAst>, Box<PropAst>),
    Imp(Box<PropAst>, Box<PropAst>),
    Iff(Box<PropAst>, Box<PropAst>),
}

fn tokenize_prop(raw: &str) -> Result<Vec<PropTok>, LeanError> {
    let mut out = Vec::new();
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        match ch {
            '(' => {
                out.push(PropTok::LParen);
                i += 1;
            }
            ')' => {
                out.push(PropTok::RParen);
                i += 1;
            }
            '!' | '~' | '¬' => {
                out.push(PropTok::Not);
                i += 1;
            }
            '&' | '∧' => {
                out.push(PropTok::And);
                i += 1;
            }
            '|' | '∨' => {
                out.push(PropTok::Or);
                i += 1;
            }
            '→' => {
                out.push(PropTok::Imp);
                i += 1;
            }
            '↔' => {
                out.push(PropTok::Iff);
                i += 1;
            }
            '-' if i + 1 < chars.len() && chars[i + 1] == '>' => {
                out.push(PropTok::Imp);
                i += 2;
            }
            '<' if i + 2 < chars.len() && chars[i + 1] == '-' && chars[i + 2] == '>' => {
                out.push(PropTok::Iff);
                i += 3;
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();
                match word.to_ascii_lowercase().as_str() {
                    "true" => out.push(PropTok::True),
                    "false" => out.push(PropTok::False),
                    "and" => out.push(PropTok::And),
                    "or" => out.push(PropTok::Or),
                    "not" => out.push(PropTok::Not),
                    "implies" => out.push(PropTok::Imp),
                    "iff" => out.push(PropTok::Iff),
                    _ => out.push(PropTok::Ident(word)),
                }
            }
            other => {
                return Err(LeanError::InvalidClaim(format!(
                    "unexpected character `{other}` in propositional claim"
                )));
            }
        }
    }
    Ok(out)
}

struct PropParser<'a> {
    toks: &'a [PropTok],
    pos: usize,
}

impl PropParser<'_> {
    fn parse_iff(&mut self) -> Result<PropAst, LeanError> {
        let mut lhs = self.parse_imp()?;
        while matches!(self.toks.get(self.pos), Some(PropTok::Iff)) {
            self.pos += 1;
            let rhs = self.parse_imp()?;
            lhs = PropAst::Iff(Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_imp(&mut self) -> Result<PropAst, LeanError> {
        let lhs = self.parse_or()?;
        if matches!(self.toks.get(self.pos), Some(PropTok::Imp)) {
            self.pos += 1;
            let rhs = self.parse_imp()?;
            Ok(PropAst::Imp(Box::new(lhs), Box::new(rhs)))
        } else {
            Ok(lhs)
        }
    }

    fn parse_or(&mut self) -> Result<PropAst, LeanError> {
        let mut lhs = self.parse_and()?;
        while matches!(self.toks.get(self.pos), Some(PropTok::Or)) {
            self.pos += 1;
            let rhs = self.parse_and()?;
            lhs = PropAst::Or(Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_and(&mut self) -> Result<PropAst, LeanError> {
        let mut lhs = self.parse_not()?;
        while matches!(self.toks.get(self.pos), Some(PropTok::And)) {
            self.pos += 1;
            let rhs = self.parse_not()?;
            lhs = PropAst::And(Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_not(&mut self) -> Result<PropAst, LeanError> {
        if matches!(self.toks.get(self.pos), Some(PropTok::Not)) {
            self.pos += 1;
            Ok(PropAst::Not(Box::new(self.parse_not()?)))
        } else {
            self.parse_atom()
        }
    }

    fn parse_atom(&mut self) -> Result<PropAst, LeanError> {
        match self.toks.get(self.pos) {
            Some(PropTok::Ident(s)) => {
                self.pos += 1;
                Ok(PropAst::Var(sanitize_lean_ident(s)))
            }
            Some(PropTok::True) => {
                self.pos += 1;
                Ok(PropAst::Const(true))
            }
            Some(PropTok::False) => {
                self.pos += 1;
                Ok(PropAst::Const(false))
            }
            Some(PropTok::LParen) => {
                self.pos += 1;
                let inner = self.parse_iff()?;
                if !matches!(self.toks.get(self.pos), Some(PropTok::RParen)) {
                    return Err(LeanError::InvalidClaim(
                        "missing closing `)` in propositional claim".to_owned(),
                    ));
                }
                self.pos += 1;
                Ok(inner)
            }
            _ => Err(LeanError::InvalidClaim(
                "unexpected token in propositional claim".to_owned(),
            )),
        }
    }
}

fn collect_prop_vars(ast: &PropAst, vars: &mut BTreeSet<String>) {
    match ast {
        PropAst::Var(v) => {
            vars.insert(v.clone());
        }
        PropAst::Const(_) => {}
        PropAst::Not(a) => collect_prop_vars(a, vars),
        PropAst::And(a, b) | PropAst::Or(a, b) | PropAst::Imp(a, b) | PropAst::Iff(a, b) => {
            collect_prop_vars(a, vars);
            collect_prop_vars(b, vars);
        }
    }
}

fn format_prop_lean(ast: &PropAst) -> String {
    match ast {
        PropAst::Var(v) => v.clone(),
        PropAst::Const(true) => "True".to_owned(),
        PropAst::Const(false) => "False".to_owned(),
        PropAst::Not(a) => format!("(¬{})", format_prop_lean(a)),
        PropAst::And(a, b) => format!("({} ∧ {})", format_prop_lean(a), format_prop_lean(b)),
        PropAst::Or(a, b) => format!("({} ∨ {})", format_prop_lean(a), format_prop_lean(b)),
        PropAst::Imp(a, b) => format!("({} → {})", format_prop_lean(a), format_prop_lean(b)),
        PropAst::Iff(a, b) => format!("({} ↔ {})", format_prop_lean(a), format_prop_lean(b)),
    }
}

fn emit_prop_theorem(theorem_name: &str, raw: &str) -> Result<String, LeanError> {
    let safe_name = sanitize_lean_ident(theorem_name);
    let toks = tokenize_prop(raw)?;
    if toks.is_empty() {
        return Err(LeanError::InvalidClaim(
            "empty propositional formula".to_owned(),
        ));
    }
    let mut parser = PropParser {
        toks: &toks,
        pos: 0,
    };
    let ast = parser.parse_iff()?;
    if parser.pos != toks.len() {
        return Err(LeanError::InvalidClaim(
            "unexpected trailing tokens in propositional claim".to_owned(),
        ));
    }
    let mut vars = BTreeSet::new();
    collect_prop_vars(&ast, &mut vars);
    let lean_prop = format_prop_lean(&ast);
    let binders = if vars.is_empty() {
        String::new()
    } else {
        let joined: Vec<String> = vars.into_iter().collect();
        format!(" ({} : Prop)", joined.join(" "))
    };
    Ok(format!(
        "theorem {safe_name}{binders} : {lean_prop} := by\n  tauto\n"
    ))
}

fn contains_var(arena: &Arena, id: ExprId) -> bool {
    match arena.get(id) {
        Node::Symbol(_) => true,
        Node::Add(xs) | Node::Mul(xs) | Node::Apply(_, xs) => {
            xs.iter().any(|&c| contains_var(arena, c))
        }
        Node::Pow(a, b) | Node::Rel(_, a, b) => contains_var(arena, *a) || contains_var(arena, *b),
        Node::Matrix { entries, .. } => entries.iter().any(|&c| contains_var(arena, c)),
        Node::Integer(_) | Node::Rational(_) | Node::Constant(_) | Node::Str(_) => false,
    }
}

fn contains_nonlinear(arena: &Arena, id: ExprId) -> bool {
    match arena.get(id) {
        Node::Pow(base, exp) => {
            let nonlin_pow = contains_var(arena, *base)
                && !matches!(arena.get(*exp), Node::Integer(k) if k.to_i64() == Some(1) || k.is_zero());
            nonlin_pow
                || contains_var(arena, *exp)
                || contains_nonlinear(arena, *base)
                || contains_nonlinear(arena, *exp)
        }
        Node::Mul(xs) => {
            let var_factors = xs.iter().filter(|&&c| contains_var(arena, c)).count();
            var_factors >= 2 || xs.iter().any(|&c| contains_nonlinear(arena, c))
        }
        Node::Add(xs) | Node::Apply(_, xs) => xs.iter().any(|&c| contains_nonlinear(arena, c)),
        Node::Rel(_, a, b) => contains_nonlinear(arena, *a) || contains_nonlinear(arena, *b),
        Node::Matrix { entries, .. } => entries.iter().any(|&c| contains_nonlinear(arena, c)),
        Node::Integer(_)
        | Node::Rational(_)
        | Node::Symbol(_)
        | Node::Constant(_)
        | Node::Str(_) => false,
    }
}

fn collect_vars(arena: &Arena, syms: &SymbolTable, id: ExprId, out: &mut BTreeSet<String>) {
    match arena.get(id) {
        Node::Symbol(s) => {
            out.insert(sanitize_lean_ident(syms.name(*s)));
        }
        Node::Add(xs) | Node::Mul(xs) | Node::Apply(_, xs) => {
            for &x in xs {
                collect_vars(arena, syms, x, out);
            }
        }
        Node::Pow(a, b) | Node::Rel(_, a, b) => {
            collect_vars(arena, syms, *a, out);
            collect_vars(arena, syms, *b, out);
        }
        Node::Matrix { entries, .. } => {
            for &x in entries {
                collect_vars(arena, syms, x, out);
            }
        }
        Node::Integer(_) | Node::Rational(_) | Node::Constant(_) | Node::Str(_) => {}
    }
}

fn contains_non_int(arena: &Arena, id: ExprId) -> bool {
    match arena.get(id) {
        Node::Rational(_) | Node::Constant(Constant::Pi | Constant::E | Constant::EulerGamma) => {
            true
        }
        Node::Apply(Func::Builtin(bf), args) => {
            matches!(
                bf,
                BuiltinFn::Sin | BuiltinFn::Cos | BuiltinFn::Tan | BuiltinFn::Exp | BuiltinFn::Ln
            ) || args.iter().any(|&a| contains_non_int(arena, a))
        }
        Node::Add(xs) | Node::Mul(xs) | Node::Apply(_, xs) => {
            xs.iter().any(|&x| contains_non_int(arena, x))
        }
        Node::Pow(a, b) => {
            let neg_or_frac_exp = matches!(arena.get(*b), Node::Integer(k) if k.is_negative())
                || matches!(arena.get(*b), Node::Rational(_));
            neg_or_frac_exp || contains_non_int(arena, *a) || contains_non_int(arena, *b)
        }
        Node::Rel(_, a, b) => contains_non_int(arena, *a) || contains_non_int(arena, *b),
        Node::Matrix { entries, .. } => entries.iter().any(|&x| contains_non_int(arena, x)),
        Node::Integer(_) | Node::Symbol(_) | Node::Constant(_) | Node::Str(_) => false,
    }
}

fn sanitize_lean_ident(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() || out.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        out.insert_str(0, "m_");
    }
    if FORBIDDEN_LEAN_KEYWORDS.contains(&out.as_str()) {
        out.insert_str(0, "m_");
    }
    out
}
