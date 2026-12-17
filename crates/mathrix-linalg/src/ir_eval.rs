//! CoreIR evaluation bridge for matrices, vectors, and linear-algebra built-in functions.

use mathrix_ir::{
    Arena, BuiltinFn, CancelToken, Constant, DomainMode, ExprId, Func, Node, SymbolTable,
};
use mathrix_num::Rational;

use crate::{
    LinalgError, Matrix, cross_exact, det_exact, dot_exact, eig_numeric, inv_exact, lu_numeric,
    matsolve_exact, norm_sq_exact, nullspace_exact, pow_exact, qr_numeric, rank_exact, rref_exact,
    svd_numeric, trace_exact,
};

/// Evaluates all matrix operations (`+`, `-`, `*`, `^k`) and linear-algebra built-in calls
/// (`det`, `inv`, `transpose`, `trace`, `rank`, `rref`, `eig`, `nullspace`, `lu`, `qr`, `svd`,
/// `dot`, `cross`, `norm`, `matsolve`) bottom-up inside `arena`.
#[allow(clippy::only_used_in_recursion)]
pub fn eval_linalg_calls(
    arena: &mut Arena,
    syms: &SymbolTable,
    expr: ExprId,
    domain: DomainMode,
    cancel: &CancelToken,
) -> Result<ExprId, LinalgError> {
    if cancel.is_cancelled() {
        return Err(LinalgError::Interrupted(mathrix_ir::Interrupted::Cancelled));
    }
    match arena.get(expr).clone() {
        Node::Integer(_)
        | Node::Rational(_)
        | Node::Symbol(_)
        | Node::Constant(_)
        | Node::Str(_) => Ok(expr),
        Node::Matrix {
            rows,
            cols,
            entries,
        } => {
            let mut changed = false;
            let mut next = Vec::with_capacity(entries.len());
            for &e in &entries {
                let ne = eval_linalg_calls(arena, syms, e, domain, cancel)?;
                if ne != e {
                    changed = true;
                }
                next.push(ne);
            }
            if changed {
                Ok(arena.matrix(rows, cols, next)?)
            } else {
                Ok(expr)
            }
        }
        Node::Add(xs) => {
            let mut evaled = Vec::with_capacity(xs.len());
            for &c in &xs {
                evaled.push(eval_linalg_calls(arena, syms, c, domain, cancel)?);
            }
            let has_mat = evaled
                .iter()
                .any(|&id| matches!(arena.get(id), Node::Matrix { .. }));
            if !has_mat {
                return Ok(arena.add(evaled)?);
            }
            eval_matrix_sum(arena, &evaled)
        }
        Node::Mul(xs) => {
            let mut evaled = Vec::with_capacity(xs.len());
            for &c in &xs {
                evaled.push(eval_linalg_calls(arena, syms, c, domain, cancel)?);
            }
            let has_mat = evaled
                .iter()
                .any(|&id| matches!(arena.get(id), Node::Matrix { .. }));
            if !has_mat {
                return Ok(arena.mul(evaled)?);
            }
            eval_matrix_product(arena, &evaled)
        }
        Node::Pow(base, exp) => {
            let eb = eval_linalg_calls(arena, syms, base, domain, cancel)?;
            let ee = eval_linalg_calls(arena, syms, exp, domain, cancel)?;
            if matches!(arena.get(eb), Node::Matrix { .. }) {
                return eval_matrix_pow(arena, eb, ee);
            }
            Ok(arena.pow(eb, ee)?)
        }
        Node::Rel(op, l, r) => {
            let el = eval_linalg_calls(arena, syms, l, domain, cancel)?;
            let er = eval_linalg_calls(arena, syms, r, domain, cancel)?;
            Ok(arena.rel(op, el, er)?)
        }
        Node::Apply(Func::Builtin(bf), args) if is_linalg_builtin(bf) => {
            let mut evaled = Vec::with_capacity(args.len());
            for &a in &args {
                evaled.push(eval_linalg_calls(arena, syms, a, domain, cancel)?);
            }
            eval_linalg_builtin(arena, bf, &evaled, domain)
        }
        Node::Apply(f, args) => {
            let mut changed = false;
            let mut next = Vec::with_capacity(args.len());
            for &a in &args {
                let na = eval_linalg_calls(arena, syms, a, domain, cancel)?;
                if na != a {
                    changed = true;
                }
                next.push(na);
            }
            if changed {
                Ok(arena.intern(Node::Apply(f, next.into_boxed_slice()))?)
            } else {
                Ok(expr)
            }
        }
    }
}

fn is_linalg_builtin(bf: BuiltinFn) -> bool {
    matches!(
        bf,
        BuiltinFn::Det
            | BuiltinFn::Inv
            | BuiltinFn::Transpose
            | BuiltinFn::Trace
            | BuiltinFn::Rank
            | BuiltinFn::Rref
            | BuiltinFn::Eig
            | BuiltinFn::Nullspace
            | BuiltinFn::Lu
            | BuiltinFn::Qr
            | BuiltinFn::Svd
            | BuiltinFn::Dot
            | BuiltinFn::Cross
            | BuiltinFn::Norm
            | BuiltinFn::MatSolve
    )
}

fn eval_matrix_sum(arena: &mut Arena, terms: &[ExprId]) -> Result<ExprId, LinalgError> {
    let mut iter = terms.iter().copied();
    let first = iter.next().expect("Add has >= 2 terms");
    let Node::Matrix {
        rows,
        cols,
        entries,
    } = arena.get(first).clone()
    else {
        return Err(LinalgError::DimensionMismatch(
            "cannot add scalar and matrix".to_owned(),
        ));
    };
    let mut acc: Vec<ExprId> = entries.to_vec();
    for term in iter {
        let Node::Matrix {
            rows: r2,
            cols: c2,
            entries: e2,
        } = arena.get(term).clone()
        else {
            return Err(LinalgError::DimensionMismatch(
                "cannot add matrix and scalar".to_owned(),
            ));
        };
        if r2 != rows || c2 != cols {
            return Err(LinalgError::DimensionMismatch(format!(
                "cannot add {rows}×{cols} and {r2}×{c2}"
            )));
        }
        for i in 0..acc.len() {
            acc[i] = arena.add(vec![acc[i], e2[i]])?;
        }
    }
    Ok(arena.matrix(rows, cols, acc)?)
}

fn eval_matrix_product(arena: &mut Arena, factors: &[ExprId]) -> Result<ExprId, LinalgError> {
    let mut scalar_factors = Vec::new();
    let mut matrices: Vec<(u16, u16, Vec<ExprId>)> = Vec::new();
    for &f in factors {
        if let Node::Matrix {
            rows,
            cols,
            entries,
        } = arena.get(f).clone()
        {
            matrices.push((rows, cols, entries.to_vec()));
        } else {
            scalar_factors.push(f);
        }
    }
    if matrices.is_empty() {
        return Ok(arena.mul(factors.to_vec())?);
    }

    // Multiply matrices strictly left-to-right (preserving non-commutativity!).
    let mut it = matrices.into_iter();
    let (cur_r, mut cur_c, mut cur_e) = it.next().expect("non-empty matrices");
    for (rhs_r, rhs_c, rhs_e) in it {
        if cur_c != rhs_r {
            return Err(LinalgError::DimensionMismatch(format!(
                "cannot multiply {cur_r}×{cur_c} by {rhs_r}×{rhs_c}"
            )));
        }
        let r_cnt = usize::from(cur_r);
        let k_cnt = usize::from(cur_c);
        let c_cnt = usize::from(rhs_c);
        let mut next = Vec::with_capacity(r_cnt * c_cnt);
        for i in 0..r_cnt {
            for j in 0..c_cnt {
                let mut prods = Vec::with_capacity(k_cnt);
                for k in 0..k_cnt {
                    prods.push(arena.mul(vec![cur_e[i * k_cnt + k], rhs_e[k * c_cnt + j]])?);
                }
                next.push(arena.add(prods)?);
            }
        }
        cur_c = rhs_c;
        cur_e = next;
    }

    // Apply all scalar factors uniformly to every entry.
    if !scalar_factors.is_empty() {
        let sc = if scalar_factors.len() == 1 {
            scalar_factors[0]
        } else {
            arena.mul(scalar_factors)?
        };
        for cell in &mut cur_e {
            *cell = arena.mul(vec![sc, *cell])?;
        }
    }

    Ok(arena.matrix(cur_r, cur_c, cur_e)?)
}

fn eval_matrix_pow(
    arena: &mut Arena,
    mat_id: ExprId,
    exp_id: ExprId,
) -> Result<ExprId, LinalgError> {
    let Node::Integer(k_big) = arena.get(exp_id).clone() else {
        return Err(LinalgError::InvalidPower);
    };
    let Some(k) = k_big.to_i64() else {
        return Err(LinalgError::InvalidPower);
    };
    if k.abs() > 64 {
        return Err(LinalgError::InvalidPower);
    }
    if let Ok(m_rat) = expr_to_rat_matrix(arena, mat_id) {
        return match pow_exact(&m_rat, k) {
            Ok(out) => rat_matrix_to_expr(arena, &out),
            Err(LinalgError::SingularMatrix) => Ok(arena.constant(Constant::Undefined)?),
            Err(e) => Err(e),
        };
    }
    if k == 0 {
        let (rows, cols, _) = extract_ir_matrix(arena, mat_id)?;
        if rows != cols {
            return Err(LinalgError::NotSquare {
                rows: usize::from(rows),
                cols: usize::from(cols),
            });
        }
        let eye = Matrix::identity_exact(usize::from(rows))?;
        return rat_matrix_to_expr(arena, &eye);
    }
    if k > 0 {
        let mut acc = mat_id;
        for _ in 1..k {
            acc = eval_matrix_product(arena, &[acc, mat_id])?;
        }
        return Ok(acc);
    }
    Err(LinalgError::NonNumericEntry(
        "negative power of a symbolic matrix is not yet supported".to_owned(),
    ))
}

fn eval_linalg_builtin(
    arena: &mut Arena,
    bf: BuiltinFn,
    args: &[ExprId],
    domain: DomainMode,
) -> Result<ExprId, LinalgError> {
    match (bf, args) {
        (BuiltinFn::Transpose, [a]) => {
            let (rows, cols, entries) = extract_ir_matrix(arena, *a)?;
            let r_cnt = usize::from(rows);
            let c_cnt = usize::from(cols);
            let mut out = Vec::with_capacity(entries.len());
            for c in 0..c_cnt {
                for r in 0..r_cnt {
                    out.push(entries[r * c_cnt + c]);
                }
            }
            Ok(arena.matrix(cols, rows, out)?)
        }
        (BuiltinFn::Trace, [a]) => {
            if let Ok(m) = expr_to_rat_matrix(arena, *a) {
                return Ok(arena.rat(trace_exact(&m)?)?);
            }
            let (rows, cols, entries) = extract_ir_matrix(arena, *a)?;
            if rows != cols {
                return Err(LinalgError::NotSquare {
                    rows: usize::from(rows),
                    cols: usize::from(cols),
                });
            }
            let n = usize::from(rows);
            let diag: Vec<ExprId> = (0..n).map(|i| entries[i * n + i]).collect();
            Ok(arena.add(diag)?)
        }
        (BuiltinFn::Det, [a]) => {
            if let Ok(m) = expr_to_rat_matrix(arena, *a) {
                return Ok(arena.rat(det_exact(&m)?)?);
            }
            // Symbolic fallback for 1×1, 2×2, 3×3 matrices.
            let (rows, cols, e) = extract_ir_matrix(arena, *a)?;
            if rows != cols {
                return Err(LinalgError::NotSquare {
                    rows: usize::from(rows),
                    cols: usize::from(cols),
                });
            }
            match rows {
                1 => Ok(e[0]),
                2 => {
                    let ad = arena.mul(vec![e[0], e[3]])?;
                    let bc = arena.mul(vec![e[1], e[2]])?;
                    Ok(arena.sub(ad, bc)?)
                }
                3 => {
                    let m0 = {
                        let p1 = arena.mul(vec![e[4], e[8]])?;
                        let p2 = arena.mul(vec![e[5], e[7]])?;
                        let d = arena.sub(p1, p2)?;
                        arena.mul(vec![e[0], d])?
                    };
                    let m1 = {
                        let p1 = arena.mul(vec![e[3], e[8]])?;
                        let p2 = arena.mul(vec![e[5], e[6]])?;
                        let d = arena.sub(p1, p2)?;
                        let prod = arena.mul(vec![e[1], d])?;
                        arena.neg(prod)?
                    };
                    let m2 = {
                        let p1 = arena.mul(vec![e[3], e[7]])?;
                        let p2 = arena.mul(vec![e[4], e[6]])?;
                        let d = arena.sub(p1, p2)?;
                        arena.mul(vec![e[2], d])?
                    };
                    Ok(arena.add(vec![m0, m1, m2])?)
                }
                _ => Err(LinalgError::NonNumericEntry(
                    "symbolic determinant supported up to 3×3".to_owned(),
                )),
            }
        }
        (BuiltinFn::Inv, [a]) => {
            let m = expr_to_rat_matrix(arena, *a)?;
            match inv_exact(&m) {
                Ok(inv) => rat_matrix_to_expr(arena, &inv),
                Err(LinalgError::SingularMatrix) => Ok(arena.constant(Constant::Undefined)?),
                Err(e) => Err(e),
            }
        }
        (BuiltinFn::Rref, [a]) => {
            let m = expr_to_rat_matrix(arena, *a)?;
            let (r, _) = rref_exact(&m);
            rat_matrix_to_expr(arena, &r)
        }
        (BuiltinFn::Rank, [a]) => {
            let m = expr_to_rat_matrix(arena, *a)?;
            let r = i64::try_from(rank_exact(&m)).unwrap_or(0);
            Ok(arena.int(r)?)
        }
        (BuiltinFn::Nullspace, [a]) => {
            let m = expr_to_rat_matrix(arena, *a)?;
            let basis = nullspace_exact(&m);
            let mut vecs = Vec::with_capacity(basis.len());
            for v in basis {
                let mut cells = Vec::with_capacity(v.len());
                for val in v {
                    cells.push(arena.rat(val)?);
                }
                let cols = u16::try_from(cells.len()).unwrap_or(1);
                vecs.push(arena.matrix(1, cols, cells)?);
            }
            Ok(arena.apply_builtin(BuiltinFn::List, vecs)?)
        }
        (BuiltinFn::MatSolve, [a, b]) => {
            let ma = expr_to_rat_matrix(arena, *a)?;
            let mb = expr_to_rat_matrix(arena, *b)?;
            match matsolve_exact(&ma, &mb) {
                Ok(sol) => rat_matrix_to_expr(arena, &sol),
                Err(LinalgError::SingularMatrix) => Ok(arena.constant(Constant::Undefined)?),
                Err(e) => Err(e),
            }
        }
        (BuiltinFn::Dot, [u, v]) => {
            if let (Ok(vu), Ok(vv)) = (expr_to_rat_vec(arena, *u), expr_to_rat_vec(arena, *v)) {
                return Ok(arena.rat(dot_exact(&vu, &vv)?)?);
            }
            let eu = extract_ir_vec(arena, *u)?;
            let ev = extract_ir_vec(arena, *v)?;
            if eu.len() != ev.len() {
                return Err(LinalgError::InvalidVectorLength(format!(
                    "dot product requires equal lengths, got {} and {}",
                    eu.len(),
                    ev.len()
                )));
            }
            let mut terms = Vec::with_capacity(eu.len());
            for (&a, &b) in eu.iter().zip(ev.iter()) {
                terms.push(arena.mul(vec![a, b])?);
            }
            Ok(arena.add(terms)?)
        }
        (BuiltinFn::Cross, [u, v]) => {
            if let (Ok(vu), Ok(vv)) = (expr_to_rat_vec(arena, *u), expr_to_rat_vec(arena, *v)) {
                let c = cross_exact(&vu, &vv)?;
                let cells = vec![
                    arena.rat(c[0].clone())?,
                    arena.rat(c[1].clone())?,
                    arena.rat(c[2].clone())?,
                ];
                return Ok(arena.matrix(1, 3, cells)?);
            }
            let eu = extract_ir_vec(arena, *u)?;
            let ev = extract_ir_vec(arena, *v)?;
            if eu.len() != 3 || ev.len() != 3 {
                return Err(LinalgError::InvalidVectorLength(
                    "cross product requires 3D vectors".to_owned(),
                ));
            }
            let c0 = {
                let p1 = arena.mul(vec![eu[1], ev[2]])?;
                let p2 = arena.mul(vec![eu[2], ev[1]])?;
                arena.sub(p1, p2)?
            };
            let c1 = {
                let p1 = arena.mul(vec![eu[2], ev[0]])?;
                let p2 = arena.mul(vec![eu[0], ev[2]])?;
                arena.sub(p1, p2)?
            };
            let c2 = {
                let p1 = arena.mul(vec![eu[0], ev[1]])?;
                let p2 = arena.mul(vec![eu[1], ev[0]])?;
                arena.sub(p1, p2)?
            };
            Ok(arena.matrix(1, 3, vec![c0, c1, c2])?)
        }
        (BuiltinFn::Norm, [v]) => {
            if let Ok(m) = expr_to_rat_matrix(arena, *v) {
                let sq = norm_sq_exact(m.as_slice());
                let sq_id = arena.rat(sq)?;
                return Ok(arena.sqrt(sq_id)?);
            }
            let (_, _, entries) = extract_ir_matrix(arena, *v)?;
            let two = arena.int(2i64)?;
            let mut sqs = Vec::with_capacity(entries.len());
            for &e in &entries {
                sqs.push(arena.pow(e, two)?);
            }
            let sum = arena.add(sqs)?;
            Ok(arena.sqrt(sum)?)
        }
        (BuiltinFn::Lu, [a]) => {
            let m = expr_to_f64_matrix(arena, *a)?;
            let res = lu_numeric(&m)?;
            let p = f64_matrix_to_expr(arena, &res.p)?;
            let l = f64_matrix_to_expr(arena, &res.l)?;
            let u = f64_matrix_to_expr(arena, &res.u)?;
            Ok(arena.apply_builtin(BuiltinFn::List, vec![p, l, u])?)
        }
        (BuiltinFn::Qr, [a]) => {
            let m = expr_to_f64_matrix(arena, *a)?;
            let res = qr_numeric(&m)?;
            let q = f64_matrix_to_expr(arena, &res.q)?;
            let r = f64_matrix_to_expr(arena, &res.r)?;
            Ok(arena.apply_builtin(BuiltinFn::List, vec![q, r])?)
        }
        (BuiltinFn::Svd, [a]) => {
            let m = expr_to_f64_matrix(arena, *a)?;
            let res = svd_numeric(&m)?;
            let mut cells = Vec::with_capacity(res.s.len());
            for sv in res.s {
                cells.push(f64_to_expr(arena, sv)?);
            }
            let cols = u16::try_from(cells.len()).unwrap_or(1);
            Ok(arena.matrix(1, cols, cells)?)
        }
        (BuiltinFn::Eig, [a]) => eval_eig_ir(arena, *a, domain),
        _ => Err(LinalgError::DimensionMismatch(format!(
            "invalid arguments for `{}`",
            bf.code_name()
        ))),
    }
}

fn eval_eig_ir(
    arena: &mut Arena,
    mat_id: ExprId,
    domain: DomainMode,
) -> Result<ExprId, LinalgError> {
    // Exact algebraic closed form for 1×1 and 2×2 exact rational matrices!
    if let Ok(m) = expr_to_rat_matrix(arena, mat_id) {
        if !m.is_square() {
            return Err(LinalgError::NotSquare {
                rows: m.rows(),
                cols: m.cols(),
            });
        }
        if m.rows() == 1 {
            let v = arena.rat(m.get(0, 0).clone())?;
            return Ok(arena.apply_builtin(BuiltinFn::List, vec![v])?);
        }
        if m.rows() == 2 {
            let tr = m.get(0, 0) + m.get(1, 1);
            let det = (m.get(0, 0) * m.get(1, 1)) - (m.get(0, 1) * m.get(1, 0));
            let four = Rational::from(4i64);
            let disc = (&tr * &tr) - (&four * &det);
            let half = Rational::from_i64_pair(1, 2).expect("1/2");
            let half_tr = arena.rat(&tr * &half)?;
            if disc.is_zero() {
                return Ok(arena.apply_builtin(BuiltinFn::List, vec![half_tr, half_tr])?);
            }
            if disc.is_positive() {
                let d_id = arena.rat(disc)?;
                let sd = arena.sqrt(d_id)?;
                let h_id = arena.rat(half)?;
                let delta = arena.mul(vec![h_id, sd])?;
                let l1 = arena.add(vec![half_tr, delta])?;
                let l2 = arena.sub(half_tr, delta)?;
                return Ok(arena.apply_builtin(BuiltinFn::List, vec![l1, l2])?);
            }
            // `disc < 0`: complex conjugate pair `(tr ± sqrt(-disc)*i) / 2`.
            if domain == DomainMode::Real {
                return Ok(arena.apply_builtin(BuiltinFn::List, Vec::new())?);
            }
            let neg_d = arena.rat(-disc)?;
            let sd = arena.sqrt(neg_d)?;
            let h_id = arena.rat(half)?;
            let i_unit = arena.constant(Constant::I)?;
            let im_part = arena.mul(vec![h_id, sd, i_unit])?;
            let l1 = arena.add(vec![half_tr, im_part])?;
            let l2 = arena.sub(half_tr, im_part)?;
            return Ok(arena.apply_builtin(BuiltinFn::List, vec![l1, l2])?);
        }
    }

    // General `n × n` numerically stable Francis QR eigensolver.
    let m = expr_to_f64_matrix(arena, mat_id)?;
    let raw = eig_numeric(&m)?;
    let mut out = Vec::with_capacity(raw.len());
    for (re, im) in raw {
        if im.abs() < 1e-9 {
            out.push(f64_to_expr(arena, re)?);
        } else if domain == DomainMode::Complex {
            let re_e = f64_to_expr(arena, re)?;
            let im_e = f64_to_expr(arena, im)?;
            let i_unit = arena.constant(Constant::I)?;
            let im_term = arena.mul(vec![im_e, i_unit])?;
            if re.abs() < 1e-9 {
                out.push(im_term);
            } else {
                out.push(arena.add(vec![re_e, im_term])?);
            }
        }
    }
    Ok(arena.apply_builtin(BuiltinFn::List, out)?)
}

fn extract_ir_matrix(arena: &Arena, id: ExprId) -> Result<(u16, u16, Vec<ExprId>), LinalgError> {
    match arena.get(id) {
        Node::Matrix {
            rows,
            cols,
            entries,
        } => Ok((*rows, *cols, entries.to_vec())),
        _ => Err(LinalgError::DimensionMismatch(
            "expected a matrix literal `[[...], [...]]`".to_owned(),
        )),
    }
}

fn extract_ir_vec(arena: &Arena, id: ExprId) -> Result<Vec<ExprId>, LinalgError> {
    let (rows, cols, entries) = extract_ir_matrix(arena, id)?;
    if rows == 1 || cols == 1 {
        Ok(entries)
    } else {
        Err(LinalgError::InvalidVectorLength(format!(
            "expected a 1D vector, got {rows}×{cols} matrix"
        )))
    }
}

fn expr_to_rational(arena: &Arena, id: ExprId) -> Option<Rational> {
    match arena.get(id) {
        Node::Integer(i) => Some(Rational::from_integer(i.clone())),
        Node::Rational(r) => Some(r.clone()),
        Node::Mul(xs) => {
            let mut acc = Rational::one();
            for &c in xs {
                acc = acc * expr_to_rational(arena, c)?;
            }
            Some(acc)
        }
        Node::Add(xs) => {
            let mut acc = Rational::zero();
            for &c in xs {
                acc = acc + expr_to_rational(arena, c)?;
            }
            Some(acc)
        }
        Node::Pow(base, exp) => {
            let b = expr_to_rational(arena, *base)?;
            let Node::Integer(k) = arena.get(*exp) else {
                return None;
            };
            let kv = k.to_i64()?;
            if kv.abs() > 32 {
                return None;
            }
            let mut acc = Rational::one();
            for _ in 0..kv.unsigned_abs() {
                acc = &acc * &b;
            }
            if kv < 0 {
                crate::exact::rat_inv(&acc)
            } else {
                Some(acc)
            }
        }
        _ => None,
    }
}

fn expr_to_rat_matrix(arena: &Arena, id: ExprId) -> Result<Matrix<Rational>, LinalgError> {
    let (rows, cols, entries) = extract_ir_matrix(arena, id)?;
    let mut out = Vec::with_capacity(entries.len());
    for e in entries {
        let Some(r) = expr_to_rational(arena, e) else {
            return Err(LinalgError::NonNumericEntry(
                "matrix contains non-rational symbolic entry".to_owned(),
            ));
        };
        out.push(r);
    }
    Matrix::from_vec(usize::from(rows), usize::from(cols), out)
}

fn expr_to_rat_vec(arena: &Arena, id: ExprId) -> Result<Vec<Rational>, LinalgError> {
    let entries = extract_ir_vec(arena, id)?;
    let mut out = Vec::with_capacity(entries.len());
    for e in entries {
        let Some(r) = expr_to_rational(arena, e) else {
            return Err(LinalgError::NonNumericEntry(
                "vector contains non-rational symbolic entry".to_owned(),
            ));
        };
        out.push(r);
    }
    Ok(out)
}

fn expr_to_f64_matrix(arena: &Arena, id: ExprId) -> Result<Matrix<f64>, LinalgError> {
    let m = expr_to_rat_matrix(arena, id)?;
    let data: Vec<f64> = m
        .as_slice()
        .iter()
        .map(|r| {
            let n: f64 = r.numer().to_string().parse().unwrap_or(0.0);
            let d: f64 = r.denom().to_string().parse().unwrap_or(1.0);
            n / d
        })
        .collect();
    Matrix::from_vec(m.rows(), m.cols(), data)
}

fn rat_matrix_to_expr(arena: &mut Arena, m: &Matrix<Rational>) -> Result<ExprId, LinalgError> {
    let mut entries = Vec::with_capacity(m.as_slice().len());
    for r in m.as_slice() {
        entries.push(arena.rat(r.clone())?);
    }
    let rows = u16::try_from(m.rows())
        .map_err(|_| LinalgError::DimensionMismatch("matrix rows exceed u16::MAX".to_owned()))?;
    let cols = u16::try_from(m.cols())
        .map_err(|_| LinalgError::DimensionMismatch("matrix cols exceed u16::MAX".to_owned()))?;
    Ok(arena.matrix(rows, cols, entries)?)
}

fn f64_to_expr(arena: &mut Arena, val: f64) -> Result<ExprId, LinalgError> {
    if !val.is_finite() {
        return Ok(arena.constant(Constant::Undefined)?);
    }
    if val.abs() < 1e-11 {
        return Ok(arena.int(0i64)?);
    }
    let nearest_int = val.round();
    if (val - nearest_int).abs() < 1e-10 && nearest_int.abs() < 1e15 {
        return Ok(arena.int(nearest_int as i64)?);
    }
    // Round cleanly to 12 significant digits so CoreIR holds a compact exact Rational representation.
    let s = format!("{val:.12e}");
    let r = Rational::from_decimal_str(&s).map_err(|_| {
        LinalgError::NonNumericEntry(format!("could not convert float {val} to rational"))
    })?;
    Ok(arena.rat(r)?)
}

fn f64_matrix_to_expr(arena: &mut Arena, m: &Matrix<f64>) -> Result<ExprId, LinalgError> {
    let mut entries = Vec::with_capacity(m.as_slice().len());
    for &v in m.as_slice() {
        entries.push(f64_to_expr(arena, v)?);
    }
    let rows = u16::try_from(m.rows()).unwrap_or(1);
    let cols = u16::try_from(m.cols()).unwrap_or(1);
    Ok(arena.matrix(rows, cols, entries)?)
}
