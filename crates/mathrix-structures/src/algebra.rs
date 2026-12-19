//! Finite group, ring, and field Cayley-table verifiers with concrete counterexamples
//! `(a, b, c)`, element orders, subgroups, normal subgroups, units, and zero divisors.

use std::collections::BTreeSet;

use crate::StructureError;

/// Result of checking a finite group Cayley table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupCheckResult {
    pub valid: bool,
    pub counterexample: Option<String>,
    pub order: usize,
    pub identity: Option<usize>,
    pub abelian: bool,
    pub non_abelian_witness: Option<(usize, usize)>,
    pub element_orders: Vec<usize>,
    pub subgroups: Vec<Vec<usize>>,
    pub normal_subgroups: Vec<Vec<usize>>,
    /// `true` when subgroups were exhaustively enumerated (`order <= 24`); `false` when skipped.
    pub subgroups_enumerated: bool,
}

/// Result of checking finite ring / field addition & multiplication Cayley tables.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RingCheckResult {
    pub valid: bool,
    pub counterexample: Option<String>,
    pub order: usize,
    pub zero: Option<usize>,
    pub one: Option<usize>,
    pub commutative: bool,
    pub has_unity: bool,
    pub zero_divisors: Vec<(usize, usize)>,
    pub units: Vec<usize>,
    pub is_integral_domain: bool,
    pub is_field: bool,
}

/// Verifies group axioms on an `n × n` Cayley table (entries in `0..n`) and computes Abelian
/// status, element orders, subgroups, and normal subgroups.
pub fn group_check(table: &[Vec<usize>]) -> Result<GroupCheckResult, StructureError> {
    let n = table.len();
    if n == 0 || table.iter().any(|row| row.len() != n) {
        return Err(StructureError::Domain(
            "Cayley table must be a non-empty square n×n matrix".to_owned(),
        ));
    }

    // 1. Closure
    for (a, row) in table.iter().enumerate() {
        for (b, &val) in row.iter().enumerate() {
            if val >= n {
                return Ok(invalid_group(
                    n,
                    format!(
                        "closure violated: {a} * {b} = {val} not in {{0..{}}}",
                        n - 1
                    ),
                ));
            }
        }
    }

    // 2. Associativity: (a * b) * c == a * (b * c)
    for a in 0..n {
        for b in 0..n {
            let ab = table[a][b];
            for c in 0..n {
                let lhs = table[ab][c];
                let rhs = table[a][table[b][c]];
                if lhs != rhs {
                    return Ok(invalid_group(
                        n,
                        format!(
                            "associativity violated at ({a}, {b}, {c}): ({a}*{b})*{c} = {lhs} != {a}*({b}*{c}) = {rhs}"
                        ),
                    ));
                }
            }
        }
    }

    // 3. Identity element
    let identity = (0..n).find(|&e| (0..n).all(|a| table[e][a] == a && table[a][e] == a));
    let Some(e) = identity else {
        return Ok(invalid_group(
            n,
            "no two-sided identity element e exists".to_owned(),
        ));
    };

    // 4. Inverses
    let mut inv = vec![0usize; n];
    for a in 0..n {
        let Some(b) = (0..n).find(|&x| table[a][x] == e && table[x][a] == e) else {
            return Ok(invalid_group(
                n,
                format!("element {a} has no two-sided inverse (identity e = {e})"),
            ));
        };
        inv[a] = b;
    }

    // 5. Commutativity (Abelian)
    let mut non_abelian_witness = None;
    'outer: for a in 0..n {
        for b in (a + 1)..n {
            if table[a][b] != table[b][a] {
                non_abelian_witness = Some((a, b));
                break 'outer;
            }
        }
    }
    let abelian = non_abelian_witness.is_none();

    // 6. Element orders
    #[allow(clippy::needless_range_loop)]
    let mut element_orders = Vec::with_capacity(n);
    #[allow(clippy::needless_range_loop)]
    for a in 0..n {
        let mut cur = a;
        let mut ord = 1usize;
        while cur != e && ord <= n {
            cur = table[cur][a];
            ord += 1;
        }
        element_orders.push(ord);
    }

    // 7. Subgroups & normal subgroups (exact BFS closure for n <= 24).
    let (subgroups, normal_subgroups, subgroups_enumerated) = if n <= 24 {
        let (sg, nsg) = enumerate_subgroups(table, e, &inv);
        (sg, nsg, true)
    } else {
        (Vec::new(), Vec::new(), false)
    };

    Ok(GroupCheckResult {
        valid: true,
        counterexample: None,
        order: n,
        identity: Some(e),
        abelian,
        non_abelian_witness,
        element_orders,
        subgroups,
        normal_subgroups,
        subgroups_enumerated,
    })
}

fn invalid_group(n: usize, ce: String) -> GroupCheckResult {
    GroupCheckResult {
        valid: false,
        counterexample: Some(ce),
        order: n,
        identity: None,
        abelian: false,
        non_abelian_witness: None,
        element_orders: Vec::new(),
        subgroups: Vec::new(),
        normal_subgroups: Vec::new(),
        subgroups_enumerated: false,
    }
}

fn subgroup_closure(table: &[Vec<usize>], e: usize, seeds: u32) -> u32 {
    let mut mask = seeds | (1u32 << e);
    loop {
        let mut next = mask;
        for (a, row) in table.iter().enumerate() {
            if (mask >> a) & 1 == 0 {
                continue;
            }
            for (b, &prod) in row.iter().enumerate() {
                if (mask >> b) & 1 == 0 {
                    continue;
                }
                next |= 1u32 << prod;
            }
        }
        if next == mask {
            return mask;
        }
        mask = next;
    }
}

fn enumerate_subgroups(
    table: &[Vec<usize>],
    e: usize,
    inv: &[usize],
) -> (Vec<Vec<usize>>, Vec<Vec<usize>>) {
    let n = table.len();
    let mut seen: BTreeSet<u32> = BTreeSet::new();
    let mut queue: Vec<u32> = Vec::new();
    let trivial = 1u32 << e;
    seen.insert(trivial);
    queue.push(trivial);

    while let Some(h) = queue.pop() {
        for g in 0..n {
            if (h >> g) & 1 != 0 {
                continue;
            }
            let closed = subgroup_closure(table, e, h | (1u32 << g));
            if seen.insert(closed) {
                queue.push(closed);
            }
        }
    }

    let mut subgroups = Vec::new();
    let mut normal = Vec::new();
    for mask in seen {
        let elems: Vec<usize> = (0..n).filter(|&i| (mask >> i) & 1 != 0).collect();
        let is_normal = (0..n).all(|g| {
            let g_inv = inv[g];
            elems.iter().all(|&h| {
                let conj = table[table[g][h]][g_inv];
                (mask >> conj) & 1 != 0
            })
        });
        if is_normal {
            normal.push(elems.clone());
        }
        subgroups.push(elems);
    }
    (subgroups, normal)
}

/// Verifies ring / field axioms on addition and multiplication Cayley tables.
pub fn ring_check(
    add: &[Vec<usize>],
    mul: &[Vec<usize>],
) -> Result<RingCheckResult, StructureError> {
    let n = add.len();
    if n == 0
        || add.iter().any(|r| r.len() != n)
        || mul.len() != n
        || mul.iter().any(|r| r.len() != n)
    {
        return Err(StructureError::Domain(
            "ring addition and multiplication tables must be square matrices of equal size"
                .to_owned(),
        ));
    }

    // 1. (R, +) must be an Abelian group.
    let add_grp = group_check(add)?;
    if !add_grp.valid {
        return Ok(invalid_ring(
            n,
            format!(
                "addition (R, +) fails group axiom: {}",
                add_grp.counterexample.unwrap_or_default()
            ),
        ));
    }
    if !add_grp.abelian {
        let (a, b) = add_grp.non_abelian_witness.unwrap_or((0, 0));
        return Ok(invalid_ring(
            n,
            format!("addition not commutative at ({a}, {b})"),
        ));
    }
    let zero = add_grp.identity.expect("valid group has identity");

    // 2. (R, *) closure & associativity.
    for (a, row) in mul.iter().enumerate() {
        for (b, &val) in row.iter().enumerate() {
            if val >= n {
                return Ok(invalid_ring(
                    n,
                    format!("multiplication closure violated: {a}*{b} = {val} >= {n}"),
                ));
            }
        }
    }
    for a in 0..n {
        for b in 0..n {
            let ab = mul[a][b];
            for c in 0..n {
                let lhs = mul[ab][c];
                let rhs = mul[a][mul[b][c]];
                if lhs != rhs {
                    return Ok(invalid_ring(
                        n,
                        format!(
                            "multiplication associativity violated at ({a}, {b}, {c}): ({a}*{b})*{c} = {lhs} != {a}*({b}*{c}) = {rhs}"
                        ),
                    ));
                }
            }
        }
    }

    // 3. Left and right distributivity.
    for a in 0..n {
        for b in 0..n {
            for c in 0..n {
                let l_lhs = mul[a][add[b][c]];
                let l_rhs = add[mul[a][b]][mul[a][c]];
                if l_lhs != l_rhs {
                    return Ok(invalid_ring(
                        n,
                        format!(
                            "left distributivity violated at ({a}, {b}, {c}): {a}*({b}+{c}) = {l_lhs} != {a}*{b} + {a}*{c} = {l_rhs}"
                        ),
                    ));
                }
                let r_lhs = mul[add[a][b]][c];
                let r_rhs = add[mul[a][c]][mul[b][c]];
                if r_lhs != r_rhs {
                    return Ok(invalid_ring(
                        n,
                        format!(
                            "right distributivity violated at ({a}, {b}, {c}): ({a}+{b})*{c} = {r_lhs} != {a}*{c} + {b}*{c} = {r_rhs}"
                        ),
                    ));
                }
            }
        }
    }

    let commutative = (0..n).all(|a| ((a + 1)..n).all(|b| mul[a][b] == mul[b][a]));
    let one = (0..n).find(|&u| (0..n).all(|a| mul[u][a] == a && mul[a][u] == a));
    let has_unity = one.is_some();

    let mut zero_divisors = Vec::new();
    for (a, row) in mul.iter().enumerate() {
        if a == zero {
            continue;
        }
        for (b, &prod) in row.iter().enumerate() {
            if b == zero {
                continue;
            }
            if prod == zero {
                zero_divisors.push((a, b));
            }
        }
    }

    let mut units = Vec::new();
    if let Some(u) = one {
        for a in 0..n {
            if (0..n).any(|b| mul[a][b] == u && mul[b][a] == u) {
                units.push(a);
            }
        }
    }

    let is_integral_domain = n >= 2 && commutative && has_unity && zero_divisors.is_empty();
    let is_field = n >= 2
        && commutative
        && one.is_some_and(|u| u != zero)
        && units.len() == n - 1
        && !units.contains(&zero);

    Ok(RingCheckResult {
        valid: true,
        counterexample: None,
        order: n,
        zero: Some(zero),
        one,
        commutative,
        has_unity,
        zero_divisors,
        units,
        is_integral_domain,
        is_field,
    })
}

fn invalid_ring(n: usize, ce: String) -> RingCheckResult {
    RingCheckResult {
        valid: false,
        counterexample: Some(ce),
        order: n,
        zero: None,
        one: None,
        commutative: false,
        has_unity: false,
        zero_divisors: Vec::new(),
        units: Vec::new(),
        is_integral_domain: false,
        is_field: false,
    }
}
