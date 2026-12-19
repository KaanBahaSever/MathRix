//! CFL-checked 1D Heat (`u_t = α u_xx`), 1D Wave (`u_tt = c² u_xx`), and 2D Laplace
//! (`∇²u = 0`) finite-difference PDE grid solvers.

use crate::StatsError;

/// Result of a 1D explicit time-marching PDE solver (`pde_heat_1d`, `pde_wave_1d`).
#[derive(Clone, Debug, PartialEq)]
pub struct Pde1DResult {
    pub cfl: f64,
    pub dx: f64,
    pub final_time: f64,
    pub grid: Vec<f64>,
    pub max_abs: f64,
    pub midpoint_value: f64,
}

/// Result of a 2D Laplace boundary-value PDE solver (`pde_laplace_2d`).
#[derive(Clone, Debug, PartialEq)]
pub struct PdeLaplace2DResult {
    pub nx: usize,
    pub ny: usize,
    pub iterations: usize,
    pub max_residual: f64,
    pub center_value: f64,
    /// Row-major `(ny + 1) × (nx + 1)` grid.
    pub grid: Vec<f64>,
}

/// Solves 1D heat equation `u_t = α u_xx` on `[0, length]` with homogeneous Dirichlet boundaries
/// `u(0, t) = u(L, t) = 0` via explicit FTCS finite differences.
///
/// Enforces the mandatory Von Neumann / CFL stability bound `r = α Δt / Δx² <= 0.5`.
pub fn pde_heat_1d<F>(
    alpha: f64,
    length: f64,
    nx: usize,
    dt: f64,
    steps: usize,
    initial_cond: F,
) -> Result<Pde1DResult, StatsError>
where
    F: Fn(f64) -> f64,
{
    if !(alpha > 0.0
        && length > 0.0
        && dt > 0.0
        && alpha.is_finite()
        && length.is_finite()
        && dt.is_finite()
        && (2..=2000).contains(&nx)
        && steps <= 50_000)
    {
        return Err(StatsError::Domain(
            "pde_heat_1d requires alpha>0, L>0, dt>0, 2<=nx<=2000, steps<=50000".to_owned(),
        ));
    }
    let dx = length / (nx as f64);
    let r = alpha * dt / (dx * dx);
    if !r.is_finite() || r > 0.5 + 1e-12 {
        return Err(StatsError::Domain(format!(
            "CFL stability violated for 1D heat equation: r = alpha*dt/dx^2 = {r:.6} > 0.5 (reduce dt <= {:.6})",
            0.5 * dx * dx / alpha
        )));
    }

    let mut u: Vec<f64> = (0..=nx)
        .map(|i| {
            if i == 0 || i == nx {
                0.0
            } else {
                initial_cond((i as f64) * dx)
            }
        })
        .collect();
    if u.iter().any(|v| !v.is_finite()) {
        return Err(StatsError::Domain(
            "pde_heat_1d initial condition produced non-finite value".to_owned(),
        ));
    }

    let mut next = vec![0.0; nx + 1];
    for _ in 0..steps {
        next[0] = 0.0;
        next[nx] = 0.0;
        for i in 1..nx {
            next[i] = u[i] + r * (u[i + 1] - 2.0 * u[i] + u[i - 1]);
        }
        std::mem::swap(&mut u, &mut next);
    }

    let max_abs = u.iter().map(|v| v.abs()).fold(0.0_f64, f64::max);
    let midpoint_value = u[nx / 2];
    Ok(Pde1DResult {
        cfl: r,
        dx,
        final_time: dt * (steps as f64),
        grid: u,
        max_abs,
        midpoint_value,
    })
}

/// Solves 1D wave equation `u_tt = c² u_xx` on `[0, length]` with homogeneous Dirichlet boundaries
/// `u(0, t) = u(L, t) = 0` and zero initial velocity `u_t(x, 0) = 0`.
///
/// Enforces the mandatory Courant–Friedrichs–Lewy stability condition `C = c Δt / Δx <= 1.0`.
pub fn pde_wave_1d<F>(
    c: f64,
    length: f64,
    nx: usize,
    dt: f64,
    steps: usize,
    initial_disp: F,
) -> Result<Pde1DResult, StatsError>
where
    F: Fn(f64) -> f64,
{
    if !(c > 0.0
        && length > 0.0
        && dt > 0.0
        && c.is_finite()
        && length.is_finite()
        && dt.is_finite()
        && (2..=2000).contains(&nx)
        && steps <= 50_000)
    {
        return Err(StatsError::Domain(
            "pde_wave_1d requires c>0, L>0, dt>0, 2<=nx<=2000, steps<=50000".to_owned(),
        ));
    }
    let dx = length / (nx as f64);
    let courant = c * dt / dx;
    if !courant.is_finite() || courant > 1.0 + 1e-12 {
        return Err(StatsError::Domain(format!(
            "CFL stability violated for 1D wave equation: C = c*dt/dx = {courant:.6} > 1.0 (reduce dt <= {:.6})",
            dx / c
        )));
    }
    let c2 = courant * courant;

    let mut u_prev: Vec<f64> = (0..=nx)
        .map(|i| {
            if i == 0 || i == nx {
                0.0
            } else {
                initial_disp((i as f64) * dx)
            }
        })
        .collect();
    if u_prev.iter().any(|v| !v.is_finite()) {
        return Err(StatsError::Domain(
            "pde_wave_1d initial displacement produced non-finite value".to_owned(),
        ));
    }

    if steps == 0 {
        let max_abs = u_prev.iter().map(|v| v.abs()).fold(0.0_f64, f64::max);
        let midpoint_value = u_prev[nx / 2];
        return Ok(Pde1DResult {
            cfl: courant,
            dx,
            final_time: 0.0,
            grid: u_prev,
            max_abs,
            midpoint_value,
        });
    }

    // First time step using zero initial velocity: `u^1_i = u^0_i + 0.5*C^2*(u^0_{i+1} - 2u^0_i + u^0_{i-1})`.
    let mut u_curr = vec![0.0; nx + 1];
    for i in 1..nx {
        u_curr[i] = u_prev[i] + 0.5 * c2 * (u_prev[i + 1] - 2.0 * u_prev[i] + u_prev[i - 1]);
    }
    let mut u_next = vec![0.0; nx + 1];
    for _ in 1..steps {
        u_next[0] = 0.0;
        u_next[nx] = 0.0;
        for i in 1..nx {
            u_next[i] = 2.0 * u_curr[i] - u_prev[i]
                + c2 * (u_curr[i + 1] - 2.0 * u_curr[i] + u_curr[i - 1]);
        }
        std::mem::swap(&mut u_prev, &mut u_curr);
        std::mem::swap(&mut u_curr, &mut u_next);
    }

    let max_abs = u_curr.iter().map(|v| v.abs()).fold(0.0_f64, f64::max);
    let midpoint_value = u_curr[nx / 2];
    Ok(Pde1DResult {
        cfl: courant,
        dx,
        final_time: dt * (steps as f64),
        grid: u_curr,
        max_abs,
        midpoint_value,
    })
}

/// Solves 2D Laplace equation `u_xx + u_yy = 0` on a rectangular grid `(nx + 1) × (ny + 1)` with
/// constant Dirichlet boundary values `(top, bottom, left, right)` using Gauss–Seidel relaxation.
pub fn pde_laplace_2d(
    nx: usize,
    ny: usize,
    top: f64,
    bottom: f64,
    left: f64,
    right: f64,
    max_iter: usize,
) -> Result<PdeLaplace2DResult, StatsError> {
    if !(2..=200).contains(&nx)
        || !(2..=200).contains(&ny)
        || !top.is_finite()
        || !bottom.is_finite()
        || !left.is_finite()
        || !right.is_finite()
    {
        return Err(StatsError::Domain(
            "pde_laplace_2d requires 2 <= nx, ny <= 200 and finite boundary values".to_owned(),
        ));
    }
    let cols = nx + 1;
    let rows = ny + 1;
    let mut u = vec![0.25 * (top + bottom + left + right); rows * cols];

    // Enforce Dirichlet boundary conditions (row 0 = bottom, row ny = top).
    for c in 0..cols {
        u[c] = bottom;
        u[ny * cols + c] = top;
    }
    for r in 0..rows {
        u[r * cols] = left;
        u[r * cols + nx] = right;
    }
    // Corner averages for symmetry.
    u[0] = f64::midpoint(bottom, left);
    u[nx] = f64::midpoint(bottom, right);
    u[ny * cols] = f64::midpoint(top, left);
    u[ny * cols + nx] = f64::midpoint(top, right);

    let limit = max_iter.clamp(1, 50_000);
    let mut iters = 0usize;
    let mut max_diff = f64::INFINITY;
    while iters < limit {
        iters += 1;
        max_diff = 0.0;
        for r in 1..ny {
            for c in 1..nx {
                let idx = r * cols + c;
                let updated = 0.25 * (u[idx - 1] + u[idx + 1] + u[idx - cols] + u[idx + cols]);
                let diff = (updated - u[idx]).abs();
                if diff > max_diff {
                    max_diff = diff;
                }
                u[idx] = updated;
            }
        }
        if max_diff < 1e-11 {
            break;
        }
    }

    let center_value = u[(ny / 2) * cols + (nx / 2)];
    Ok(PdeLaplace2DResult {
        nx,
        ny,
        iterations: iters,
        max_residual: max_diff,
        center_value,
        grid: u,
    })
}
