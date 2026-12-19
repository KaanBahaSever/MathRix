//! Bitmask-based finite topology verifier, separation axioms (`T0..T4`), connectedness,
//! and exact interior / closure / boundary operators with concrete counterexamples.

use rustc_hash::FxHashSet;

use crate::StructureError;

/// Maximum ground set cardinality supported for explicit finite topologies.
pub const MAX_FINITE_TOPO_N: usize = 20;

/// Result of verifying a candidate finite topology `(X, τ)`.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TopologyCheckResult {
    pub valid: bool,
    pub counterexample: Option<String>,
    pub connected: bool,
    pub t0: bool,
    pub t1: bool,
    pub t2: bool,
    pub t3: bool,
    pub t4: bool,
}

/// Formats a bitmask subset of `{0, ..., n-1}` as human-readable `{0, 2}`.
pub fn format_mask(mask: u64, n: usize) -> String {
    let mut elems = Vec::new();
    for i in 0..n {
        if (mask >> i) & 1 == 1 {
            elems.push(i.to_string());
        }
    }
    if elems.is_empty() {
        "{}".to_owned()
    } else {
        format!("{{{}}}", elems.join(", "))
    }
}

/// Validates whether `opens` forms a topology on `X = {0, ..., n-1}` and computes connectedness
/// plus separation axioms `T0, T1, T2 (Hausdorff), T3, T4`.
pub fn topology_check(n: usize, opens: &[u32]) -> Result<TopologyCheckResult, StructureError> {
    if n == 0 || n > MAX_FINITE_TOPO_N {
        return Err(StructureError::Domain(format!(
            "finite topology requires 1 <= |X| <= {MAX_FINITE_TOPO_N}, got {n}"
        )));
    }
    let full: u32 = (1u32 << n) - 1;
    let mut set: FxHashSet<u32> = FxHashSet::default();
    let mut uniq: Vec<u32> = Vec::new();
    for &u in opens {
        if u & !full != 0 {
            return Err(StructureError::Domain(format!(
                "subset {} contains element outside {{0..{}}}",
                format_mask(u64::from(u), 32),
                n - 1
            )));
        }
        if set.insert(u) {
            uniq.push(u);
        }
    }
    uniq.sort_unstable();

    if !set.contains(&0) {
        return Ok(invalid_topo("empty set {} not in tau".to_owned()));
    }
    if !set.contains(&full) {
        return Ok(invalid_topo(format!(
            "ground set X = {} not in tau",
            format_mask(u64::from(full), n)
        )));
    }
    for i in 0..uniq.len() {
        for j in i..uniq.len() {
            let a = uniq[i];
            let b = uniq[j];
            let u = a | b;
            if !set.contains(&u) {
                return Ok(invalid_topo(format!(
                    "union {} U {} = {} not in tau",
                    format_mask(u64::from(a), n),
                    format_mask(u64::from(b), n),
                    format_mask(u64::from(u), n),
                )));
            }
            let inter = a & b;
            if !set.contains(&inter) {
                return Ok(invalid_topo(format!(
                    "intersection {} ∩ {} = {} not in tau",
                    format_mask(u64::from(a), n),
                    format_mask(u64::from(b), n),
                    format_mask(u64::from(inter), n),
                )));
            }
        }
    }

    // Closed sets are complements of open sets.
    let closed: Vec<u32> = uniq.iter().map(|&u| full ^ u).collect();
    let connected = !uniq
        .iter()
        .any(|&u| u != 0 && u != full && set.contains(&(full ^ u)));

    // Separation axioms.
    let mut t0 = true;
    let mut t1 = true;
    let mut t2 = true;
    for x in 0..n {
        let bx = 1u32 << x;
        for y in (x + 1)..n {
            let by = 1u32 << y;
            let sep_xy = uniq.iter().any(|&u| (u & bx != 0) && (u & by == 0));
            let sep_yx = uniq.iter().any(|&u| (u & by != 0) && (u & bx == 0));
            if !(sep_xy || sep_yx) {
                t0 = false;
            }
            if !(sep_xy && sep_yx) {
                t1 = false;
            }
            let hausdorff_pair = uniq
                .iter()
                .any(|&u| (u & bx != 0) && uniq.iter().any(|&v| (v & by != 0) && (u & v == 0)));
            if !hausdorff_pair {
                t2 = false;
            }
        }
    }

    let regular = closed.iter().all(|&f| {
        (0..n).all(|x| {
            let bx = 1u32 << x;
            if f & bx != 0 {
                return true;
            }
            uniq.iter()
                .any(|&u| (u & bx != 0) && uniq.iter().any(|&v| (v & f == f) && (u & v == 0)))
        })
    });
    let normal = closed.iter().all(|&f1| {
        closed.iter().all(|&f2| {
            if f1 & f2 != 0 {
                return true;
            }
            uniq.iter()
                .any(|&u| (u & f1 == f1) && uniq.iter().any(|&v| (v & f2 == f2) && (u & v == 0)))
        })
    });

    Ok(TopologyCheckResult {
        valid: true,
        counterexample: None,
        connected,
        t0,
        t1,
        t2,
        t3: regular && t1,
        t4: normal && t1,
    })
}

fn invalid_topo(ce: String) -> TopologyCheckResult {
    TopologyCheckResult {
        valid: false,
        counterexample: Some(ce),
        connected: false,
        t0: false,
        t1: false,
        t2: false,
        t3: false,
        t4: false,
    }
}

/// Computes the interior `int(A)` = largest open set contained in `A`.
pub fn topology_interior(n: usize, opens: &[u32], subset: u32) -> Result<u32, StructureError> {
    let chk = topology_check(n, opens)?;
    if !chk.valid {
        return Err(StructureError::Domain(format!(
            "invalid topology: {}",
            chk.counterexample.unwrap_or_default()
        )));
    }
    let full = (1u32 << n) - 1;
    if subset & !full != 0 {
        return Err(StructureError::Domain(
            "subset contains element outside ground set X".to_owned(),
        ));
    }
    let mut interior = 0u32;
    for &u in opens {
        if (u & subset) == u {
            interior |= u;
        }
    }
    Ok(interior)
}

/// Computes the closure `cl(A)` = smallest closed set containing `A`.
pub fn topology_closure(n: usize, opens: &[u32], subset: u32) -> Result<u32, StructureError> {
    let chk = topology_check(n, opens)?;
    if !chk.valid {
        return Err(StructureError::Domain(format!(
            "invalid topology: {}",
            chk.counterexample.unwrap_or_default()
        )));
    }
    let full = (1u32 << n) - 1;
    if subset & !full != 0 {
        return Err(StructureError::Domain(
            "subset contains element outside ground set X".to_owned(),
        ));
    }
    let mut closure = full;
    for &u in opens {
        let f = full ^ u;
        if (f & subset) == subset {
            closure &= f;
        }
    }
    Ok(closure)
}

/// Computes the topological boundary `∂A = cl(A) \ int(A)`.
pub fn topology_boundary(n: usize, opens: &[u32], subset: u32) -> Result<u32, StructureError> {
    let cl = topology_closure(n, opens, subset)?;
    let int = topology_interior(n, opens, subset)?;
    Ok(cl & !int)
}
