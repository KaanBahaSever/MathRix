//! CoreIR evaluator integration for all 13 `mathrix-structures` built-in functions.

use mathrix_ir::{
    Arena, BuiltinFn, CancelToken, Constant, ExprId, Func, Interrupted, Node, SymbolTable,
};

use crate::{
    MeasureValue, StructureError, format_mask, group_check, lebesgue_measure, parse_real_set,
    ring_check, sat, set_classify, sigma_algebra_check, sigma_algebra_generate, tautology,
    topology_boundary, topology_check, topology_closure, topology_interior, truth_table,
};

/// Evaluates all `mathrix-structures` calls embedded inside `expr`.
pub fn eval_structure_calls(
    arena: &mut Arena,
    syms: &SymbolTable,
    expr: ExprId,
    cancel: &CancelToken,
) -> Result<ExprId, StructureError> {
    if cancel.is_cancelled() {
        return Err(StructureError::Interrupted(Interrupted::Cancelled));
    }
    match arena.get(expr).clone() {
        Node::Integer(_)
        | Node::Rational(_)
        | Node::Symbol(_)
        | Node::Constant(_)
        | Node::Str(_) => Ok(expr),
        Node::Add(xs) => {
            let mut out = Vec::with_capacity(xs.len());
            for &x in &xs {
                out.push(eval_structure_calls(arena, syms, x, cancel)?);
            }
            Ok(arena.add(out)?)
        }
        Node::Mul(xs) => {
            let mut out = Vec::with_capacity(xs.len());
            for &x in &xs {
                out.push(eval_structure_calls(arena, syms, x, cancel)?);
            }
            Ok(arena.mul(out)?)
        }
        Node::Pow(b, e) => {
            let nb = eval_structure_calls(arena, syms, b, cancel)?;
            let ne = eval_structure_calls(arena, syms, e, cancel)?;
            Ok(arena.pow(nb, ne)?)
        }
        Node::Rel(op, l, r) => {
            let nl = eval_structure_calls(arena, syms, l, cancel)?;
            let nr = eval_structure_calls(arena, syms, r, cancel)?;
            Ok(arena.rel(op, nl, nr)?)
        }
        Node::Matrix {
            rows,
            cols,
            entries,
        } => {
            let mut out = Vec::with_capacity(entries.len());
            for &x in &entries {
                out.push(eval_structure_calls(arena, syms, x, cancel)?);
            }
            Ok(arena.matrix(rows, cols, out)?)
        }
        Node::Apply(Func::Builtin(bf), args) => match bf {
            BuiltinFn::LebesgueMeasure if args.len() == 1 => {
                let s = extract_str(arena, syms, args[0])?;
                let set = parse_real_set(&s)?;
                match lebesgue_measure(&set) {
                    MeasureValue::Finite(q) => Ok(arena.rat(q)?),
                    MeasureValue::Infinite => Ok(arena.constant(Constant::Infinity)?),
                }
            }
            BuiltinFn::SetClassify if args.len() == 1 => {
                let s = extract_str(arena, syms, args[0])?;
                let set = parse_real_set(&s)?;
                let cls = set_classify(&set);
                Ok(arena.str_lit(cls.summary)?)
            }
            BuiltinFn::TopologyCheck if args.len() == 2 => {
                let n = extract_usize(arena, args[0])?;
                let opens = extract_mask_family_u32(arena, args[1])?;
                let res = topology_check(n, &opens)?;
                if res.valid {
                    let msg = format!(
                        "valid topology (connected={}, T0={}, T1={}, T2={}, T3={}, T4={})",
                        res.connected, res.t0, res.t1, res.t2, res.t3, res.t4
                    );
                    Ok(arena.str_lit(msg)?)
                } else {
                    let msg = format!(
                        "refuted: {}",
                        res.counterexample
                            .unwrap_or_else(|| "invalid topology".to_owned())
                    );
                    Ok(arena.str_lit(msg)?)
                }
            }
            BuiltinFn::TopologyInterior if args.len() == 3 => {
                let n = extract_usize(arena, args[0])?;
                let opens = extract_mask_family_u32(arena, args[1])?;
                let sub = extract_mask_u32(arena, args[2])?;
                let out = topology_interior(n, &opens, sub)?;
                Ok(arena.str_lit(format_mask(u64::from(out), n))?)
            }
            BuiltinFn::TopologyClosure if args.len() == 3 => {
                let n = extract_usize(arena, args[0])?;
                let opens = extract_mask_family_u32(arena, args[1])?;
                let sub = extract_mask_u32(arena, args[2])?;
                let out = topology_closure(n, &opens, sub)?;
                Ok(arena.str_lit(format_mask(u64::from(out), n))?)
            }
            BuiltinFn::TopologyBoundary if args.len() == 3 => {
                let n = extract_usize(arena, args[0])?;
                let opens = extract_mask_family_u32(arena, args[1])?;
                let sub = extract_mask_u32(arena, args[2])?;
                let out = topology_boundary(n, &opens, sub)?;
                Ok(arena.str_lit(format_mask(u64::from(out), n))?)
            }
            BuiltinFn::SigmaAlgebraCheck if args.len() == 2 => {
                let n = extract_usize(arena, args[0])?;
                let fam = extract_mask_family_u64(arena, args[1])?;
                let res = sigma_algebra_check(n, &fam)?;
                if res.valid {
                    let msg = format!(
                        "valid sigma-algebra (atoms={}, size={})",
                        res.atom_count, res.size
                    );
                    Ok(arena.str_lit(msg)?)
                } else {
                    let msg = format!(
                        "refuted: {}",
                        res.counterexample
                            .unwrap_or_else(|| "invalid sigma-algebra".to_owned())
                    );
                    Ok(arena.str_lit(msg)?)
                }
            }
            BuiltinFn::SigmaAlgebraGenerate if args.len() == 2 => {
                let n = extract_usize(arena, args[0])?;
                let gens = extract_mask_family_u64(arena, args[1])?;
                let res = sigma_algebra_generate(n, &gens)?;
                let atom_cnt = arena.int(res.atom_count as i64)?;
                let size_e = arena.int(res.size)?;
                let atoms_str = res
                    .atoms
                    .iter()
                    .map(|&m| format_mask(m, n))
                    .collect::<Vec<_>>()
                    .join(", ");
                let atoms_e = arena.str_lit(atoms_str)?;
                Ok(arena.apply_builtin(BuiltinFn::List, vec![atom_cnt, size_e, atoms_e])?)
            }
            BuiltinFn::GroupCheck if args.len() == 1 => {
                let tbl = extract_cayley_table(arena, args[0])?;
                let res = group_check(&tbl)?;
                if res.valid {
                    let sg_info = if res.subgroups_enumerated {
                        format!(
                            "subgroups={}, normal={}",
                            res.subgroups.len(),
                            res.normal_subgroups.len()
                        )
                    } else {
                        "subgroups=not_enumerated(order>24)".to_owned()
                    };
                    let msg = format!(
                        "valid group (order={}, identity={}, abelian={}, {sg_info})",
                        res.order,
                        res.identity.unwrap_or(0),
                        res.abelian,
                    );
                    Ok(arena.str_lit(msg)?)
                } else {
                    let msg = format!(
                        "refuted: {}",
                        res.counterexample
                            .unwrap_or_else(|| "invalid group".to_owned())
                    );
                    Ok(arena.str_lit(msg)?)
                }
            }
            BuiltinFn::RingCheck if args.len() == 2 => {
                let add = extract_cayley_table(arena, args[0])?;
                let mul = extract_cayley_table(arena, args[1])?;
                let res = ring_check(&add, &mul)?;
                if res.valid {
                    let msg = format!(
                        "valid ring (order={}, commutative={}, unity={}, integral_domain={}, field={}, units={:?}, zero_divisors={:?})",
                        res.order,
                        res.commutative,
                        res.has_unity,
                        res.is_integral_domain,
                        res.is_field,
                        res.units,
                        res.zero_divisors
                    );
                    Ok(arena.str_lit(msg)?)
                } else {
                    let msg = format!(
                        "refuted: {}",
                        res.counterexample
                            .unwrap_or_else(|| "invalid ring".to_owned())
                    );
                    Ok(arena.str_lit(msg)?)
                }
            }
            BuiltinFn::Tautology if args.len() == 1 => {
                let s = extract_str(arena, syms, args[0])?;
                let res = tautology(&s)?;
                if res.is_tautology {
                    Ok(arena.constant(Constant::True)?)
                } else {
                    let f = arena.constant(Constant::False)?;
                    let ce = arena.str_lit(res.counterexample.unwrap_or_default())?;
                    Ok(arena.apply_builtin(BuiltinFn::List, vec![f, ce])?)
                }
            }
            BuiltinFn::Sat if args.len() == 1 => {
                let s = extract_str(arena, syms, args[0])?;
                let res = sat(&s)?;
                if res.satisfiable {
                    let t = arena.constant(Constant::True)?;
                    let m = arena.str_lit(res.model.unwrap_or_default())?;
                    Ok(arena.apply_builtin(BuiltinFn::List, vec![t, m])?)
                } else {
                    Ok(arena.constant(Constant::False)?)
                }
            }
            BuiltinFn::TruthTable if args.len() == 1 => {
                let s = extract_str(arena, syms, args[0])?;
                let tt = truth_table(&s)?;
                let mut lines = Vec::with_capacity(tt.rows.len() + 1);
                lines.push(format!("{} | out", tt.vars.join(" ")));
                for r in &tt.rows {
                    let vals = r
                        .assignment
                        .iter()
                        .map(|&b| if b { "T" } else { "F" })
                        .collect::<Vec<_>>()
                        .join(" ");
                    lines.push(format!("{vals} | {}", if r.value { "T" } else { "F" }));
                }
                Ok(arena.str_lit(lines.join("; "))?)
            }
            _ => {
                let mut out = Vec::with_capacity(args.len());
                for &a in &args {
                    out.push(eval_structure_calls(arena, syms, a, cancel)?);
                }
                Ok(arena.intern(Node::Apply(Func::Builtin(bf), out.into_boxed_slice()))?)
            }
        },
        Node::Apply(f, args) => {
            let mut out = Vec::with_capacity(args.len());
            for &a in &args {
                out.push(eval_structure_calls(arena, syms, a, cancel)?);
            }
            Ok(arena.intern(Node::Apply(f, out.into_boxed_slice()))?)
        }
    }
}

fn extract_str(arena: &Arena, syms: &SymbolTable, id: ExprId) -> Result<String, StructureError> {
    match arena.get(id) {
        Node::Str(s) => Ok(s.to_string()),
        Node::Symbol(s) => Ok(syms.name(*s).to_owned()),
        _ => Err(StructureError::Domain(
            "expected string literal argument".to_owned(),
        )),
    }
}

fn extract_usize(arena: &Arena, id: ExprId) -> Result<usize, StructureError> {
    match arena.get(id) {
        Node::Integer(i) => i
            .to_i64()
            .and_then(|v| usize::try_from(v).ok())
            .ok_or_else(|| StructureError::Domain("expected non-negative integer".to_owned())),
        _ => Err(StructureError::Domain(
            "expected non-negative integer".to_owned(),
        )),
    }
}

fn extract_cayley_table(arena: &Arena, id: ExprId) -> Result<Vec<Vec<usize>>, StructureError> {
    match arena.get(id) {
        Node::Matrix {
            rows,
            cols,
            entries,
        } => {
            let r = usize::from(*rows);
            let c = usize::from(*cols);
            let mut tbl = vec![vec![0usize; c]; r];
            for row in 0..r {
                for col in 0..c {
                    tbl[row][col] = extract_usize(arena, entries[row * c + col])?;
                }
            }
            Ok(tbl)
        }
        _ => Err(StructureError::Domain(
            "Cayley table must be a square integer matrix `[[...], ...]`".to_owned(),
        )),
    }
}

fn parse_subset_str_u64(raw: &str) -> Result<u64, StructureError> {
    let trimmed = raw
        .trim()
        .trim_start_matches(['[', '{'])
        .trim_end_matches([']', '}'])
        .trim();
    if trimmed.is_empty() {
        return Ok(0);
    }
    let mut mask = 0u64;
    for part in trimmed.split(',') {
        let elem: usize = part.trim().parse().map_err(|_| {
            StructureError::Domain(format!("invalid subset element `{}`", part.trim()))
        })?;
        if elem >= 62 {
            return Err(StructureError::Domain(format!(
                "element {elem} exceeds bitmask capacity"
            )));
        }
        mask |= 1u64 << elem;
    }
    Ok(mask)
}

fn parse_family_str_u64(raw: &str) -> Result<Vec<u64>, StructureError> {
    let s = raw.trim();
    let inner = s
        .strip_prefix('[')
        .and_then(|t| t.strip_suffix(']'))
        .or_else(|| s.strip_prefix('{').and_then(|t| t.strip_suffix('}')))
        .ok_or_else(|| {
            StructureError::Domain(format!(
                "expected nested subset list like \"[[], [0], [0,1]]\", got `{s}`"
            ))
        })?
        .trim();
    if inner.is_empty() {
        return Ok(Vec::new());
    }
    let mut masks = Vec::new();
    let mut depth = 0i32;
    let mut start = None;
    let mut expect_comma = false;
    for (i, ch) in inner.char_indices() {
        match ch {
            '[' | '{' => {
                if depth == 0 {
                    if expect_comma {
                        return Err(StructureError::Domain(format!(
                            "missing comma between subsets in `{s}`"
                        )));
                    }
                    start = Some(i);
                }
                depth += 1;
            }
            ']' | '}' => {
                depth -= 1;
                if depth < 0 {
                    return Err(StructureError::Domain(format!(
                        "unbalanced brackets in subset family `{s}`"
                    )));
                }
                if depth == 0
                    && let Some(st) = start.take()
                {
                    masks.push(parse_subset_str_u64(&inner[st..=i])?);
                    expect_comma = true;
                }
            }
            ',' if depth == 0 => {
                if !expect_comma {
                    return Err(StructureError::Domain(format!(
                        "unexpected comma in subset family `{s}`"
                    )));
                }
                expect_comma = false;
            }
            c if depth == 0 && c.is_whitespace() => {}
            other if depth == 0 => {
                return Err(StructureError::Domain(format!(
                    "expected nested subset brackets in family `{s}`, found unexpected `{other}`"
                )));
            }
            _ => {}
        }
    }
    if depth != 0 || (!masks.is_empty() && !expect_comma) {
        return Err(StructureError::Domain(format!(
            "malformed subset family `{s}`"
        )));
    }
    Ok(masks)
}

fn extract_mask_u64(arena: &Arena, id: ExprId) -> Result<u64, StructureError> {
    match arena.get(id) {
        Node::Str(s) => parse_subset_str_u64(s),
        Node::Integer(i) => {
            let v = i.to_i64().unwrap_or(-1);
            if v < 0 {
                return Err(StructureError::Domain(
                    "subset mask cannot be negative".to_owned(),
                ));
            }
            Ok(v as u64)
        }
        Node::Matrix {
            rows: 1, entries, ..
        } => {
            let mut mask = 0u64;
            for &e in entries {
                let elem = extract_usize(arena, e)?;
                if elem >= 62 {
                    return Err(StructureError::Domain("element index >= 62".to_owned()));
                }
                mask |= 1u64 << elem;
            }
            Ok(mask)
        }
        Node::Apply(Func::Builtin(BuiltinFn::List), args) => {
            let mut mask = 0u64;
            for &e in args {
                let elem = extract_usize(arena, e)?;
                if elem >= 62 {
                    return Err(StructureError::Domain("element index >= 62".to_owned()));
                }
                mask |= 1u64 << elem;
            }
            Ok(mask)
        }
        _ => Err(StructureError::Domain(
            "subset must be a string \"[0, 1]\", vector [0, 1], or list(0, 1)".to_owned(),
        )),
    }
}

fn extract_mask_u32(arena: &Arena, id: ExprId) -> Result<u32, StructureError> {
    let m = extract_mask_u64(arena, id)?;
    u32::try_from(m)
        .map_err(|_| StructureError::Domain("subset exceeds 32-bit topology limit".to_owned()))
}

fn extract_mask_family_u64(arena: &Arena, id: ExprId) -> Result<Vec<u64>, StructureError> {
    match arena.get(id) {
        Node::Str(s) => parse_family_str_u64(s),
        Node::Apply(Func::Builtin(BuiltinFn::List), args) => {
            let mut out = Vec::with_capacity(args.len());
            for &a in args {
                out.push(extract_mask_u64(arena, a)?);
            }
            Ok(out)
        }
        Node::Matrix {
            rows,
            cols,
            entries,
        } => {
            let mut out = Vec::with_capacity(usize::from(*rows));
            let c = usize::from(*cols);
            for r in 0..usize::from(*rows) {
                let mut mask = 0u64;
                for col in 0..c {
                    let elem = extract_usize(arena, entries[r * c + col])?;
                    if elem >= 62 {
                        return Err(StructureError::Domain("element index >= 62".to_owned()));
                    }
                    mask |= 1u64 << elem;
                }
                out.push(mask);
            }
            Ok(out)
        }
        _ => Err(StructureError::Domain(
            "subset family must be a string \"[[], [0], [0,1]]\" or list(...)".to_owned(),
        )),
    }
}

fn extract_mask_family_u32(arena: &Arena, id: ExprId) -> Result<Vec<u32>, StructureError> {
    let f64s = extract_mask_family_u64(arena, id)?;
    let mut out = Vec::with_capacity(f64s.len());
    for m in f64s {
        out.push(u32::try_from(m).map_err(|_| {
            StructureError::Domain("subset exceeds 32-bit topology limit".to_owned())
        })?);
    }
    Ok(out)
}
