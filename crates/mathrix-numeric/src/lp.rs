//! Exact rational `ℚ` 2-Phase Simplex Linear Programming (`lp_solve`) with dual shadow prices,
//! Bland's anti-cycling rule, exact Branch-and-Bound Integer LP (`ilp_solve`), and 2D feasible
//! polytope vertex extraction (`lp_polytope_2d`).
//!
//! Zero floating-point error: every pivot operates strictly over [`mathrix_num::Rational`].

use mathrix_ir::CancelToken;
use mathrix_num::{Integer, Rational};

use crate::NumericError;

const MAX_SIMPLEX_PIVOTS: usize = 4_096;
const MAX_BB_NODES: usize = 2_048;

/// Constraint relation for general LP rows.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ConstraintSense {
    Le,
    Ge,
    Eq,
}

/// Solution status of an exact rational LP / ILP problem.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LpStatus {
    Optimal,
    Unbounded,
    Infeasible,
}

/// Complete exact rational LP / ILP solution including primal variables, objective value, and
/// dual shadow prices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LpSolution {
    pub status: LpStatus,
    /// Optimal primal decision vector `x* ∈ ℚ^n` (empty when Infeasible/Unbounded).
    pub primal: Vec<Rational>,
    /// Exact optimal objective value `z* = c^T x*`.
    pub objective: Option<Rational>,
    /// Exact dual shadow prices `y* ∈ ℚ^m` corresponding to each constraint row (for LP).
    pub dual: Vec<Rational>,
    /// Total Simplex pivots executed.
    pub pivots: usize,
}

/// Solves `maximize c^T x` subject to `A x <= b`, `x >= 0` in **exact rational arithmetic `ℚ`**
/// using 2-Phase Simplex + Bland's anti-cycling rule.
pub fn lp_solve(
    c: &[Rational],
    a: &[Vec<Rational>],
    b: &[Rational],
) -> Result<LpSolution, NumericError> {
    let senses = vec![ConstraintSense::Le; a.len()];
    lp_solve_general(c, a, &senses, b)
}

/// Solves `maximize c^T x` subject to `A_i x {<=, >=, =} b_i`, `x >= 0` in exact `ℚ`.
pub fn lp_solve_general(
    c: &[Rational],
    a: &[Vec<Rational>],
    senses: &[ConstraintSense],
    b: &[Rational],
) -> Result<LpSolution, NumericError> {
    let n = c.len();
    let m = a.len();
    if n == 0 || m == 0 || b.len() != m || senses.len() != m {
        return Err(NumericError::Domain(
            "LP requires non-empty objective c and matching constraint matrix A, senses, and rhs b"
                .to_owned(),
        ));
    }
    if a.iter().any(|row| row.len() != n) {
        return Err(NumericError::Domain(
            "every row of LP matrix A must have length equal to c".to_owned(),
        ));
    }

    // Split each `Eq` row into a `(Le, Ge)` pair so every original row yields an exact
    // unrestricted dual shadow price `y_eq = y_le + y_ge` directly from slack/surplus reduced costs!
    let orig_m = m;
    let mut exp_a = Vec::with_capacity(orig_m * 2);
    let mut exp_b = Vec::with_capacity(orig_m * 2);
    let mut exp_senses = Vec::with_capacity(orig_m * 2);
    let mut exp_parent = Vec::with_capacity(orig_m * 2);
    for i in 0..orig_m {
        match senses[i] {
            ConstraintSense::Eq => {
                exp_a.push(a[i].clone());
                exp_b.push(b[i].clone());
                exp_senses.push(ConstraintSense::Le);
                exp_parent.push(i);

                exp_a.push(a[i].clone());
                exp_b.push(b[i].clone());
                exp_senses.push(ConstraintSense::Ge);
                exp_parent.push(i);
            }
            other => {
                exp_a.push(a[i].clone());
                exp_b.push(b[i].clone());
                exp_senses.push(other);
                exp_parent.push(i);
            }
        }
    }
    let m = exp_a.len();

    // Normalize each row so RHS >= 0 by flipping sign & sense when b_i < 0.
    let mut norm_a = Vec::with_capacity(m);
    let mut norm_b = Vec::with_capacity(m);
    let mut norm_senses = Vec::with_capacity(m);
    let mut flipped = vec![false; m];

    for i in 0..m {
        if exp_b[i].is_negative() {
            norm_a.push(exp_a[i].iter().map(|v| -v.clone()).collect::<Vec<_>>());
            norm_b.push(-exp_b[i].clone());
            norm_senses.push(match exp_senses[i] {
                ConstraintSense::Le => ConstraintSense::Ge,
                ConstraintSense::Ge => ConstraintSense::Le,
                ConstraintSense::Eq => ConstraintSense::Eq,
            });
            flipped[i] = true;
        } else {
            norm_a.push(exp_a[i].clone());
            norm_b.push(exp_b[i].clone());
            norm_senses.push(exp_senses[i]);
        }
    }

    // Column layout:
    //   [0..n)              : original decision variables x_0..x_{n-1}
    //   slack/surplus cols  : one per Le (+1) or Ge (-1) row
    //   artificial cols     : one per Ge or Eq row
    let mut slack_col: Vec<Option<usize>> = vec![None; m];
    let mut art_col: Vec<Option<usize>> = vec![None; m];
    let mut total_cols = n;

    for i in 0..m {
        match norm_senses[i] {
            ConstraintSense::Le | ConstraintSense::Ge => {
                slack_col[i] = Some(total_cols);
                total_cols += 1;
            }
            ConstraintSense::Eq => {}
        }
    }
    let first_art_col = total_cols;
    for i in 0..m {
        match norm_senses[i] {
            ConstraintSense::Ge | ConstraintSense::Eq => {
                art_col[i] = Some(total_cols);
                total_cols += 1;
            }
            ConstraintSense::Le => {}
        }
    }
    let num_art = total_cols - first_art_col;

    // Tableau dimensions: (m + 1) rows x (total_cols + 1) cols.
    // Row m is objective row: z - sum(obj_j * x_j) = 0  ==>  entry = -obj_j.
    let mut tab = vec![vec![Rational::zero(); total_cols + 1]; m + 1];
    let mut basis = vec![0usize; m];

    for i in 0..m {
        for j in 0..n {
            tab[i][j] = norm_a[i][j].clone();
        }
        tab[i][total_cols] = norm_b[i].clone();
        match norm_senses[i] {
            ConstraintSense::Le => {
                let sc = slack_col[i].unwrap();
                tab[i][sc] = Rational::one();
                basis[i] = sc;
            }
            ConstraintSense::Ge => {
                let sc = slack_col[i].unwrap();
                let ac = art_col[i].unwrap();
                tab[i][sc] = -Rational::one();
                tab[i][ac] = Rational::one();
                basis[i] = ac;
            }
            ConstraintSense::Eq => {
                let ac = art_col[i].unwrap();
                tab[i][ac] = Rational::one();
                basis[i] = ac;
            }
        }
    }

    let mut total_pivots = 0usize;

    // --- Phase 1: Minimize sum of artificial variables (maximize -sum a_i) ---
    if num_art > 0 {
        // Phase 1 objective: maximize -sum(a_i)  ==>  row m starts with +1 in art columns.
        for cell in tab[m].iter_mut().take(total_cols).skip(first_art_col) {
            *cell = Rational::one();
        }
        // Eliminate basic artificial columns from Phase 1 objective row.
        for i in 0..m {
            if basis[i] >= first_art_col {
                for j in 0..=total_cols {
                    tab[m][j] = tab[m][j].clone() - tab[i][j].clone();
                }
            }
        }
        let (st1, p1) = run_simplex_pivots(&mut tab, &mut basis, total_cols)?;
        total_pivots += p1;
        if st1 != LpStatus::Optimal || !tab[m][total_cols].is_zero() {
            return Ok(LpSolution {
                status: LpStatus::Infeasible,
                primal: Vec::new(),
                objective: None,
                dual: Vec::new(),
                pivots: total_pivots,
            });
        }

        // Drive any zero-valued artificial variable out of the basis if possible.
        for i in 0..m {
            if basis[i] >= first_art_col
                && let Some(enter) = (0..first_art_col).find(|&col| !tab[i][col].is_zero())
            {
                pivot(&mut tab, &mut basis, i, enter, total_cols);
                total_pivots += 1;
            }
        }
    }

    // --- Phase 2: Maximize original c^T x on non-artificial columns [0..first_art_col) ---
    let active_cols = first_art_col;
    // Strip artificial columns cleanly while preserving RHS column.
    let mut tab2 = vec![vec![Rational::zero(); active_cols + 1]; m + 1];
    for i in 0..m {
        for j in 0..active_cols {
            tab2[i][j] = tab[i][j].clone();
        }
        tab2[i][active_cols] = tab[i][total_cols].clone();
    }
    for j in 0..n {
        tab2[m][j] = -c[j].clone();
    }
    // Canonicalize Phase 2 objective row with respect to current basis.
    for i in 0..m {
        let bcol = basis[i];
        if bcol < active_cols && !tab2[m][bcol].is_zero() {
            let factor = tab2[m][bcol].clone();
            for j in 0..=active_cols {
                tab2[m][j] = tab2[m][j].clone() - factor.clone() * tab2[i][j].clone();
            }
        }
    }

    let (st2, p2) = run_simplex_pivots(&mut tab2, &mut basis, active_cols)?;
    total_pivots += p2;

    if st2 != LpStatus::Optimal {
        return Ok(LpSolution {
            status: st2,
            primal: Vec::new(),
            objective: None,
            dual: Vec::new(),
            pivots: total_pivots,
        });
    }

    let mut primal = vec![Rational::zero(); n];
    for i in 0..m {
        if basis[i] < n {
            primal[basis[i]] = tab2[i][active_cols].clone();
        }
    }
    let objective = tab2[m][active_cols].clone();

    // Extract exact dual shadow prices from reduced costs of slack/surplus columns
    // (summing `y_le + y_ge` for split `Eq` rows so strong duality `y^T b = c^T x*` holds).
    let mut dual = vec![Rational::zero(); orig_m];
    for i in 0..m {
        if let Some(sc) = slack_col[i] {
            let raw_y = match norm_senses[i] {
                ConstraintSense::Le => tab2[m][sc].clone(),
                ConstraintSense::Ge => -tab2[m][sc].clone(),
                ConstraintSense::Eq => Rational::zero(),
            };
            let signed_y = if flipped[i] { -raw_y } else { raw_y };
            let p = exp_parent[i];
            dual[p] = dual[p].clone() + signed_y;
        }
    }

    Ok(LpSolution {
        status: LpStatus::Optimal,
        primal,
        objective: Some(objective),
        dual,
        pivots: total_pivots,
    })
}

fn run_simplex_pivots(
    tab: &mut [Vec<Rational>],
    basis: &mut [usize],
    num_vars: usize,
) -> Result<(LpStatus, usize), NumericError> {
    let m = basis.len();
    let obj_row = m;

    for step in 0..MAX_SIMPLEX_PIVOTS {
        // Bland's rule: lowest column index with strictly negative reduced cost enters.
        let Some(enter) = (0..num_vars).find(|&j| tab[obj_row][j].is_negative()) else {
            return Ok((LpStatus::Optimal, step));
        };

        // Minimum ratio test with Bland tie-breaking (lowest basic variable index leaves).
        let mut leave: Option<(usize, Rational)> = None;
        for i in 0..m {
            let a_ie = &tab[i][enter];
            if a_ie.is_positive() {
                let ratio = tab[i][num_vars].checked_div(a_ie).map_err(|_| {
                    NumericError::Domain("division by zero during Simplex ratio test".to_owned())
                })?;
                let replace = match &leave {
                    None => true,
                    Some((best_i, best_r)) => {
                        ratio < *best_r || (ratio == *best_r && basis[i] < basis[*best_i])
                    }
                };
                if replace {
                    leave = Some((i, ratio));
                }
            }
        }

        let Some((leave_row, _)) = leave else {
            return Ok((LpStatus::Unbounded, step));
        };
        pivot(tab, basis, leave_row, enter, num_vars);
    }

    Err(NumericError::Diverged(
        "Simplex pivot budget exceeded".to_owned(),
    ))
}

fn pivot(
    tab: &mut [Vec<Rational>],
    basis: &mut [usize],
    leave_row: usize,
    enter_col: usize,
    num_vars: usize,
) {
    let piv = tab[leave_row][enter_col].clone();
    for cell in tab[leave_row].iter_mut().take(num_vars + 1) {
        if let Ok(q) = cell.checked_div(&piv) {
            *cell = q;
        }
    }
    let rows = tab.len();
    for i in 0..rows {
        if i == leave_row || tab[i][enter_col].is_zero() {
            continue;
        }
        let factor = tab[i][enter_col].clone();
        for j in 0..=num_vars {
            let delta = factor.clone() * tab[leave_row][j].clone();
            tab[i][j] = tab[i][j].clone() - delta;
        }
    }
    basis[leave_row] = enter_col;
}

type BbNode = (Vec<Vec<Rational>>, Vec<ConstraintSense>, Vec<Rational>);

/// Exact integer linear programming solver (`maximize c^T x`, `A x <= b`, `x ∈ ℤ_{\ge 0}^n`)
/// powered by Branch-and-Bound over exact rational 2-Phase Simplex.
pub fn ilp_solve(
    c: &[Rational],
    a: &[Vec<Rational>],
    b: &[Rational],
    cancel: &CancelToken,
) -> Result<LpSolution, NumericError> {
    let n = c.len();
    let base_senses = vec![ConstraintSense::Le; a.len()];
    let root = lp_solve_general(c, a, &base_senses, b)?;
    if root.status == LpStatus::Infeasible {
        return Ok(root);
    }

    // Check anti-parallel integer strip / Diophantine divisibility (catches e.g. `2x - 2y = 1`
    // immediately even when the LP relaxation is unbounded!).
    if has_empty_integer_strip(a, b) {
        return Ok(LpSolution {
            status: LpStatus::Infeasible,
            primal: Vec::new(),
            objective: None,
            dual: Vec::new(),
            pivots: root.pivots,
        });
    }

    // By Meyer's theorem for rational polyhedra, an ILP whose LP relaxation is Unbounded is
    // Unbounded iff it admits at least one integer feasible point; otherwise it is Infeasible!
    if root.status == LpStatus::Unbounded {
        let zero_c = vec![Rational::zero(); n];
        let feas = ilp_branch_and_bound(&zero_c, a, &base_senses, b, true, cancel)?;
        return Ok(match feas.status {
            LpStatus::Optimal => LpSolution {
                status: LpStatus::Unbounded,
                primal: Vec::new(),
                objective: None,
                dual: Vec::new(),
                pivots: root.pivots + feas.pivots,
            },
            LpStatus::Infeasible => LpSolution {
                status: LpStatus::Infeasible,
                primal: Vec::new(),
                objective: None,
                dual: Vec::new(),
                pivots: root.pivots + feas.pivots,
            },
            LpStatus::Unbounded => unreachable!("zero-objective LP cannot be unbounded"),
        });
    }

    ilp_branch_and_bound(c, a, &base_senses, b, false, cancel)
}

fn ilp_branch_and_bound(
    c: &[Rational],
    a: &[Vec<Rational>],
    base_senses: &[ConstraintSense],
    b: &[Rational],
    stop_on_first_feasible: bool,
    cancel: &CancelToken,
) -> Result<LpSolution, NumericError> {
    let n = c.len();
    let mut stack: Vec<BbNode> = vec![(a.to_vec(), base_senses.to_vec(), b.to_vec())];
    let mut best: Option<LpSolution> = None;
    let mut nodes_visited = 0usize;
    let mut total_pivots = 0usize;

    while let Some((cur_a, cur_senses, cur_b)) = stack.pop() {
        if cancel.is_cancelled() {
            return Err(NumericError::Cancelled);
        }
        if nodes_visited >= MAX_BB_NODES {
            return Err(NumericError::Diverged(format!(
                "Branch-and-Bound node limit ({MAX_BB_NODES}) exceeded; integer optimality/feasibility undecided"
            )));
        }
        nodes_visited += 1;

        let sol = lp_solve_general(c, &cur_a, &cur_senses, &cur_b)?;
        total_pivots += sol.pivots;
        if sol.status != LpStatus::Optimal {
            continue;
        }
        let Some(obj) = sol.objective.clone() else {
            continue;
        };
        if let Some(incumbent) = &best
            && let Some(best_obj) = &incumbent.objective
            && obj <= *best_obj
        {
            continue;
        }

        // Locate first fractional decision variable.
        let frac_idx = sol.primal.iter().position(|v| !v.denom().is_one());

        let Some(idx) = frac_idx else {
            if stop_on_first_feasible {
                let mut found = sol;
                found.pivots = total_pivots;
                return Ok(found);
            }
            best = Some(sol);
            continue;
        };

        let floor_int = rational_floor(&sol.primal[idx]);
        let ceil_int = floor_int.clone() + Integer::from(1u32);
        let floor_r = Rational::from_integer(floor_int);
        let ceil_r = Rational::from_integer(ceil_int);

        // Branch 1: x_idx <= floor
        let mut row_le = vec![Rational::zero(); n];
        row_le[idx] = Rational::one();
        let mut a1 = cur_a.clone();
        let mut s1 = cur_senses.clone();
        let mut b1 = cur_b.clone();
        a1.push(row_le.clone());
        s1.push(ConstraintSense::Le);
        b1.push(floor_r);
        stack.push((a1, s1, b1));

        // Branch 2: x_idx >= ceil
        let mut a2 = cur_a;
        let mut s2 = cur_senses;
        let mut b2 = cur_b;
        a2.push(row_le);
        s2.push(ConstraintSense::Ge);
        b2.push(ceil_r);
        stack.push((a2, s2, b2));
    }

    match best {
        Some(mut sol) => {
            sol.pivots = total_pivots;
            Ok(sol)
        }
        None => Ok(LpSolution {
            status: LpStatus::Infeasible,
            primal: Vec::new(),
            objective: None,
            dual: Vec::new(),
            pivots: total_pivots,
        }),
    }
}

/// Detects anti-parallel constraint strips `lo <= u · x <= hi` where `u ∈ ℤ^n` has
/// `g = gcd(u) > 0` yet NO integer multiple of `g` lies in `[lo, hi]` (e.g. `2x - 2y = 1`).
fn has_empty_integer_strip(a: &[Vec<Rational>], b: &[Rational]) -> bool {
    let m = a.len();
    for i in 0..m {
        let Some(nz_col) = a[i].iter().position(|v| !v.is_zero()) else {
            continue;
        };
        for j in (i + 1)..m {
            if a[j][nz_col].is_zero() {
                continue;
            }
            // Check if row j = -scale * row i for some scale > 0.
            let Ok(ratio) = a[j][nz_col].checked_div(&a[i][nz_col]) else {
                continue;
            };
            if !ratio.is_negative() {
                continue;
            }
            let scale = -ratio;
            let anti_parallel = a[i]
                .iter()
                .zip(&a[j])
                .all(|(ai, aj)| *aj == -(scale.clone() * ai.clone()));
            if !anti_parallel {
                continue;
            }
            // Constraint i: `a_i · x <= b_i`.
            // Constraint j: `-scale * (a_i · x) <= b_j`  ==>  `a_i · x >= -b_j / scale`.
            let Ok(lo_raw) = (-b[j].clone()).checked_div(&scale) else {
                continue;
            };
            let hi_raw = b[i].clone();

            // Clear denominators of `a_i` via LCM so `u_k ∈ ℤ`.
            let mut lcm_den = Integer::one();
            for v in &a[i] {
                lcm_den = integer_lcm(&lcm_den, &v.denom());
            }
            let lcm_r = Rational::from_integer(lcm_den);
            let u: Vec<Integer> = a[i]
                .iter()
                .map(|v| (v.clone() * lcm_r.clone()).numer())
                .collect();
            let lo = lo_raw * lcm_r.clone();
            let hi = hi_raw * lcm_r;

            let mut g = Integer::zero();
            for uk in &u {
                g = integer_gcd(&g, &uk.abs());
            }
            if g.is_zero() {
                continue;
            }
            let g_r = Rational::from_integer(g);
            let Ok(lo_g) = lo.checked_div(&g_r) else {
                continue;
            };
            let Ok(hi_g) = hi.checked_div(&g_r) else {
                continue;
            };
            let min_k = rational_ceil(&lo_g);
            let max_k = rational_floor(&hi_g);
            if min_k > max_k {
                return true;
            }
        }
    }
    false
}

fn integer_gcd(a: &Integer, b: &Integer) -> Integer {
    let mut x = a.abs();
    let mut y = b.abs();
    while !y.is_zero() {
        let Ok((_, r)) = x.divrem_floor(&y) else {
            break;
        };
        x = y;
        y = r;
    }
    x
}

fn integer_lcm(a: &Integer, b: &Integer) -> Integer {
    if a.is_zero() || b.is_zero() {
        return Integer::zero();
    }
    let g = integer_gcd(a, b);
    if g.is_zero() {
        Integer::one()
    } else {
        a.abs()
            .divrem_floor(&g)
            .map_or_else(|_| a.clone() * b.clone(), |(q, _)| q * b.abs())
    }
}

fn rational_ceil(r: &Rational) -> Integer {
    let f = rational_floor(r);
    if Rational::from_integer(f.clone()) == *r {
        f
    } else {
        f + Integer::from(1u32)
    }
}

fn rational_floor(r: &Rational) -> Integer {
    let num = r.numer();
    let den = r.denom();
    num.divrem_floor(&den)
        .map_or_else(|_| Integer::zero(), |(q, _)| q)
}

/// Computes the exact counter-clockwise vertices `(x, y)` of the 2D feasible polytope
/// `{ (x, y) >= 0 : a_i x + b_i y <= c_i }` for `SceneKind::LpPolytope`.
pub fn lp_polytope_2d(constraints: &[(f64, f64, f64)]) -> Vec<(f64, f64)> {
    // Include x >= 0 (-x <= 0) and y >= 0 (-y <= 0).
    let mut lines: Vec<(f64, f64, f64)> = Vec::with_capacity(constraints.len() + 2);
    lines.push((-1.0, 0.0, 0.0));
    lines.push((0.0, -1.0, 0.0));
    lines.extend_from_slice(constraints);

    let mut pts: Vec<(f64, f64)> = Vec::new();
    for i in 0..lines.len() {
        for j in (i + 1)..lines.len() {
            let (a1, b1, c1) = lines[i];
            let (a2, b2, c2) = lines[j];
            let det = a1 * b2 - a2 * b1;
            if det.abs() < 1e-12 {
                continue;
            }
            let x = (c1 * b2 - c2 * b1) / det;
            let y = (a1 * c2 - a2 * c1) / det;
            if !x.is_finite() || !y.is_finite() {
                continue;
            }
            if lines
                .iter()
                .all(|&(ai, bi, ci)| ai * x + bi * y <= ci + 1e-8)
                && !pts.iter().any(|&(px, py)| (px - x).hypot(py - y) < 1e-7)
            {
                pts.push((x, y));
            }
        }
    }
    if pts.len() <= 2 {
        return pts;
    }
    let cx = pts.iter().map(|p| p.0).sum::<f64>() / (pts.len() as f64);
    let cy = pts.iter().map(|p| p.1).sum::<f64>() / (pts.len() as f64);
    pts.sort_by(|a, b| {
        let ta = (a.1 - cy).atan2(a.0 - cx);
        let tb = (b.1 - cy).atan2(b.0 - cx);
        ta.total_cmp(&tb)
    });
    pts
}
