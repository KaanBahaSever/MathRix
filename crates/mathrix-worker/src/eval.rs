//! Worker-side evaluation and 4-step verification pipeline (`eval`, `verify`, `replay`).
//!
//! Every job executes inside a fresh per-job [`Arena`] so intermediate DAG nodes are released
//! instantaneously when the job completes (ADR-0003). Session-level symbol assumptions and
//! definitions live in [`SessionState`] and are deterministically replayed from
//! [`SessionLogDto`] after any worker kill or restart (ADR-0006).

use std::time::Instant;

use mathrix_calculus::{
    diff, eval_diff_calls, eval_integrate_calls, eval_limit_calls, has_trig_of_var, polar_slope,
    used_degree_trig_in_calculus,
};
use mathrix_eval::flint_status;
use mathrix_eval_vm::Program;
use mathrix_geom::{GeomError, eval_geom_calls};
use mathrix_gpu::monte_carlo_integrate;
use mathrix_ir::{
    AngleMode, Arena, Assumptions, Budget, BuiltinFn, CancelToken, Constant, DisplayOptions,
    DomainMode, EvalContext, ExprId, Func, Interrupted, LowerError, Node, SymbolId, SymbolTable,
    lower, to_display,
};
use mathrix_lean::{LeanError, eval_lean_calls};
use mathrix_linalg::{LinalgError, eval_linalg_calls};
use mathrix_nt::{eval_nt_calls, is_top_level_factor_call};
use mathrix_num::{Ball, Precision, Rational};
use mathrix_numeric::{NumericError, eval_numeric_calls};
use mathrix_ode::{OdeError, eval_ode_calls};
use mathrix_proof::{ProofError, eval_proof_calls};
use mathrix_proto::{
    AngleDto, DiagnosticDto, DomainDto, ErrorDto, ErrorKind, EvalOpts, GoalDto, MetaDto,
    PrecisionTagDto, ResultDto, SessionLogDto, SizeEstimateDto, SolutionSetKindDto, SolveDto,
    SpanDto, VerdictDto, VerificationDto, VerificationStatusDto, ZeroEquivDto,
};
use mathrix_rules::RewriteCtx;
use mathrix_scenes::{SceneError, eval_scene_calls};
use mathrix_simplify::{
    SimplifyGoal, detect_huge_power, eval_ball_in_domain, eval_guaranteed_decimal_in_domain,
    simplify, substitute_symbols,
};
use mathrix_solve::{SolutionSet, solve as solve_equation};
use mathrix_stats::{StatsError, eval_stats_calls};
use mathrix_steps::{
    Assume, ExprPath, Lang, Localizer, NoopSink, RuleId, Step, StepKind, StepLevel, StepSink,
    Template, TraceSink,
};
use mathrix_structures::{StructureError, eval_structure_calls};
use mathrix_syntax::{
    DiagnosticSeverity, NumberFormat, ParseConfig, parse, print_code, print_latex, print_unicode,
};
use mathrix_units::{UnitError, convert_rational};
use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::SmallVec;

/// Deterministic fixed-seed non-trivial rational coordinates for Sprint 1 counterexample probing
/// (Contract v1.1 §6 / ADR-0004). Avoids degenerate points `0, 1, -1`.
const PROBE_RATIONALS: &[(i64, i64)] = &[
    (2, 1),
    (-3, 1),
    (1, 2),
    (5, 3),
    (-7, 4),
    (11, 5),
    (13, 7),
    (-17, 9),
    (19, 11),
    (-23, 13),
    (29, 17),
    (-31, 19),
    (37, 23),
    (-41, 29),
    (43, 31),
    (-47, 37),
];

/// Number of fixed-seed rational test points evaluated in `verify` step 3.
const VERIFY_PROBE_COUNT: usize = 8;

/// Replayable per-worker session state synchronized from the supervisor's [`SessionLogDto`].
#[derive(Clone, Debug, Default)]
pub struct SessionState {
    syms: SymbolTable,
    definitions: Vec<(String, String)>,
    assumptions: Vec<String>,
    session_rev: u64,
}

impl SessionState {
    /// Creates an empty session state.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the active session revision number.
    pub const fn session_rev(&self) -> u64 {
        self.session_rev
    }

    /// Rebuilds the worker's session state cleanly from an authoritative [`SessionLogDto`].
    pub fn apply_replay(&mut self, log: SessionLogDto) {
        self.syms = SymbolTable::new();
        self.definitions = log.definitions;
        self.assumptions = log.assumptions;
        self.session_rev = log.session_rev;

        for raw in &self.assumptions {
            apply_assumption_line(&mut self.syms, raw);
        }
    }
}

/// Executes an `eval` request on `input` with cooperative `cancel` checking.
pub fn run_eval(
    state: &mut SessionState,
    input: &str,
    opts: &EvalOpts,
    cancel: &CancelToken,
) -> Result<ResultDto, ErrorDto> {
    let start = Instant::now();
    let parsed = parse(input, &ParseConfig::default());
    let mut diagnostics = convert_diagnostics(&parsed.diagnostics);

    if parsed.ast.has_errors()
        || parsed
            .diagnostics
            .iter()
            .any(|d| d.severity == DiagnosticSeverity::Error)
    {
        return Err(first_syntax_error(&parsed.diagnostics));
    }

    let eval_ctx = to_eval_ctx(opts);
    let mut arena = Arena::default();
    let mut expr =
        lower(&parsed.ast, &mut arena, &mut state.syms, &eval_ctx).map_err(map_lower_error)?;
    expr = apply_definitions(
        &state.definitions,
        &mut arena,
        &mut state.syms,
        eval_ctx,
        expr,
    )?;

    // Dispatch top-level inline `solve(eq, var)` or `solve(eq)` directives directly to the exact
    // equation solver so CLI, MCP, and GUI worksheets all support inline `solve(...)`.
    if let Node::Apply(Func::User(fn_sym), args) = arena.get(expr).clone()
        && state.syms.name(fn_sym).eq_ignore_ascii_case("solve")
        && (args.len() == 1 || args.len() == 2)
    {
        let eq_expr = args[0];
        let var_sym = if args.len() == 2
            && let Node::Symbol(s) = arena.get(args[1])
        {
            *s
        } else {
            let mut free = collect_free_symbols(&arena, eq_expr);
            free.sort_by(|a, b| state.syms.name(*a).cmp(state.syms.name(*b)));
            free.iter()
                .copied()
                .find(|s| state.syms.name(*s) == "x")
                .or_else(|| free.into_iter().next())
                .unwrap_or_else(|| state.syms.intern("x"))
        };
        return run_solve_lowered(
            &mut arena,
            &state.syms,
            eq_expr,
            var_sym,
            eval_ctx,
            opts,
            cancel,
            diagnostics,
            start,
        );
    }

    // Evaluate embedded `dsolve(...)` / `rk45(...)` calls BEFORE `eval_diff_calls` so derivative
    // terms like `diff(y, x)` inside `dsolve(...)` are preserved for the ODE solver.
    expr = eval_ode_calls(&mut arena, &mut state.syms, expr, cancel).map_err(map_ode_error)?;

    let degree_calculus_hint = eval_ctx.angle == AngleMode::Degree
        && contains_calculus_directive(&arena, &state.syms, expr)
        && used_degree_trig_in_calculus(&arena, expr);
    if degree_calculus_hint {
        diagnostics.push(DiagnosticDto {
            code: "DegreeCalculusHint".to_owned(),
            message: "Degree mode active: calculus operations include the pi/180 chain factor."
                .to_owned(),
            span: None,
        });
    }

    let goal = to_simplify_goal(opts.goal);
    let budget = Budget::default();

    let (simplified, steps, assumptions) = if let Some(min_level) = StepLevel::from_dto(opts.steps)
    {
        let mut sink = TraceSink::new(min_level);
        let mut rcx = RewriteCtx::new(
            &mut arena,
            &state.syms,
            &eval_ctx,
            &budget,
            cancel,
            &mut sink,
        );
        let expanded_calc = eval_calculus_directives(&mut rcx, expr).map_err(map_interrupted)?;
        let pre_linalg = simplify(&mut rcx, expanded_calc, goal).map_err(map_interrupted)?;
        let after_s12 = eval_sprint12_calls(&mut rcx, pre_linalg)?;
        let after_units = eval_unit_convert_calls(rcx.arena, rcx.syms, after_s12, cancel)
            .map_err(map_unit_error)?;
        let after_linalg =
            eval_linalg_calls(rcx.arena, rcx.syms, after_units, eval_ctx.domain, cancel)
                .map_err(map_linalg_error)?;
        let pre_nt = if after_linalg == after_s12 {
            after_s12
        } else {
            simplify(&mut rcx, after_linalg, goal).map_err(map_interrupted)?
        };
        let preserve_factored = is_top_level_factor_call(rcx.arena, pre_nt);
        let after_nt = eval_nt_calls(&mut rcx, pre_nt).map_err(map_interrupted)?;
        let out = if preserve_factored || after_nt == pre_nt {
            after_nt
        } else {
            simplify(&mut rcx, after_nt, goal).map_err(map_interrupted)?
        };
        let raw_assumptions: Vec<_> = rcx.assumptions().to_vec();
        let fmt_expr = |id| format_expr_code(&arena, &state.syms, id);
        let localizer = Localizer::load(Lang::from(opts.lang));
        let step_dtos = sink.to_dtos(&localizer, &fmt_expr);
        let assumption_strs = format_assumptions(&raw_assumptions, &fmt_expr);
        (out, step_dtos, assumption_strs)
    } else {
        let mut sink = NoopSink;
        let mut rcx = RewriteCtx::new(
            &mut arena,
            &state.syms,
            &eval_ctx,
            &budget,
            cancel,
            &mut sink,
        );
        let expanded_calc = eval_calculus_directives(&mut rcx, expr).map_err(map_interrupted)?;
        let pre_linalg = simplify(&mut rcx, expanded_calc, goal).map_err(map_interrupted)?;
        let after_s12 = eval_sprint12_calls(&mut rcx, pre_linalg)?;
        let after_units = eval_unit_convert_calls(rcx.arena, rcx.syms, after_s12, cancel)
            .map_err(map_unit_error)?;
        let after_linalg =
            eval_linalg_calls(rcx.arena, rcx.syms, after_units, eval_ctx.domain, cancel)
                .map_err(map_linalg_error)?;
        let pre_nt = if after_linalg == after_s12 {
            after_s12
        } else {
            simplify(&mut rcx, after_linalg, goal).map_err(map_interrupted)?
        };
        let preserve_factored = is_top_level_factor_call(rcx.arena, pre_nt);
        let after_nt = eval_nt_calls(&mut rcx, pre_nt).map_err(map_interrupted)?;
        let out = if preserve_factored || after_nt == pre_nt {
            after_nt
        } else {
            simplify(&mut rcx, after_nt, goal).map_err(map_interrupted)?
        };
        let raw_assumptions: Vec<_> = rcx.assumptions().to_vec();
        let fmt_expr = |id| format_expr_code(&arena, &state.syms, id);
        let assumption_strs = format_assumptions(&raw_assumptions, &fmt_expr);
        (out, Vec::new(), assumption_strs)
    };

    if cancel.is_cancelled() {
        return Err(map_interrupted(Interrupted::Cancelled));
    }

    let display = to_display(&arena, &state.syms, simplified, &DisplayOptions::default());
    let exact_code = print_code(&display);
    let exact_latex = print_latex(&display);
    let exact_unicode = print_unicode(&display, &NumberFormat::default());

    let size_estimate = detect_huge_power(&arena, simplified).map(|est| SizeEstimateDto {
        digits: est.digits,
        leading: est.leading,
        exp10: est.exp10,
        is_reciprocal: est.is_reciprocal,
    });

    let (decimal_guaranteed, error_bound) = if size_estimate.is_some()
        || contains_huge_power(&arena, simplified)
    {
        (None, None)
    } else if collect_free_symbols(&arena, simplified).is_empty() {
        match eval_guaranteed_decimal_in_domain(&arena, simplified, opts.digits, eval_ctx.domain) {
            Some((dec, bound)) => (Some(dec), Some(bound)),
            None => (None, None),
        }
    } else {
        (None, None)
    };

    let timing_ms = start.elapsed().as_secs_f64() * 1000.0;

    Ok(ResultDto {
        exact_code,
        exact_latex,
        exact_unicode,
        decimal_guaranteed,
        error_bound,
        size_estimate,
        zero_equiv: None,
        verdict: None,
        counterexample: None,
        assumptions,
        steps,
        verification: None,
        meta: MetaDto {
            precision_tag: PrecisionTagDto::Exact,
            backend_used: "pure_rust".to_owned(),
            hardware_used: "cpu_worker".to_owned(),
            timing_ms,
        },
        diagnostics,
        degree_calculus_hint,
        solve: None,
    })
}

/// Executes an explicit `Diff { input, var, opts }` request using `mathrix-calculus::diff`.
pub fn run_diff(
    state: &mut SessionState,
    input: &str,
    var: &str,
    opts: &EvalOpts,
    cancel: &CancelToken,
) -> Result<ResultDto, ErrorDto> {
    let start = Instant::now();
    let parsed = parse(input, &ParseConfig::default());
    let mut diagnostics = convert_diagnostics(&parsed.diagnostics);

    if parsed.ast.has_errors()
        || parsed
            .diagnostics
            .iter()
            .any(|d| d.severity == DiagnosticSeverity::Error)
    {
        return Err(first_syntax_error(&parsed.diagnostics));
    }

    let var_trimmed = var.trim();
    if var_trimmed.is_empty() {
        return Err(ErrorDto {
            kind: ErrorKind::Syntax,
            message: "differentiation variable name cannot be empty".to_owned(),
            span: None,
        });
    }

    let eval_ctx = to_eval_ctx(opts);
    let mut arena = Arena::default();
    let mut expr =
        lower(&parsed.ast, &mut arena, &mut state.syms, &eval_ctx).map_err(map_lower_error)?;
    expr = apply_definitions(
        &state.definitions,
        &mut arena,
        &mut state.syms,
        eval_ctx,
        expr,
    )?;

    let var_sym = state.syms.intern(var_trimmed);
    // Evaluate embedded `dsolve(...)` / `rk45(...)` calls BEFORE `eval_diff_calls` so derivative
    // terms like `diff(y, x)` inside `dsolve(...)` are preserved for the ODE solver.
    expr = eval_ode_calls(&mut arena, &mut state.syms, expr, cancel).map_err(map_ode_error)?;

    let degree_calculus_hint = eval_ctx.angle == AngleMode::Degree
        && (used_degree_trig_in_calculus(&arena, expr) || has_trig_of_var(&arena, expr, var_sym));
    if degree_calculus_hint {
        diagnostics.push(DiagnosticDto {
            code: "DegreeCalculusHint".to_owned(),
            message: "Degree mode active: calculus operations include the pi/180 chain factor."
                .to_owned(),
            span: None,
        });
    }

    let budget = Budget::default();
    let (simplified, steps, assumptions) = if let Some(min_level) = StepLevel::from_dto(opts.steps)
    {
        let mut sink = TraceSink::new(min_level);
        let mut rcx = RewriteCtx::new(
            &mut arena,
            &state.syms,
            &eval_ctx,
            &budget,
            cancel,
            &mut sink,
        );
        let pre = eval_calculus_directives(&mut rcx, expr).map_err(map_interrupted)?;
        let out = diff(&mut rcx, pre, var_sym).map_err(map_interrupted)?;
        let raw_assumptions: Vec<_> = rcx.assumptions().to_vec();
        let fmt_expr = |id| format_expr_code(&arena, &state.syms, id);
        let localizer = Localizer::load(Lang::from(opts.lang));
        let step_dtos = sink.to_dtos(&localizer, &fmt_expr);
        let assumption_strs = format_assumptions(&raw_assumptions, &fmt_expr);
        (out, step_dtos, assumption_strs)
    } else {
        let mut sink = NoopSink;
        let mut rcx = RewriteCtx::new(
            &mut arena,
            &state.syms,
            &eval_ctx,
            &budget,
            cancel,
            &mut sink,
        );
        let pre = eval_calculus_directives(&mut rcx, expr).map_err(map_interrupted)?;
        let out = diff(&mut rcx, pre, var_sym).map_err(map_interrupted)?;
        let raw_assumptions: Vec<_> = rcx.assumptions().to_vec();
        let fmt_expr = |id| format_expr_code(&arena, &state.syms, id);
        let assumption_strs = format_assumptions(&raw_assumptions, &fmt_expr);
        (out, Vec::new(), assumption_strs)
    };

    if cancel.is_cancelled() {
        return Err(map_interrupted(Interrupted::Cancelled));
    }

    let display = to_display(&arena, &state.syms, simplified, &DisplayOptions::default());
    let exact_code = print_code(&display);
    let exact_latex = print_latex(&display);
    let exact_unicode = print_unicode(&display, &NumberFormat::default());

    let (decimal_guaranteed, error_bound) = if !contains_huge_power(&arena, simplified)
        && collect_free_symbols(&arena, simplified).is_empty()
    {
        match eval_guaranteed_decimal_in_domain(&arena, simplified, opts.digits, eval_ctx.domain) {
            Some((dec, bound)) => (Some(dec), Some(bound)),
            None => (None, None),
        }
    } else {
        (None, None)
    };

    Ok(ResultDto {
        exact_code,
        exact_latex,
        exact_unicode,
        decimal_guaranteed,
        error_bound,
        size_estimate: None,
        zero_equiv: None,
        verdict: None,
        counterexample: None,
        assumptions,
        steps,
        verification: None,
        meta: MetaDto {
            precision_tag: PrecisionTagDto::Exact,
            backend_used: "pure_rust".to_owned(),
            hardware_used: "cpu_worker".to_owned(),
            timing_ms: start.elapsed().as_secs_f64() * 1000.0,
        },
        diagnostics,
        degree_calculus_hint,
        solve: None,
    })
}

/// Executes an explicit `Solve { input, var, opts }` request using `mathrix-solve::solve`.
pub fn run_solve(
    state: &mut SessionState,
    input: &str,
    var: &str,
    opts: &EvalOpts,
    cancel: &CancelToken,
) -> Result<ResultDto, ErrorDto> {
    let start = Instant::now();
    let parsed = parse(input, &ParseConfig::default());
    let diagnostics = convert_diagnostics(&parsed.diagnostics);

    if parsed.ast.has_errors()
        || parsed
            .diagnostics
            .iter()
            .any(|d| d.severity == DiagnosticSeverity::Error)
    {
        return Err(first_syntax_error(&parsed.diagnostics));
    }

    let var_trimmed = var.trim();
    if var_trimmed.is_empty() {
        return Err(ErrorDto {
            kind: ErrorKind::Syntax,
            message: "solve variable name cannot be empty".to_owned(),
            span: None,
        });
    }

    let eval_ctx = to_eval_ctx(opts);
    let mut arena = Arena::default();
    let mut expr =
        lower(&parsed.ast, &mut arena, &mut state.syms, &eval_ctx).map_err(map_lower_error)?;
    expr = apply_definitions(
        &state.definitions,
        &mut arena,
        &mut state.syms,
        eval_ctx,
        expr,
    )?;
    let var_sym = state.syms.intern(var_trimmed);

    run_solve_lowered(
        &mut arena,
        &state.syms,
        expr,
        var_sym,
        eval_ctx,
        opts,
        cancel,
        diagnostics,
        start,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_solve_lowered(
    arena: &mut Arena,
    syms: &SymbolTable,
    expr: ExprId,
    var_sym: SymbolId,
    eval_ctx: EvalContext,
    opts: &EvalOpts,
    cancel: &CancelToken,
    mut diagnostics: Vec<DiagnosticDto>,
    start: Instant,
) -> Result<ResultDto, ErrorDto> {
    let budget = Budget::default();
    let (outcome, steps, assumptions) = if let Some(min_level) = StepLevel::from_dto(opts.steps) {
        let mut sink = TraceSink::new(min_level);
        let mut rcx = RewriteCtx::new(arena, syms, &eval_ctx, &budget, cancel, &mut sink);
        let out = solve_equation(&mut rcx, expr, var_sym).map_err(map_interrupted)?;
        let raw_assumptions: Vec<_> = rcx.assumptions().to_vec();
        let fmt_expr = |id| format_expr_code(arena, syms, id);
        let localizer = Localizer::load(Lang::from(opts.lang));
        let step_dtos = sink.to_dtos(&localizer, &fmt_expr);
        let assumption_strs = format_assumptions(&raw_assumptions, &fmt_expr);
        (out, step_dtos, assumption_strs)
    } else {
        let mut sink = NoopSink;
        let mut rcx = RewriteCtx::new(arena, syms, &eval_ctx, &budget, cancel, &mut sink);
        let out = solve_equation(&mut rcx, expr, var_sym).map_err(map_interrupted)?;
        let raw_assumptions: Vec<_> = rcx.assumptions().to_vec();
        let fmt_expr = |id| format_expr_code(arena, syms, id);
        let assumption_strs = format_assumptions(&raw_assumptions, &fmt_expr);
        (out, Vec::new(), assumption_strs)
    };

    if cancel.is_cancelled() {
        return Err(map_interrupted(Interrupted::Cancelled));
    }

    let var_name = syms.name(var_sym);
    let extraneous_code: Vec<String> = outcome
        .extraneous
        .iter()
        .map(|&id| format_expr_code(arena, syms, id))
        .collect();
    if !extraneous_code.is_empty() {
        diagnostics.push(DiagnosticDto {
            code: "ExtraneousRootRejected".to_owned(),
            message: format!(
                "Rejected extraneous candidate root(s): {}",
                extraneous_code.join(", ")
            ),
            span: None,
        });
    }
    if outcome.complex_hint {
        diagnostics.push(DiagnosticDto {
            code: "ComplexRootsHint".to_owned(),
            message: "No real solutions exist; switch domain to Complex (ℂ) for complex roots."
                .to_owned(),
            span: None,
        });
    }

    let mut solutions_code = Vec::new();
    let mut solutions_latex = Vec::new();
    let mut solutions_unicode = Vec::new();
    let mut solutions_decimal = Vec::new();

    let kind = match &outcome.solutions {
        SolutionSet::Finite(roots) => {
            for &r in roots {
                let d = to_display(arena, syms, r, &DisplayOptions::default());
                solutions_code.push(print_code(&d));
                solutions_latex.push(print_latex(&d));
                solutions_unicode.push(print_unicode(&d, &NumberFormat::default()));
                let dec = if !contains_huge_power(arena, r)
                    && collect_free_symbols(arena, r).is_empty()
                {
                    eval_guaranteed_decimal_in_domain(arena, r, opts.digits, eval_ctx.domain)
                        .map(|(s, _)| s)
                } else {
                    None
                };
                solutions_decimal.push(dec);
            }
            SolutionSetKindDto::Finite
        }
        SolutionSet::AllReals => SolutionSetKindDto::AllReals,
        SolutionSet::NoSolution => SolutionSetKindDto::NoSolution,
        SolutionSet::Unsupported => SolutionSetKindDto::Unsupported,
    };

    let (exact_code, exact_latex, exact_unicode, decimal_guaranteed) = match kind {
        SolutionSetKindDto::Finite => {
            let code_str = if solutions_code.len() == 1 {
                format!("{var_name} = {}", solutions_code[0])
            } else {
                format!("{var_name} = {}", solutions_code.join(", "))
            };
            let latex_str = if solutions_latex.len() == 1 {
                format!("{var_name} = {}", solutions_latex[0])
            } else {
                format!("{var_name} = {}", solutions_latex.join(",\\; "))
            };
            let unicode_str = if solutions_unicode.len() == 1 {
                format!("{var_name} = {}", solutions_unicode[0])
            } else {
                solutions_unicode
                    .iter()
                    .enumerate()
                    .map(|(i, s)| format!("{var_name}{} = {s}", subscript_num(i + 1)))
                    .collect::<Vec<_>>()
                    .join(",  ")
            };
            let dec_summary = if solutions_decimal.iter().any(Option::is_some) {
                if solutions_decimal.len() == 1 {
                    solutions_decimal[0].clone()
                } else {
                    let parts: Vec<String> = solutions_decimal
                        .iter()
                        .enumerate()
                        .filter_map(|(i, opt)| {
                            opt.as_ref()
                                .map(|d| format!("{var_name}{} ≈ {d}", subscript_num(i + 1)))
                        })
                        .collect();
                    if parts.is_empty() {
                        None
                    } else {
                        Some(parts.join(",  "))
                    }
                }
            } else {
                None
            };
            (code_str, latex_str, unicode_str, dec_summary)
        }
        SolutionSetKindDto::AllReals => match eval_ctx.domain {
            DomainMode::Real => (
                "all reals".to_owned(),
                format!("\\forall {var_name} \\in \\mathbb{{R}}"),
                format!("∀{var_name} ∈ ℝ"),
                None,
            ),
            DomainMode::Complex => (
                "all complex".to_owned(),
                format!("\\forall {var_name} \\in \\mathbb{{C}}"),
                format!("∀{var_name} ∈ ℂ"),
                None,
            ),
        },
        SolutionSetKindDto::NoSolution => (
            "no solution".to_owned(),
            "\\varnothing".to_owned(),
            "∅".to_owned(),
            None,
        ),
        SolutionSetKindDto::Unsupported => (
            "unsupported".to_owned(),
            "\\text{unsupported}".to_owned(),
            "unsupported".to_owned(),
            None,
        ),
    };

    let solve_dto = SolveDto {
        kind,
        solutions_code,
        solutions_latex,
        solutions_unicode,
        solutions_decimal,
        extraneous_code,
        complex_hint: outcome.complex_hint,
    };

    Ok(ResultDto {
        exact_code,
        exact_latex,
        exact_unicode,
        decimal_guaranteed,
        error_bound: None,
        size_estimate: None,
        zero_equiv: None,
        verdict: None,
        counterexample: None,
        assumptions,
        steps,
        verification: None,
        meta: MetaDto {
            precision_tag: PrecisionTagDto::Exact,
            backend_used: "pure_rust".to_owned(),
            hardware_used: "cpu_worker".to_owned(),
            timing_ms: start.elapsed().as_secs_f64() * 1000.0,
        },
        diagnostics,
        degree_calculus_hint: false,
        solve: Some(solve_dto),
    })
}

fn subscript_num(n: usize) -> String {
    const SUBS: [char; 10] = ['₀', '₁', '₂', '₃', '₄', '₅', '₆', '₇', '₈', '₉'];
    n.to_string()
        .chars()
        .map(|ch| ch.to_digit(10).map_or(ch, |d| SUBS[d as usize]))
        .collect()
}

/// Evaluates embedded `diff(...)`, `integrate(...)`, `limit(...)`, and top-level
/// `polar_slope(r, theta)` directives.
fn eval_calculus_directives(rcx: &mut RewriteCtx<'_>, expr: ExprId) -> Result<ExprId, Interrupted> {
    if let Node::Apply(Func::User(fn_sym), args) = rcx.arena.get(expr).clone()
        && rcx.syms.name(fn_sym) == "polar_slope"
        && args.len() == 2
        && let Node::Symbol(theta_sym) = rcx.arena.get(args[1]).clone()
    {
        let r_expr = eval_diff_calls(rcx, args[0])?;
        let r_expr = eval_integrate_calls(rcx, r_expr)?;
        let r_expr = eval_limit_calls(rcx, r_expr)?;
        return polar_slope(rcx, r_expr, theta_sym);
    }
    let after_diff = eval_diff_calls(rcx, expr)?;
    let after_int = eval_integrate_calls(rcx, after_diff)?;
    eval_limit_calls(rcx, after_int)
}

/// Returns `true` if `root` contains a calculus directive (`diff(...)`, `integrate(...)`,
/// `limit(...)`, or `polar_slope(...)`) so plain degree-mode trigonometry (`sin(x)`) never
/// triggers a false calculus warning.
///
/// Uses an explicit worklist so arbitrarily deep DAGs can never overflow the Rust call stack.
fn contains_calculus_directive(arena: &Arena, syms: &SymbolTable, root: ExprId) -> bool {
    let mut visited: FxHashSet<ExprId> = FxHashSet::default();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        if !visited.insert(id) {
            continue;
        }
        match arena.get(id) {
            Node::Integer(_)
            | Node::Rational(_)
            | Node::Symbol(_)
            | Node::Constant(_)
            | Node::Str(_) => {}
            Node::Matrix { entries, .. } => stack.extend_from_slice(entries),
            Node::Add(xs) | Node::Mul(xs) => stack.extend_from_slice(xs),
            Node::Pow(a, b) | Node::Rel(_, a, b) => {
                stack.push(*a);
                stack.push(*b);
            }
            Node::Apply(func, args) => {
                let is_calc = match func {
                    Func::Builtin(BuiltinFn::Diff | BuiltinFn::Integrate | BuiltinFn::Limit) => {
                        true
                    }
                    Func::User(s) => syms.name(*s) == "polar_slope",
                    Func::Builtin(_) => false,
                };
                if is_calc {
                    return true;
                }
                stack.extend_from_slice(args);
            }
        }
    }
    false
}

/// Executes the Sprint 1 four-step zero-equivalence ladder for `verify <lhs> <rhs>`:
/// 1. Exact ASF (+ Expand) simplification of `lhs - rhs == 0` ⇒ `Proven`.
/// 2. Constant expression adaptive ball exclusion (`0 ∉ Ball`) ⇒ `Refuted`.
/// 3. Free-variable 8-point fixed-seed rational probing ⇒ `Refuted` with counterexample.
/// 4. Honest `Unknown` (`NumericallyConsistent` when all valid probes enclosed `0`).
pub fn run_verify(
    state: &mut SessionState,
    lhs_str: &str,
    rhs_str: &str,
    opts: &EvalOpts,
    cancel: &CancelToken,
) -> Result<ResultDto, ErrorDto> {
    let start = Instant::now();

    let parsed_lhs = parse(lhs_str, &ParseConfig::default());
    let mut diagnostics = convert_diagnostics(&parsed_lhs.diagnostics);
    if parsed_lhs.ast.has_errors()
        || parsed_lhs
            .diagnostics
            .iter()
            .any(|d| d.severity == DiagnosticSeverity::Error)
    {
        return Err(first_syntax_error(&parsed_lhs.diagnostics));
    }

    let parsed_rhs = parse(rhs_str, &ParseConfig::default());
    diagnostics.extend(convert_diagnostics(&parsed_rhs.diagnostics));
    if parsed_rhs.ast.has_errors()
        || parsed_rhs
            .diagnostics
            .iter()
            .any(|d| d.severity == DiagnosticSeverity::Error)
    {
        return Err(first_syntax_error(&parsed_rhs.diagnostics));
    }

    let eval_ctx = to_eval_ctx(opts);
    let mut arena = Arena::default();
    let lhs_id =
        lower(&parsed_lhs.ast, &mut arena, &mut state.syms, &eval_ctx).map_err(map_lower_error)?;
    let rhs_id =
        lower(&parsed_rhs.ast, &mut arena, &mut state.syms, &eval_ctx).map_err(map_lower_error)?;

    let lhs_id = apply_definitions(
        &state.definitions,
        &mut arena,
        &mut state.syms,
        eval_ctx,
        lhs_id,
    )?;
    let rhs_id = apply_definitions(
        &state.definitions,
        &mut arena,
        &mut state.syms,
        eval_ctx,
        rhs_id,
    )?;

    let diff_raw = arena.sub(lhs_id, rhs_id).map_err(map_interrupted)?;
    let budget = Budget::default();

    let min_level = StepLevel::from_dto(opts.steps);
    let mut trace_sink = min_level.map(TraceSink::new);
    let mut collected_assumptions = Vec::new();

    // Step 1a: Evaluate embedded `diff(...)` / `polar_slope(...)` and minimal ASF simplification.
    let diff_auto = {
        let mut noop = NoopSink;
        let sink: &mut dyn StepSink = match &mut trace_sink {
            Some(s) => s,
            None => &mut noop,
        };
        let mut rcx = RewriteCtx::new(&mut arena, &state.syms, &eval_ctx, &budget, cancel, sink);
        let diff_calc = eval_calculus_directives(&mut rcx, diff_raw).map_err(map_interrupted)?;
        let pre_nt = simplify(&mut rcx, diff_calc, SimplifyGoal::Auto).map_err(map_interrupted)?;
        let after_nt = eval_nt_calls(&mut rcx, pre_nt).map_err(map_interrupted)?;
        let out = if after_nt == pre_nt {
            after_nt
        } else {
            simplify(&mut rcx, after_nt, SimplifyGoal::Auto).map_err(map_interrupted)?
        };
        collected_assumptions.extend_from_slice(rcx.assumptions());
        out
    };

    // Step 1b: If non-zero after minimal ASF, try polynomial expansion under budget.
    let diff_best = if is_exact_zero(&arena, diff_auto) {
        diff_auto
    } else {
        let mut noop = NoopSink;
        let sink: &mut dyn StepSink = match &mut trace_sink {
            Some(s) => s,
            None => &mut noop,
        };
        let mut rcx = RewriteCtx::new(&mut arena, &state.syms, &eval_ctx, &budget, cancel, sink);
        match simplify(&mut rcx, diff_auto, SimplifyGoal::Expand) {
            Ok(expanded) => {
                collected_assumptions.extend_from_slice(rcx.assumptions());
                expanded
            }
            Err(Interrupted::BudgetExceeded) => diff_auto,
            Err(other) => return Err(map_interrupted(other)),
        }
    };

    // Undefined expressions (e.g. `1/0 == 0` or `0^0 == 1`) are NEVER proven equal.
    if contains_undefined(&arena, diff_best) {
        return Ok(build_verify_result(
            &arena,
            &state.syms,
            diff_best,
            ZeroEquivDto::Unknown,
            VerdictDto::Unknown,
            None,
            VerificationDto {
                status: VerificationStatusDto::Unknown,
                method: "expression_undefined".to_owned(),
                digits: None,
            },
            &collected_assumptions,
            trace_sink.as_ref(),
            opts,
            diagnostics,
            start,
        ));
    }

    // Step 1 verdict: `lhs - rhs` simplified to exact `0`.
    if is_exact_zero(&arena, diff_best) {
        // Domain-assumption honesty: in Real mode, if simplification cancelled an interval- or
        // trig-pole-restricted subexpression (`ln`, `log10`, even root, `tan`), verify that `lhs`
        // and `rhs` share the same real domain before claiming unconditional `Proven`.
        // This keeps `diff(x*ln(x)-x, x) == ln(x)` and `x/x == 1` (isolated point) Proven, while
        // preventing `0*ln(x) == 0`, `ln(x) - ln(x) == 0`, or `tan(x) - tan(x) == 0` from falsely
        // returning unconditional `Proven`.
        if eval_ctx.domain == DomainMode::Real
            && collected_assumptions
                .iter()
                .any(|a| is_domain_interval_or_pole_assumption(&arena, a))
        {
            let lhs_probe = if contains_calculus_directive(&arena, &state.syms, lhs_id) {
                let mut noop = NoopSink;
                let mut rcx = RewriteCtx::new(
                    &mut arena,
                    &state.syms,
                    &eval_ctx,
                    &budget,
                    cancel,
                    &mut noop,
                );
                eval_calculus_directives(&mut rcx, lhs_id).unwrap_or(lhs_id)
            } else {
                lhs_id
            };
            let rhs_probe = if contains_calculus_directive(&arena, &state.syms, rhs_id) {
                let mut noop = NoopSink;
                let mut rcx = RewriteCtx::new(
                    &mut arena,
                    &state.syms,
                    &eval_ctx,
                    &budget,
                    cancel,
                    &mut noop,
                );
                eval_calculus_directives(&mut rcx, rhs_id).unwrap_or(rhs_id)
            } else {
                rhs_id
            };
            if has_asymmetric_real_domain(
                &arena,
                &state.syms,
                lhs_probe,
                rhs_probe,
                &collected_assumptions,
            ) {
                return Ok(build_verify_result(
                    &arena,
                    &state.syms,
                    diff_best,
                    ZeroEquivDto::Unknown,
                    VerdictDto::Unknown,
                    None,
                    VerificationDto {
                        status: VerificationStatusDto::Unknown,
                        method: "domain_restricted_equivalence".to_owned(),
                        digits: None,
                    },
                    &collected_assumptions,
                    trace_sink.as_ref(),
                    opts,
                    diagnostics,
                    start,
                ));
            }
        }

        if let Some(sink) = &mut trace_sink {
            let zero = arena.int(0i64).map_err(map_interrupted)?;
            sink.record(Step {
                rule: RuleId("verify.zero_by_simplification"),
                kind: StepKind::Verify,
                path: ExprPath::root(),
                before: diff_raw,
                after: zero,
                why: Template::simple("verify.zero_by_simplification"),
                level: StepLevel::Standard,
                assumptions: SmallVec::new(),
                children: Vec::new(),
            });
        }
        return Ok(build_verify_result(
            &arena,
            &state.syms,
            diff_best,
            ZeroEquivDto::True,
            VerdictDto::Proven,
            None,
            VerificationDto {
                status: VerificationStatusDto::Proven,
                method: "symbolic_asf".to_owned(),
                digits: None,
            },
            &collected_assumptions,
            trace_sink.as_ref(),
            opts,
            diagnostics,
            start,
        ));
    }

    // Collect free variables in deterministic lexicographical order of symbol name.
    let mut free_syms = collect_free_symbols(&arena, diff_best);
    free_syms.sort_by(|&a, &b| state.syms.name(a).cmp(state.syms.name(b)));

    let mut consistent_points = 0usize;

    if free_syms.is_empty() {
        // Step 2: Constant expression — adaptive rigorous ball evaluation.
        let p_max = Precision::max_for_digits(opts.digits.clamp(1, 2000));
        let mut prec = Precision::clamped(128);
        let empty_env = FxHashMap::default();

        loop {
            if cancel.is_cancelled() {
                return Err(map_interrupted(Interrupted::Cancelled));
            }
            if contains_huge_power(&arena, diff_best) {
                break;
            }
            match eval_ball_in_domain(&arena, diff_best, &empty_env, prec, eval_ctx.domain) {
                Some(ball) if ball.is_finite() && !ball.contains_zero() => {
                    if let Some(sink) = &mut trace_sink {
                        sink.record(Step {
                            rule: RuleId("verify.ball_excludes_zero"),
                            kind: StepKind::Verify,
                            path: ExprPath::root(),
                            before: diff_best,
                            after: diff_best,
                            why: Template::simple("verify.ball_excludes_zero"),
                            level: StepLevel::Standard,
                            assumptions: SmallVec::new(),
                            children: Vec::new(),
                        });
                    }
                    return Ok(build_verify_result(
                        &arena,
                        &state.syms,
                        diff_best,
                        ZeroEquivDto::False,
                        VerdictDto::Refuted,
                        None,
                        VerificationDto {
                            status: VerificationStatusDto::Disproven,
                            method: "ball_excludes_zero".to_owned(),
                            digits: Some(opts.digits),
                        },
                        &collected_assumptions,
                        trace_sink.as_ref(),
                        opts,
                        diagnostics,
                        start,
                    ));
                }
                Some(ball) if ball.is_finite() => {
                    consistent_points = 1;
                    if prec.0 >= p_max.0 || prec.0 >= 2048 {
                        break;
                    }
                    prec = prec.doubled_capped(p_max);
                }
                _ => break,
            }
        }
    } else {
        // Step 3: Free variables — 8 fixed-seed rational test points.
        for point_idx in 0..VERIFY_PROBE_COUNT {
            if cancel.is_cancelled() {
                return Err(map_interrupted(Interrupted::Cancelled));
            }

            let mut ball_env: FxHashMap<SymbolId, Ball> = FxHashMap::default();
            let mut rat_pairs: Vec<(SymbolId, Rational)> = Vec::with_capacity(free_syms.len());
            let prec = Precision::clamped(256);

            for (var_idx, &sym) in free_syms.iter().enumerate() {
                let (mut num, den) =
                    PROBE_RATIONALS[(point_idx * 3 + var_idx) % PROBE_RATIONALS.len()];
                let assume = state.syms.assumptions(sym);
                if assume.is_positive() || assume.is_nonnegative() {
                    num = num.abs();
                }
                let q = if assume.is_integer() {
                    Rational::from(num)
                } else {
                    Rational::from_i64_pair(num, den).expect("probe denominator is non-zero")
                };
                ball_env.insert(sym, Ball::from_rational(&q, prec));
                rat_pairs.push((sym, q));
            }

            let mut refuted = false;
            let mut consistent = false;

            if let Some(ball) =
                eval_ball_in_domain(&arena, diff_best, &ball_env, prec, eval_ctx.domain)
            {
                if ball.is_finite() && !ball.contains_zero() {
                    refuted = true;
                } else if ball.is_finite() {
                    // Retry once at 512 bits to eliminate narrow false positives near zero.
                    let hi_prec = Precision::clamped(512);
                    let hi_env: FxHashMap<SymbolId, Ball> = rat_pairs
                        .iter()
                        .map(|(sym, q)| (*sym, Ball::from_rational(q, hi_prec)))
                        .collect();
                    if let Some(hi_ball) =
                        eval_ball_in_domain(&arena, diff_best, &hi_env, hi_prec, eval_ctx.domain)
                    {
                        if hi_ball.is_finite() && !hi_ball.contains_zero() {
                            refuted = true;
                        } else if hi_ball.is_finite() {
                            consistent = true;
                        }
                    }
                }
            } else {
                // Symbolic exact rational substitution fallback when ball evaluation cannot evaluate
                // (e.g., symbolic user functions or reducible exact cancellations).
                let mut subst_map: FxHashMap<SymbolId, ExprId> = FxHashMap::default();
                for &(sym, ref q) in &rat_pairs {
                    let q_id = arena.rat(q.clone()).map_err(map_interrupted)?;
                    subst_map.insert(sym, q_id);
                }
                if let Ok(subbed) = substitute_symbols(&mut arena, diff_best, &subst_map) {
                    let mut noop = NoopSink;
                    let mut rcx = RewriteCtx::new(
                        &mut arena,
                        &state.syms,
                        &eval_ctx,
                        &budget,
                        cancel,
                        &mut noop,
                    );
                    if let Ok(simp) = simplify(&mut rcx, subbed, SimplifyGoal::Auto) {
                        match arena.get(simp) {
                            Node::Integer(i) if i.is_zero() => consistent = true,
                            Node::Integer(_) | Node::Rational(_) => refuted = true,
                            _ => {}
                        }
                    }
                }
            }

            if refuted {
                let ce = format_counterexample(&state.syms, &rat_pairs);
                if let Some(sink) = &mut trace_sink {
                    sink.record(Step {
                        rule: RuleId("verify.counterexample_point"),
                        kind: StepKind::Verify,
                        path: ExprPath::root(),
                        before: diff_best,
                        after: diff_best,
                        why: Template::with_text("verify.counterexample_point", ce.clone()),
                        level: StepLevel::Standard,
                        assumptions: SmallVec::new(),
                        children: Vec::new(),
                    });
                }
                return Ok(build_verify_result(
                    &arena,
                    &state.syms,
                    diff_best,
                    ZeroEquivDto::False,
                    VerdictDto::Refuted,
                    Some(ce),
                    VerificationDto {
                        status: VerificationStatusDto::Disproven,
                        method: "rational_counterexample".to_owned(),
                        digits: Some(opts.digits),
                    },
                    &collected_assumptions,
                    trace_sink.as_ref(),
                    opts,
                    diagnostics,
                    start,
                ));
            }

            if consistent {
                consistent_points += 1;
            }
        }
    }

    // Step 4: Honest Unknown (never guess `Proven` from numerical probing alone).
    let verification = if consistent_points > 0 {
        VerificationDto {
            status: VerificationStatusDto::NumericallyConsistent,
            method: if free_syms.is_empty() {
                "ball_contains_zero".to_owned()
            } else {
                format!("rational_probe_{consistent_points}_points")
            },
            digits: Some(opts.digits),
        }
    } else {
        VerificationDto {
            status: VerificationStatusDto::Unknown,
            method: "undecided".to_owned(),
            digits: None,
        }
    };

    Ok(build_verify_result(
        &arena,
        &state.syms,
        diff_best,
        ZeroEquivDto::Unknown,
        VerdictDto::Unknown,
        None,
        verification,
        &collected_assumptions,
        trace_sink.as_ref(),
        opts,
        diagnostics,
        start,
    ))
}

#[allow(clippy::too_many_arguments)]
fn build_verify_result(
    arena: &Arena,
    syms: &SymbolTable,
    residual: ExprId,
    zero_equiv: ZeroEquivDto,
    verdict: VerdictDto,
    counterexample: Option<String>,
    verification: VerificationDto,
    raw_assumptions: &[mathrix_steps::Assume],
    trace_sink: Option<&TraceSink>,
    opts: &EvalOpts,
    diagnostics: Vec<DiagnosticDto>,
    start: Instant,
) -> ResultDto {
    let display = to_display(arena, syms, residual, &DisplayOptions::default());
    let exact_code = print_code(&display);
    let exact_latex = print_latex(&display);
    let exact_unicode = print_unicode(&display, &NumberFormat::default());

    let fmt_expr = |id| format_expr_code(arena, syms, id);
    let steps = trace_sink.map_or_else(Vec::new, |sink| {
        let localizer = Localizer::load(Lang::from(opts.lang));
        sink.to_dtos(&localizer, &fmt_expr)
    });
    let assumptions = format_assumptions(raw_assumptions, &fmt_expr);

    let precision_tag = match verdict {
        VerdictDto::Proven => PrecisionTagDto::Exact,
        VerdictDto::Refuted | VerdictDto::Unknown => PrecisionTagDto::Guaranteed,
    };

    ResultDto {
        exact_code,
        exact_latex,
        exact_unicode,
        decimal_guaranteed: None,
        error_bound: None,
        size_estimate: None,
        zero_equiv: Some(zero_equiv),
        verdict: Some(verdict),
        counterexample,
        assumptions,
        steps,
        verification: Some(verification),
        meta: MetaDto {
            precision_tag,
            backend_used: "pure_rust".to_owned(),
            hardware_used: "cpu_worker".to_owned(),
            timing_ms: start.elapsed().as_secs_f64() * 1000.0,
        },
        diagnostics,
        degree_calculus_hint: false,
        solve: None,
    }
}

fn format_expr_code(arena: &Arena, syms: &SymbolTable, id: ExprId) -> String {
    let disp = to_display(arena, syms, id, &DisplayOptions::default());
    print_code(&disp)
}

fn format_assumptions(
    assumptions: &[mathrix_steps::Assume],
    fmt_expr: &dyn Fn(ExprId) -> String,
) -> Vec<String> {
    let mut out = Vec::new();
    for a in assumptions {
        let s = a.format_with(fmt_expr);
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

fn format_counterexample(syms: &SymbolTable, assignments: &[(SymbolId, Rational)]) -> String {
    assignments
        .iter()
        .map(|(sym, q)| format!("{} = {q}", syms.name(*sym)))
        .collect::<Vec<_>>()
        .join(", ")
}

fn apply_definitions(
    definitions: &[(String, String)],
    arena: &mut Arena,
    syms: &mut SymbolTable,
    eval_ctx: EvalContext,
    mut expr: ExprId,
) -> Result<ExprId, ErrorDto> {
    if definitions.is_empty() {
        return Ok(expr);
    }
    let mut map: FxHashMap<SymbolId, ExprId> = FxHashMap::default();
    for (name, rhs_src) in definitions {
        let parsed = parse(rhs_src, &ParseConfig::default());
        if parsed.ast.has_errors() {
            continue;
        }
        if let Ok(rhs_id) = lower(&parsed.ast, arena, syms, &eval_ctx) {
            let sym = syms.intern(name);
            map.insert(sym, rhs_id);
        }
    }
    if map.is_empty() {
        return Ok(expr);
    }
    // Bounded acyclic substitution expansion (max 8 passes prevents cyclic loops like `a = a + 1`).
    for _ in 0..8 {
        let next = substitute_symbols(arena, expr, &map).map_err(map_interrupted)?;
        if next == expr {
            break;
        }
        expr = next;
    }
    Ok(expr)
}

fn apply_assumption_line(syms: &mut SymbolTable, raw: &str) {
    let s = raw.trim();
    if let Some((lhs, rhs)) = s.split_once(">=") {
        if rhs.trim() == "0" {
            let id = syms.intern(lhs.trim());
            syms.assume(id, Assumptions::NONNEGATIVE);
        }
    } else if let Some((lhs, rhs)) = s.split_once("!=") {
        if rhs.trim() == "0" {
            let id = syms.intern(lhs.trim());
            syms.assume(id, Assumptions::NONZERO);
        }
    } else if let Some((lhs, rhs)) = s.split_once('>') {
        if rhs.trim() == "0" {
            let id = syms.intern(lhs.trim());
            syms.assume(id, Assumptions::POSITIVE);
        }
    } else if let Some((lhs, rhs)) = s.split_once(':') {
        let id = syms.intern(lhs.trim());
        match rhs.trim().to_ascii_lowercase().as_str() {
            "real" | "r" => syms.assume(id, Assumptions::REAL),
            "int" | "integer" | "z" => syms.assume(id, Assumptions::INTEGER),
            "positive" | "pos" => syms.assume(id, Assumptions::POSITIVE),
            "nonnegative" => syms.assume(id, Assumptions::NONNEGATIVE),
            "nonzero" => syms.assume(id, Assumptions::NONZERO),
            _ => {}
        }
    }
}

fn is_exact_zero(arena: &Arena, id: ExprId) -> bool {
    matches!(arena.get(id), Node::Integer(i) if i.is_zero())
}

fn collect_free_symbols(arena: &Arena, root: ExprId) -> Vec<SymbolId> {
    let mut visited: FxHashSet<ExprId> = FxHashSet::default();
    let mut syms: FxHashSet<SymbolId> = FxHashSet::default();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        if !visited.insert(id) {
            continue;
        }
        match arena.get(id) {
            Node::Symbol(s) => {
                syms.insert(*s);
            }
            Node::Integer(_) | Node::Rational(_) | Node::Constant(_) | Node::Str(_) => {}
            Node::Add(xs) | Node::Mul(xs) => stack.extend_from_slice(xs),
            Node::Matrix { entries, .. } => stack.extend_from_slice(entries),
            Node::Pow(a, b) | Node::Rel(_, a, b) => {
                stack.push(*a);
                stack.push(*b);
            }
            Node::Apply(func, args) => {
                if let Func::User(s) = func {
                    syms.insert(*s);
                }
                stack.extend_from_slice(args);
            }
        }
    }
    syms.into_iter().collect()
}

fn contains_undefined(arena: &Arena, root: ExprId) -> bool {
    let mut visited: FxHashSet<ExprId> = FxHashSet::default();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        if !visited.insert(id) {
            continue;
        }
        match arena.get(id) {
            Node::Constant(Constant::Undefined) => return true,
            Node::Integer(_)
            | Node::Rational(_)
            | Node::Symbol(_)
            | Node::Constant(_)
            | Node::Str(_) => {}
            Node::Add(xs) | Node::Mul(xs) | Node::Apply(_, xs) => stack.extend_from_slice(xs),
            Node::Matrix { entries, .. } => stack.extend_from_slice(entries),
            Node::Pow(a, b) | Node::Rel(_, a, b) => {
                stack.push(*a);
                stack.push(*b);
            }
        }
    }
    false
}

fn contains_huge_power(arena: &Arena, root: ExprId) -> bool {
    let mut visited: FxHashSet<ExprId> = FxHashSet::default();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        if !visited.insert(id) {
            continue;
        }
        if detect_huge_power(arena, id).is_some() {
            return true;
        }
        match arena.get(id) {
            Node::Integer(_)
            | Node::Rational(_)
            | Node::Symbol(_)
            | Node::Constant(_)
            | Node::Str(_) => {}
            Node::Add(xs) | Node::Mul(xs) | Node::Apply(_, xs) => stack.extend_from_slice(xs),
            Node::Matrix { entries, .. } => stack.extend_from_slice(entries),
            Node::Pow(a, b) | Node::Rel(_, a, b) => {
                stack.push(*a);
                stack.push(*b);
            }
        }
    }
    false
}

fn map_linalg_error(err: LinalgError) -> ErrorDto {
    match err {
        LinalgError::Interrupted(i) => map_interrupted(i),
        other => ErrorDto {
            kind: ErrorKind::Domain,
            message: other.to_string(),
            span: None,
        },
    }
}

#[allow(clippy::needless_pass_by_value)]
fn map_unit_error(err: UnitError) -> ErrorDto {
    ErrorDto {
        kind: ErrorKind::Domain,
        message: err.to_string(),
        span: None,
    }
}

fn eval_unit_convert_calls(
    arena: &mut Arena,
    syms: &SymbolTable,
    expr: ExprId,
    cancel: &CancelToken,
) -> Result<ExprId, UnitError> {
    if cancel.is_cancelled() {
        return Err(UnitError::Parse {
            expr: "convert".to_owned(),
            reason: "cancelled",
        });
    }
    match arena.get(expr).clone() {
        Node::Integer(_)
        | Node::Rational(_)
        | Node::Symbol(_)
        | Node::Constant(_)
        | Node::Str(_) => Ok(expr),
        Node::Add(xs) => {
            let mut changed = false;
            let mut next = Vec::with_capacity(xs.len());
            for &c in &xs {
                let nc = eval_unit_convert_calls(arena, syms, c, cancel)?;
                if nc != c {
                    changed = true;
                }
                next.push(nc);
            }
            if changed {
                arena.add(next).map_err(|_| UnitError::ExponentOverflow)
            } else {
                Ok(expr)
            }
        }
        Node::Mul(xs) => {
            let mut changed = false;
            let mut next = Vec::with_capacity(xs.len());
            for &c in &xs {
                let nc = eval_unit_convert_calls(arena, syms, c, cancel)?;
                if nc != c {
                    changed = true;
                }
                next.push(nc);
            }
            if changed {
                arena.mul(next).map_err(|_| UnitError::ExponentOverflow)
            } else {
                Ok(expr)
            }
        }
        Node::Pow(b, e) => {
            let nb = eval_unit_convert_calls(arena, syms, b, cancel)?;
            let ne = eval_unit_convert_calls(arena, syms, e, cancel)?;
            if nb != b || ne != e {
                arena.pow(nb, ne).map_err(|_| UnitError::ExponentOverflow)
            } else {
                Ok(expr)
            }
        }
        Node::Rel(op, l, r) => {
            let nl = eval_unit_convert_calls(arena, syms, l, cancel)?;
            let nr = eval_unit_convert_calls(arena, syms, r, cancel)?;
            if nl != l || nr != r {
                arena
                    .rel(op, nl, nr)
                    .map_err(|_| UnitError::ExponentOverflow)
            } else {
                Ok(expr)
            }
        }
        Node::Matrix {
            rows,
            cols,
            entries,
        } => {
            let mut changed = false;
            let mut next = Vec::with_capacity(entries.len());
            for &e in &entries {
                let ne = eval_unit_convert_calls(arena, syms, e, cancel)?;
                if ne != e {
                    changed = true;
                }
                next.push(ne);
            }
            if changed {
                arena
                    .matrix(rows, cols, next)
                    .map_err(|_| UnitError::ExponentOverflow)
            } else {
                Ok(expr)
            }
        }
        Node::Apply(Func::Builtin(BuiltinFn::UnitConvert), args) if args.len() == 3 => {
            let val_id = eval_unit_convert_calls(arena, syms, args[0], cancel)?;
            let from_u = match arena.get(args[1]) {
                Node::Str(s) => s.to_string(),
                _ => format_expr_code(arena, syms, args[1]),
            };
            let to_u = match arena.get(args[2]) {
                Node::Str(s) => s.to_string(),
                _ => format_expr_code(arena, syms, args[2]),
            };
            // Extract exact rational value (handling `k * pi` cleanly for `convert(pi, "rad", "deg")`!).
            let (rat_val, extra_pi_pow) =
                extract_unit_numeric(arena, val_id).ok_or_else(|| UnitError::Parse {
                    expr: "value".to_owned(),
                    reason: "convert value must be an exact numeric expression",
                })?;
            let converted = convert_rational(&rat_val, &from_u, &to_u)?;
            let total_pi_pow = converted
                .pi_pow
                .checked_add(extra_pi_pow)
                .ok_or(UnitError::ExponentOverflow)?;
            let coeff_id = arena
                .rat(converted.coeff)
                .map_err(|_| UnitError::ExponentOverflow)?;
            if total_pi_pow == 0 {
                Ok(coeff_id)
            } else {
                let pi = arena
                    .constant(Constant::Pi)
                    .map_err(|_| UnitError::ExponentOverflow)?;
                let pi_factor = if total_pi_pow == 1 {
                    pi
                } else {
                    let p_exp = arena
                        .int(i64::from(total_pi_pow))
                        .map_err(|_| UnitError::ExponentOverflow)?;
                    arena
                        .pow(pi, p_exp)
                        .map_err(|_| UnitError::ExponentOverflow)?
                };
                arena
                    .mul(vec![coeff_id, pi_factor])
                    .map_err(|_| UnitError::ExponentOverflow)
            }
        }
        Node::Apply(f, args) => {
            let mut changed = false;
            let mut next = Vec::with_capacity(args.len());
            for &a in &args {
                let na = eval_unit_convert_calls(arena, syms, a, cancel)?;
                if na != a {
                    changed = true;
                }
                next.push(na);
            }
            if changed {
                arena
                    .intern(Node::Apply(f, next.into_boxed_slice()))
                    .map_err(|_| UnitError::ExponentOverflow)
            } else {
                Ok(expr)
            }
        }
    }
}

fn extract_unit_numeric(arena: &Arena, id: ExprId) -> Option<(Rational, i8)> {
    match arena.get(id) {
        Node::Integer(i) => Some((Rational::from_integer(i.clone()), 0)),
        Node::Rational(r) => Some((r.clone(), 0)),
        Node::Constant(Constant::Pi) => Some((Rational::one(), 1)),
        Node::Mul(xs) => {
            let mut coeff = Rational::one();
            let mut pi_pow: i8 = 0;
            for &c in xs {
                let (r, p) = extract_unit_numeric(arena, c)?;
                coeff = coeff * r;
                pi_pow = pi_pow.checked_add(p)?;
            }
            Some((coeff, pi_pow))
        }
        Node::Pow(b, e) if matches!(arena.get(*b), Node::Constant(Constant::Pi)) => {
            if let Node::Integer(k) = arena.get(*e)
                && let Some(kv) = k.to_i64()
                && let Ok(p) = i8::try_from(kv)
            {
                return Some((Rational::one(), p));
            }
            None
        }
        _ => None,
    }
}

fn eval_sprint12_calls(rcx: &mut RewriteCtx<'_>, expr: ExprId) -> Result<ExprId, ErrorDto> {
    let e1 = eval_flint_and_mc_calls(rcx, expr)?;
    let e2 = eval_numeric_calls(rcx, e1).map_err(map_numeric_error)?;
    let e3 = eval_scene_calls(rcx, e2).map_err(map_scene_error)?;
    let e4 = eval_stats_calls(rcx, e3).map_err(map_stats_error)?;
    let e5 =
        eval_structure_calls(rcx.arena, rcx.syms, e4, rcx.cancel).map_err(map_structure_error)?;
    let e6 =
        eval_proof_calls(rcx.arena, rcx.syms, e5, *rcx.ctx, rcx.cancel).map_err(map_proof_error)?;
    let e7 = eval_geom_calls(rcx.arena, rcx.syms, e6, rcx.cancel).map_err(map_geom_error)?;
    eval_lean_calls(rcx.arena, rcx.syms, e7, rcx.cancel).map_err(map_lean_error)
}

fn eval_flint_and_mc_calls(rcx: &mut RewriteCtx<'_>, expr: ExprId) -> Result<ExprId, ErrorDto> {
    if rcx.cancel.is_cancelled() {
        return Err(map_interrupted(Interrupted::Cancelled));
    }
    match rcx.arena.get(expr).clone() {
        Node::Add(xs) => {
            let mut out = Vec::with_capacity(xs.len());
            for x in xs.iter().copied() {
                out.push(eval_flint_and_mc_calls(rcx, x)?);
            }
            rcx.arena.add(out).map_err(map_interrupted)
        }
        Node::Mul(xs) => {
            let mut out = Vec::with_capacity(xs.len());
            for x in xs.iter().copied() {
                out.push(eval_flint_and_mc_calls(rcx, x)?);
            }
            rcx.arena.mul(out).map_err(map_interrupted)
        }
        Node::Pow(b, e) => {
            let nb = eval_flint_and_mc_calls(rcx, b)?;
            let ne = eval_flint_and_mc_calls(rcx, e)?;
            rcx.arena.pow(nb, ne).map_err(map_interrupted)
        }
        Node::Apply(Func::Builtin(BuiltinFn::FlintStatus), args) if args.is_empty() => {
            let st = flint_status();
            rcx.arena
                .str_lit(st.summary_line())
                .map_err(map_interrupted)
        }
        Node::Apply(Func::Builtin(BuiltinFn::McIntegrate), args)
            if (4..=6).contains(&args.len()) =>
        {
            let Node::Symbol(var_sym) = *rcx.arena.get(args[1]) else {
                return Err(ErrorDto {
                    kind: ErrorKind::Domain,
                    message: "mc_integrate second argument must be a variable symbol".to_owned(),
                    span: None,
                });
            };
            let prog = Program::compile(rcx.arena, rcx.syms, args[0], &[var_sym]).map_err(|e| {
                ErrorDto {
                    kind: ErrorKind::Domain,
                    message: format!("mc_integrate failed compiling integrand: {e}"),
                    span: None,
                }
            })?;
            let a = expr_const_f64(rcx.arena, args[2])?;
            let b = expr_const_f64(rcx.arena, args[3])?;
            let samples = if args.len() >= 5 {
                expr_const_f64(rcx.arena, args[4])?.max(16.0) as usize
            } else {
                50_000
            };
            let seed = if args.len() >= 6 {
                expr_const_f64(rcx.arena, args[5])?.max(0.0) as u64
            } else {
                42
            };
            let res = monte_carlo_integrate(&[(a, b)], samples, seed, |pt| {
                let mut out = [0.0_f64; 1];
                prog.eval_batch_1d(&[pt[0]], &mut out);
                out[0]
            })
            .map_err(|e| ErrorDto {
                kind: ErrorKind::Domain,
                message: e.to_string(),
                span: None,
            })?;
            let est_r = Rational::from_decimal_str(&format!("{:.8}", res.estimate))
                .unwrap_or_else(|_| Rational::zero());
            let err_r = Rational::from_decimal_str(&format!("{:.8}", res.std_error))
                .unwrap_or_else(|_| Rational::zero());
            let est_id = rcx.arena.rat(est_r).map_err(map_interrupted)?;
            let err_id = rcx.arena.rat(err_r).map_err(map_interrupted)?;
            rcx.arena
                .apply_builtin(BuiltinFn::List, vec![est_id, err_id])
                .map_err(map_interrupted)
        }
        _ => Ok(expr),
    }
}

fn expr_const_f64(arena: &Arena, id: ExprId) -> Result<f64, ErrorDto> {
    match arena.get(id) {
        Node::Integer(i) => Ok(Rational::from_integer(i.clone()).to_f64_lossy()),
        Node::Rational(r) => Ok(r.to_f64_lossy()),
        _ => {
            let env: FxHashMap<SymbolId, Ball> = FxHashMap::default();
            let b = eval_ball_in_domain(arena, id, &env, Precision::clamped(96), DomainMode::Real)
                .ok_or_else(|| ErrorDto {
                    kind: ErrorKind::Domain,
                    message: "expected numeric bound".to_owned(),
                    span: None,
                })?;
            let d = b.to_decimal(17).ok_or_else(|| ErrorDto {
                kind: ErrorKind::Domain,
                message: "non-finite numeric bound".to_owned(),
                span: None,
            })?;
            d.to_canonical_string()
                .parse::<f64>()
                .map_err(|_| ErrorDto {
                    kind: ErrorKind::Domain,
                    message: "invalid numeric bound".to_owned(),
                    span: None,
                })
        }
    }
}

#[allow(clippy::needless_pass_by_value)]
fn map_numeric_error(e: NumericError) -> ErrorDto {
    ErrorDto {
        kind: match e {
            NumericError::Cancelled => ErrorKind::Cancelled,
            _ => ErrorKind::Domain,
        },
        message: e.to_string(),
        span: None,
    }
}

#[allow(clippy::needless_pass_by_value)]
fn map_scene_error(e: SceneError) -> ErrorDto {
    ErrorDto {
        kind: match e {
            SceneError::Cancelled => ErrorKind::Cancelled,
            SceneError::Domain(_) => ErrorKind::Domain,
        },
        message: e.to_string(),
        span: None,
    }
}

fn map_stats_error(e: StatsError) -> ErrorDto {
    match e {
        StatsError::Interrupted(i) => map_interrupted(i),
        StatsError::Domain(msg) => ErrorDto {
            kind: ErrorKind::Domain,
            message: msg,
            span: None,
        },
    }
}

fn map_structure_error(e: StructureError) -> ErrorDto {
    match e {
        StructureError::Interrupted(i) => map_interrupted(i),
        other => ErrorDto {
            kind: ErrorKind::Domain,
            message: other.to_string(),
            span: None,
        },
    }
}

fn map_proof_error(e: ProofError) -> ErrorDto {
    match e {
        ProofError::Interrupted(i) => map_interrupted(i),
        ProofError::InvalidArg(msg) => ErrorDto {
            kind: ErrorKind::Domain,
            message: msg,
            span: None,
        },
    }
}

fn map_geom_error(e: GeomError) -> ErrorDto {
    match e {
        GeomError::Interrupted(i) => map_interrupted(i),
        other => ErrorDto {
            kind: ErrorKind::Domain,
            message: other.to_string(),
            span: None,
        },
    }
}

fn map_lean_error(e: LeanError) -> ErrorDto {
    match e {
        LeanError::Interrupted(i) => map_interrupted(i),
        LeanError::Unavailable(msg) => ErrorDto {
            kind: ErrorKind::BackendUnavailable,
            message: msg,
            span: None,
        },
        other => ErrorDto {
            kind: ErrorKind::Domain,
            message: other.to_string(),
            span: None,
        },
    }
}

fn to_eval_ctx(opts: &EvalOpts) -> EvalContext {
    EvalContext {
        angle: match opts.angle {
            AngleDto::Rad => AngleMode::Radian,
            AngleDto::Deg => AngleMode::Degree,
        },
        domain: match opts.domain {
            DomainDto::Real => DomainMode::Real,
            DomainDto::Complex => DomainMode::Complex,
        },
        digits: opts.digits,
    }
}

fn to_simplify_goal(goal: GoalDto) -> SimplifyGoal {
    match goal {
        GoalDto::Auto => SimplifyGoal::Auto,
        GoalDto::Expand => SimplifyGoal::Expand,
        GoalDto::Radicals => SimplifyGoal::Radicals,
    }
}

fn convert_diagnostics(diags: &[mathrix_syntax::Diagnostic]) -> Vec<DiagnosticDto> {
    diags
        .iter()
        .map(|d| DiagnosticDto {
            code: d.code.to_owned(),
            message: d.message.clone(),
            span: Some(SpanDto {
                start: d.span.start,
                end: d.span.end,
            }),
        })
        .collect()
}

fn first_syntax_error(diags: &[mathrix_syntax::Diagnostic]) -> ErrorDto {
    if let Some(d) = diags
        .iter()
        .find(|d| d.severity == DiagnosticSeverity::Error)
        .or_else(|| diags.first())
    {
        ErrorDto {
            kind: ErrorKind::Syntax,
            message: d.message.clone(),
            span: Some(SpanDto {
                start: d.span.start,
                end: d.span.end,
            }),
        }
    } else {
        ErrorDto {
            kind: ErrorKind::Syntax,
            message: "syntax error in input expression".to_owned(),
            span: None,
        }
    }
}

fn map_lower_error(err: LowerError) -> ErrorDto {
    match err {
        LowerError::SyntaxError(msg) => ErrorDto {
            kind: ErrorKind::Syntax,
            message: format!("syntax error near `{msg}`"),
            span: None,
        },
        LowerError::Numeric(e) => ErrorDto {
            kind: ErrorKind::Syntax,
            message: e.to_string(),
            span: None,
        },
        LowerError::InvalidCall { name, reason } => ErrorDto {
            kind: ErrorKind::Domain,
            message: format!("invalid call `{name}`: {reason}"),
            span: None,
        },
        LowerError::Interrupted(i) => map_interrupted(i),
    }
}

fn is_domain_interval_or_pole_assumption(arena: &Arena, assumption: &Assume) -> bool {
    match assumption {
        Assume::Positive(_) | Assume::NonNegative(_) => true,
        Assume::NonZero(id) => matches!(
            arena.get(*id),
            Node::Apply(Func::Builtin(BuiltinFn::Cos), _)
        ),
    }
}

fn expr_contains_tan(arena: &Arena, root: ExprId) -> bool {
    let mut visited: FxHashSet<ExprId> = FxHashSet::default();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        if !visited.insert(id) {
            continue;
        }
        match arena.get(id) {
            Node::Apply(Func::Builtin(BuiltinFn::Tan), _) => return true,
            Node::Add(xs) | Node::Mul(xs) | Node::Apply(_, xs) => stack.extend_from_slice(xs),
            Node::Pow(a, b) | Node::Rel(_, a, b) => {
                stack.push(*a);
                stack.push(*b);
            }
            Node::Integer(_)
            | Node::Rational(_)
            | Node::Symbol(_)
            | Node::Constant(_)
            | Node::Str(_) => {}
            Node::Matrix { entries, .. } => stack.extend_from_slice(entries),
        }
    }
    false
}

/// Checks whether `lhs` and `rhs` have provably asymmetric real domains (e.g. `0*ln(x) == 0`,
/// `ln(x) - ln(x) == 0`, `x^(1/4) - x^(1/4) == 0`, or `tan(x) - tan(x) == 0`), while preserving
/// symmetric-domain identities like `diff(x*ln(x) - x, x) == ln(x)`.
fn has_asymmetric_real_domain(
    arena: &Arena,
    syms: &SymbolTable,
    lhs: ExprId,
    rhs: ExprId,
    assumptions: &[Assume],
) -> bool {
    const DOMAIN_PROBES: &[(i64, i64)] = &[
        (-3, 1),
        (-1, 2),
        (0, 1),
        (-7, 4),
        (1, 2),
        (2, 1),
        (5, 3),
        (-17, 9),
    ];

    // Periodic trig pole asymmetry (e.g. `tan(x) - tan(x) == 0` vs `tan(x) == tan(x)`).
    let has_cos_pole = assumptions.iter().any(|a| {
        matches!(a, Assume::NonZero(id) if matches!(arena.get(*id), Node::Apply(Func::Builtin(BuiltinFn::Cos), _)))
    });
    if has_cos_pole && expr_contains_tan(arena, lhs) != expr_contains_tan(arena, rhs) {
        return true;
    }

    let mut free = collect_free_symbols(arena, lhs);
    for s in collect_free_symbols(arena, rhs) {
        if !free.contains(&s) {
            free.push(s);
        }
    }
    free.sort_by(|&a, &b| syms.name(a).cmp(syms.name(b)));

    let prec = Precision::clamped(128);

    if free.is_empty() {
        let empty = FxHashMap::default();
        let l = eval_ball_in_domain(arena, lhs, &empty, prec, DomainMode::Real);
        let r = eval_ball_in_domain(arena, rhs, &empty, prec, DomainMode::Real);
        return l.is_some() != r.is_some();
    }

    for (pt_idx, &(base_n, base_d)) in DOMAIN_PROBES.iter().enumerate() {
        let mut env: FxHashMap<SymbolId, Ball> = FxHashMap::default();
        for (var_idx, &sym) in free.iter().enumerate() {
            let (mut num, den) = if var_idx == 0 {
                (base_n, base_d)
            } else {
                DOMAIN_PROBES[(pt_idx + var_idx * 3) % DOMAIN_PROBES.len()]
            };
            let assume = syms.assumptions(sym);
            if assume.is_positive() {
                num = if num == 0 { 1 } else { num.abs() };
            } else if assume.is_nonnegative() {
                num = num.abs();
            } else if assume.is_nonzero() && num == 0 {
                num = -1;
            }
            let q = if assume.is_integer() {
                Rational::from(num)
            } else {
                Rational::from_i64_pair(num, den).expect("probe denominator is non-zero")
            };
            env.insert(sym, Ball::from_rational(&q, prec));
        }
        let l = eval_ball_in_domain(arena, lhs, &env, prec, DomainMode::Real);
        let r = eval_ball_in_domain(arena, rhs, &env, prec, DomainMode::Real);
        if l.is_some() != r.is_some() {
            return true;
        }
    }
    false
}

#[allow(clippy::needless_pass_by_value)]
fn map_ode_error(err: OdeError) -> ErrorDto {
    let kind = match err {
        OdeError::Cancelled => ErrorKind::Cancelled,
        OdeError::MaxStepsExceeded(_) => ErrorKind::Timeout,
        OdeError::InvalidArgs(_)
        | OdeError::Unsupported(_)
        | OdeError::StepSizeUnderflow(_)
        | OdeError::NonFiniteDerivative(_)
        | OdeError::Arena(_) => ErrorKind::Domain,
    };
    ErrorDto {
        kind,
        message: err.to_string(),
        span: None,
    }
}

#[allow(clippy::needless_pass_by_value)]
fn map_interrupted(err: Interrupted) -> ErrorDto {
    let kind = match err {
        Interrupted::Cancelled => ErrorKind::Cancelled,
        Interrupted::Timeout | Interrupted::BudgetExceeded => ErrorKind::Timeout,
        Interrupted::MemoryLimit => ErrorKind::MemoryLimit,
    };
    ErrorDto {
        kind,
        message: err.to_string(),
        span: None,
    }
}
