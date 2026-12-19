//! CoreIR and mathematical claim emitter producing valid Lean 4 theorem source code.

use std::collections::BTreeSet;

use mathrix_ir::{
    Arena, BuiltinFn, Constant, EvalContext, ExprId, Func, Node, RelOp, SymbolTable, lower,
};
use mathrix_syntax::{ParseConfig, parse};

/// Emits a CoreIR expression into valid Lean 4 term syntax.
pub fn emit_lean4_expr(arena: &Arena, syms: &SymbolTable, id: ExprId) -> String {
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
            format!("(({n} : Rat) / ({d} : Rat))")
        }
        Node::Symbol(s) => sanitize_lean_ident(syms.name(*s)),
        Node::Constant(c) => match c {
            Constant::Pi => "Real.pi".to_owned(),
            Constant::E => "Real.exp 1".to_owned(),
            Constant::EulerGamma => "Real.eulerMascheroni".to_owned(),
            Constant::I => "Complex.I".to_owned(),
            Constant::Infinity => "(⊤ : EReal)".to_owned(),
            Constant::Undefined => "sorry".to_owned(),
            Constant::True => "True".to_owned(),
            Constant::False => "False".to_owned(),
        },
        Node::Add(xs) => {
            let parts: Vec<String> = xs
                .iter()
                .map(|&c| emit_lean4_expr(arena, syms, c))
                .collect();
            format!("({})", parts.join(" + "))
        }
        Node::Mul(xs) => {
            let parts: Vec<String> = xs
                .iter()
                .map(|&c| emit_lean4_expr(arena, syms, c))
                .collect();
            format!("({})", parts.join(" * "))
        }
        Node::Pow(b, e) => {
            let bs = emit_lean4_expr(arena, syms, *b);
            let es = emit_lean4_expr(arena, syms, *e);
            format!("({bs} ^ {es})")
        }
        Node::Rel(op, l, r) => {
            let ls = emit_lean4_expr(arena, syms, *l);
            let rs = emit_lean4_expr(arena, syms, *r);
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
                .map(|&a| emit_lean4_expr(arena, syms, a))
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
                    .map(|&a| emit_lean4_expr(arena, syms, a))
                    .collect();
                format!("({name} {})", rendered.join(" "))
            }
        }
        Node::Matrix { entries, .. } => {
            let rendered: Vec<String> = entries
                .iter()
                .map(|&a| emit_lean4_expr(arena, syms, a))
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
    let var_ty = if has_rat_or_real { "Real" } else { "Int" };
    let binders = if vars.is_empty() {
        String::new()
    } else {
        let joined: Vec<String> = vars.into_iter().collect();
        format!(" ({} : {var_ty})", joined.join(" "))
    };
    let body = emit_lean4_expr(arena, syms, claim_id);
    let prop = match arena.get(claim_id) {
        Node::Rel(_, _, _) | Node::Constant(Constant::True | Constant::False) => body,
        _ => format!("{body} = {body}"),
    };
    let proof_tactic = tactic.unwrap_or(if has_rat_or_real {
        "ring_nf"
    } else if binders.is_empty() {
        "decide"
    } else {
        "omega"
    });
    format!("theorem {safe_name}{binders} : {prop} := by\n  {proof_tactic}\n")
}

/// Emits a valid Lean 4 `theorem` directly from a MathRix claim string (algebraic equality,
/// inequality, or propositional formula).
pub fn emit_lean4_from_claim(theorem_name: &str, claim: &str) -> String {
    let trimmed = claim.trim();
    // If the claim already looks like raw Lean 4 source (`theorem ...`), pass it through cleanly.
    if trimmed.starts_with("theorem ") || trimmed.starts_with("lemma ") {
        return format!("{trimmed}\n");
    }
    // Propositional logic claim (`->`, `<->`, `!`, `&`, `|`).
    if trimmed.contains("->")
        || trimmed.contains("<->")
        || trimmed.contains('!')
        || trimmed.contains('&')
        || trimmed.contains('|')
    {
        return emit_prop_theorem(theorem_name, trimmed);
    }

    let normalized = trimmed.replace("==", "=");
    let parsed = parse(&normalized, &ParseConfig::default());
    if !parsed.ast.has_errors() {
        let mut arena = Arena::default();
        let mut syms = SymbolTable::new();
        if let Ok(id) = lower(&parsed.ast, &mut arena, &mut syms, &EvalContext::default()) {
            return emit_lean4_theorem(theorem_name, &arena, &syms, id, None);
        }
    }

    let safe_name = sanitize_lean_ident(theorem_name);
    format!("theorem {safe_name} : {normalized} := by\n  omega\n")
}

fn emit_prop_theorem(theorem_name: &str, raw: &str) -> String {
    let safe_name = sanitize_lean_ident(theorem_name);
    let mut vars = BTreeSet::new();
    let mut cur = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphabetic() || ch == '_' {
            cur.push(ch);
        } else if !cur.is_empty() {
            let low = cur.to_ascii_lowercase();
            if !matches!(
                low.as_str(),
                "and" | "or" | "not" | "implies" | "iff" | "true" | "false"
            ) {
                vars.insert(cur.clone());
            }
            cur.clear();
        }
    }
    if !cur.is_empty() {
        let low = cur.to_ascii_lowercase();
        if !matches!(
            low.as_str(),
            "and" | "or" | "not" | "implies" | "iff" | "true" | "false"
        ) {
            vars.insert(cur);
        }
    }
    let lean_prop = raw
        .replace("<->", "↔")
        .replace("->", "→")
        .replace('&', "∧")
        .replace('|', "∨")
        .replace('!', "¬");
    let binders = if vars.is_empty() {
        String::new()
    } else {
        let joined: Vec<String> = vars.into_iter().collect();
        format!(" ({} : Prop)", joined.join(" "))
    };
    format!("theorem {safe_name}{binders} : {lean_prop} := by\n  tauto\n")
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
        Node::Pow(a, b) | Node::Rel(_, a, b) => {
            contains_non_int(arena, *a) || contains_non_int(arena, *b)
        }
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
    out
}
