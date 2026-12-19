//! CoreIR evaluator integration for `triangle_solve(...)` and `geom_solve(...)`.

use mathrix_ir::{
    Arena, BuiltinFn, CancelToken, Constant, ExprId, Func, Interrupted, Node, SymbolTable,
};
use mathrix_num::Rational;

use crate::{
    Constraint, ConstraintSystem, GeomError, LmOptions, Point2, TriangleKind, TriangleSolution,
    solve_triangle,
};

/// Evaluates embedded `triangle_solve(...)` and `geom_solve(...)` calls inside `expr`.
pub fn eval_geom_calls(
    arena: &mut Arena,
    syms: &SymbolTable,
    expr: ExprId,
    cancel: &CancelToken,
) -> Result<ExprId, GeomError> {
    if cancel.is_cancelled() {
        return Err(GeomError::Interrupted(Interrupted::Cancelled));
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
                out.push(eval_geom_calls(arena, syms, x, cancel)?);
            }
            Ok(arena.add(out)?)
        }
        Node::Mul(xs) => {
            let mut out = Vec::with_capacity(xs.len());
            for &x in &xs {
                out.push(eval_geom_calls(arena, syms, x, cancel)?);
            }
            Ok(arena.mul(out)?)
        }
        Node::Pow(b, e) => {
            let nb = eval_geom_calls(arena, syms, b, cancel)?;
            let ne = eval_geom_calls(arena, syms, e, cancel)?;
            Ok(arena.pow(nb, ne)?)
        }
        Node::Rel(op, l, r) => {
            let nl = eval_geom_calls(arena, syms, l, cancel)?;
            let nr = eval_geom_calls(arena, syms, r, cancel)?;
            Ok(arena.rel(op, nl, nr)?)
        }
        Node::Matrix {
            rows,
            cols,
            entries,
        } => {
            let mut out = Vec::with_capacity(entries.len());
            for &x in &entries {
                out.push(eval_geom_calls(arena, syms, x, cancel)?);
            }
            Ok(arena.matrix(rows, cols, out)?)
        }
        Node::Apply(Func::Builtin(BuiltinFn::TriangleSolve), args) if args.len() == 4 => {
            let kind_str = extract_str(arena, syms, args[0])?;
            let kind = TriangleKind::parse(&kind_str)?;
            let p1 = eval_const_f64(arena, args[1])?;
            let p2 = eval_const_f64(arena, args[2])?;
            let p3 = eval_const_f64(arena, args[3])?;
            let sols = solve_triangle(kind, p1, p2, p3, false)?;
            if sols.len() == 1 {
                triangle_to_expr(arena, &sols[0])
            } else {
                let mut items = Vec::with_capacity(sols.len());
                for s in &sols {
                    items.push(triangle_to_expr(arena, s)?);
                }
                Ok(arena.apply_builtin(BuiltinFn::List, items)?)
            }
        }
        Node::Apply(Func::Builtin(BuiltinFn::GeomSolve), args) if args.len() == 2 => {
            let pts = extract_points2(arena, args[0])?;
            let mut sys = ConstraintSystem::new_2d(&pts);
            let specs = extract_constraint_rows(arena, syms, args[1])?;
            for c in specs {
                sys.add_constraint(c)?;
            }
            let sol = sys.solve_lm(LmOptions::default())?;
            let coord_scale = sol
                .points2()
                .iter()
                .fold(0.0_f64, |m, p| m.max(p.x.abs()).max(p.y.abs()));
            let zero_tol = coord_scale * 1e-11;
            let mut pt_exprs = Vec::with_capacity(sol.points2().len());
            for pt in sol.points2() {
                let px = if pt.x.abs() < zero_tol { 0.0 } else { pt.x };
                let py = if pt.y.abs() < zero_tol { 0.0 } else { pt.y };
                let x = f64_to_expr(arena, px)?;
                let y = f64_to_expr(arena, py)?;
                pt_exprs.push(arena.matrix(1, 2, vec![x, y])?);
            }
            let pts_list = arena.apply_builtin(BuiltinFn::List, pt_exprs)?;
            let res_expr = f64_to_expr(arena, sol.residual_norm)?;
            Ok(arena.apply_builtin(BuiltinFn::List, vec![pts_list, res_expr])?)
        }
        Node::Apply(f, args) => {
            let mut out = Vec::with_capacity(args.len());
            for &a in &args {
                out.push(eval_geom_calls(arena, syms, a, cancel)?);
            }
            Ok(arena.intern(Node::Apply(f, out.into_boxed_slice()))?)
        }
    }
}

fn triangle_to_expr(arena: &mut Arena, s: &TriangleSolution) -> Result<ExprId, GeomError> {
    let sa = f64_to_expr(arena, s.a)?;
    let sb = f64_to_expr(arena, s.b)?;
    let sc = f64_to_expr(arena, s.c)?;
    let sides = arena.matrix(1, 3, vec![sa, sb, sc])?;
    let aa = f64_to_expr(arena, s.angle_a)?;
    let ab = f64_to_expr(arena, s.angle_b)?;
    let ac = f64_to_expr(arena, s.angle_c)?;
    let angles = arena.matrix(1, 3, vec![aa, ab, ac])?;
    let area = f64_to_expr(arena, s.area)?;
    let perim = f64_to_expr(arena, s.perimeter)?;
    let inrad = f64_to_expr(arena, s.inradius)?;
    let circum = f64_to_expr(arena, s.circumradius)?;
    Ok(arena.apply_builtin(
        BuiltinFn::List,
        vec![sides, angles, area, perim, inrad, circum],
    )?)
}

fn extract_str(arena: &Arena, syms: &SymbolTable, id: ExprId) -> Result<String, GeomError> {
    match arena.get(id) {
        Node::Str(s) => Ok(s.to_string()),
        Node::Symbol(s) => Ok(syms.name(*s).to_owned()),
        _ => Err(GeomError::InvalidConstraint(
            "expected string or symbol identifier".to_owned(),
        )),
    }
}

fn extract_points2(arena: &Arena, id: ExprId) -> Result<Vec<Point2>, GeomError> {
    match arena.get(id) {
        Node::Matrix {
            rows,
            cols,
            entries,
        } if *cols == 2 => {
            let mut pts = Vec::with_capacity(usize::from(*rows));
            for r in 0..usize::from(*rows) {
                let x = eval_const_f64(arena, entries[r * 2])?;
                let y = eval_const_f64(arena, entries[r * 2 + 1])?;
                pts.push(Point2::new(x, y));
            }
            Ok(pts)
        }
        _ => Err(GeomError::InvalidConstraint(
            "geom_solve first argument must be an N×2 matrix of initial 2D points".to_owned(),
        )),
    }
}

fn extract_constraint_rows(
    arena: &Arena,
    syms: &SymbolTable,
    id: ExprId,
) -> Result<Vec<Constraint>, GeomError> {
    let row_exprs: Vec<Vec<ExprId>> = match arena.get(id) {
        Node::Matrix {
            rows,
            cols,
            entries,
        } => {
            let c = usize::from(*cols);
            (0..usize::from(*rows))
                .map(|r| entries[r * c..(r + 1) * c].to_vec())
                .collect()
        }
        Node::Apply(Func::Builtin(BuiltinFn::List), args) => {
            let mut rows = Vec::with_capacity(args.len());
            for &a in args {
                match arena.get(a) {
                    Node::Matrix {
                        rows: 1, entries, ..
                    } => rows.push(entries.to_vec()),
                    Node::Apply(Func::Builtin(BuiltinFn::List), inner) => {
                        rows.push(inner.to_vec());
                    }
                    _ => {
                        return Err(GeomError::InvalidConstraint(
                            "each constraint must be a row vector or list(...)".to_owned(),
                        ));
                    }
                }
            }
            rows
        }
        _ => {
            return Err(GeomError::InvalidConstraint(
                "geom_solve second argument must be a matrix or list of constraints".to_owned(),
            ));
        }
    };

    let mut out = Vec::with_capacity(row_exprs.len());
    for row in row_exprs {
        if row.is_empty() {
            continue;
        }
        let kind = extract_str(arena, syms, row[0])?.to_ascii_lowercase();
        let idx = |pos: usize| -> Result<usize, GeomError> {
            let v = eval_const_f64(
                arena,
                *row.get(pos).ok_or_else(|| {
                    GeomError::InvalidConstraint(format!("missing argument {pos} for `{kind}`"))
                })?,
            )?;
            if v < 0.0 || (v.fract()).abs() > 1e-9 {
                return Err(GeomError::InvalidConstraint(format!(
                    "expected non-negative integer point index, got {v}"
                )));
            }
            Ok(v.round() as usize)
        };
        let num = |pos: usize| -> Result<f64, GeomError> {
            eval_const_f64(
                arena,
                *row.get(pos).ok_or_else(|| {
                    GeomError::InvalidConstraint(format!(
                        "missing numeric argument {pos} for `{kind}`"
                    ))
                })?,
            )
        };
        let c = match kind.as_str() {
            "fixed" => Constraint::Fixed2 {
                p: idx(1)?,
                x: num(2)?,
                y: num(3)?,
            },
            "dist" | "distance" => Constraint::Distance2 {
                a: idx(1)?,
                b: idx(2)?,
                dist: num(3)?,
            },
            "angle" => Constraint::Angle2 {
                a: idx(1)?,
                b: idx(2)?,
                c: idx(3)?,
                rad: num(4)?,
            },
            "perp" | "perpendicular" => Constraint::Perpendicular2 {
                a: idx(1)?,
                b: idx(2)?,
                c: idx(3)?,
                d: idx(4)?,
            },
            "parallel" => Constraint::Parallel2 {
                a: idx(1)?,
                b: idx(2)?,
                c: idx(3)?,
                d: idx(4)?,
            },
            "on_line" => Constraint::PointOnLine2 {
                p: idx(1)?,
                a: idx(2)?,
                b: idx(3)?,
            },
            "on_circle" => Constraint::PointOnCircle2 {
                p: idx(1)?,
                center: idx(2)?,
                radius: num(3)?,
            },
            "tangent_line" => Constraint::CircleTangentLine2 {
                center: idx(1)?,
                radius: num(2)?,
                a: idx(3)?,
                b: idx(4)?,
            },
            other => {
                return Err(GeomError::InvalidConstraint(format!(
                    "unsupported constraint kind `{other}`"
                )));
            }
        };
        out.push(c);
    }
    Ok(out)
}

fn eval_const_f64(arena: &Arena, id: ExprId) -> Result<f64, GeomError> {
    match arena.get(id) {
        Node::Integer(i) => i
            .to_i64()
            .map(|v| v as f64)
            .or_else(|| i.to_string().parse::<f64>().ok())
            .ok_or_else(|| GeomError::InvalidConstraint("integer out of f64 range".to_owned())),
        Node::Rational(r) => {
            let n: f64 = r.numer().to_string().parse().map_err(|_| {
                GeomError::InvalidConstraint("rational out of f64 range".to_owned())
            })?;
            let d: f64 = r.denom().to_string().parse().map_err(|_| {
                GeomError::InvalidConstraint("rational out of f64 range".to_owned())
            })?;
            Ok(n / d)
        }
        Node::Constant(Constant::Pi) => Ok(std::f64::consts::PI),
        Node::Constant(Constant::E) => Ok(std::f64::consts::E),
        Node::Add(xs) => {
            let mut sum = 0.0;
            for &x in xs {
                sum += eval_const_f64(arena, x)?;
            }
            Ok(sum)
        }
        Node::Mul(xs) => {
            let mut prod = 1.0;
            for &x in xs {
                prod *= eval_const_f64(arena, x)?;
            }
            Ok(prod)
        }
        Node::Pow(b, e) => Ok(eval_const_f64(arena, *b)?.powf(eval_const_f64(arena, *e)?)),
        _ => Err(GeomError::InvalidConstraint(
            "expected numeric constant expression".to_owned(),
        )),
    }
}

fn f64_to_expr(arena: &mut Arena, v: f64) -> Result<ExprId, GeomError> {
    if !v.is_finite() {
        return Err(GeomError::InvalidTriangle(
            "non-finite geometric result".to_owned(),
        ));
    }
    if v == 0.0 {
        return Ok(arena.int(0i64)?);
    }
    if v.abs() >= 1e-9 && (v - v.round()).abs() < 1e-9 && v.abs() < 1e15 {
        return Ok(arena.int(v.round() as i64)?);
    }
    let s = if v.abs() < 1e-4 || v.abs() >= 1e12 {
        format!("{v:.10e}")
    } else {
        format!("{v:.10}")
    };
    let rat = Rational::from_decimal_str(&s).map_err(|_| {
        GeomError::InvalidTriangle(format!("failed encoding geometric value `{s}`"))
    })?;
    Ok(arena.rat(rat)?)
}
