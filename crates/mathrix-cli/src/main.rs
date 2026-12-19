#![forbid(unsafe_code)]

//! `mathrix` multi-call CLI binary (`eval`, `verify`, and hidden `worker --stdio`).
//!
//! Architecture invariants (ADR-0006, ADR-0010, Sprint 1 Contract v1.1 §8.2):
//! - `#[global_allocator]` is attached **only** in binary crates, delegating to
//!   [`mathrix_worker::os::alloc::CountingAlloc`]. Its memory ceiling stays dormant
//!   (`usize::MAX`) in CLI mode and is activated strictly inside `mathrix worker`.
//! - `mathrix eval` and `mathrix verify` **never** execute CAS computations in-process;
//!   they always spawn `current_exe() worker --stdio` so CLI, GUI, and MCP share identical
//!   cancellation and OOM isolation guarantees.
//! - Deterministic exit codes `0..=4` follow `docs/architecture/04-external-ai-mcp-ipc.md`.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use clap::{Args, Parser, Subcommand, ValueEnum};
use mathrix_export::{
    ExportFormat, export_expression_bytes, export_worksheet_bytes, import_mathrixz,
};
use mathrix_mcp::{LiveClientConfig, McpConfig, serve_stdio};
use mathrix_proto::{
    AngleDto, DomainDto, EXIT_RUNTIME_LIMIT, EXIT_SYNTAX_OR_DOMAIN, ErrorDto, ErrorKind, EvalOpts,
    ExternalEnvelope, GoalDto, LangDto, Request, RequestBody, SolutionSetKindDto, StepLevelDto,
    VerdictDto, WorksheetDoc, ZeroEquivDto,
};
use mathrix_worker::{Limits, WorkerHandle, WorkerKind};

#[global_allocator]
static GLOBAL_ALLOC: mathrix_worker::os::alloc::CountingAlloc =
    mathrix_worker::os::alloc::CountingAlloc;

/// MathRix — Local, deterministic, zero-embedded-AI mathematical workstation.
#[derive(Debug, Parser)]
#[command(name = "mathrix", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

/// Validates a positional CLI expression argument while permitting leading unary minus
/// (such as `"-2^2"`, `"-x^2"`, `"-(x+1)"`).
///
/// Rejects unknown double-dash options (`"--bogus"`) and help/version flags (`"-h"`, `"-V"`)
/// so typos in CLI flags fail loudly instead of being misread as math expressions.
fn parse_cli_expr(raw: &str) -> Result<String, String> {
    if raw.starts_with("--") || raw == "-h" || raw == "-V" {
        return Err(format!(
            "unexpected flag `{raw}` (pass `--` before expressions starting with `--`)"
        ));
    }
    Ok(raw.to_owned())
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Evaluate an expression to exact form, guaranteed decimal digits, and optional steps.
    Eval {
        /// Mathematical expression in canonical MathRix syntax (always `.` decimal mark).
        #[arg(allow_hyphen_values = true, value_parser = parse_cli_expr)]
        expr: String,
        #[command(flatten)]
        common: CommonArgs,
    },
    /// Solve an algebraic, rational, radical, or absolute-value equation symbolically.
    Solve {
        /// Equation (e.g. `"x^2 - 4*x + 2 = 0"`) or bare expression treated as `= 0`.
        #[arg(allow_hyphen_values = true, value_parser = parse_cli_expr)]
        equation: String,
        /// Target variable to solve for (default: `x`).
        #[arg(long, default_value = "x")]
        var: String,
        #[command(flatten)]
        common: CommonArgs,
    },
    /// Verify equivalence of two expressions (`verify <lhs> <rhs>` or `verify "<lhs> == <rhs>"`).
    Verify {
        /// Left-hand side expression, or a single `"lhs == rhs"` claim.
        #[arg(allow_hyphen_values = true, value_parser = parse_cli_expr)]
        lhs: String,
        /// Optional right-hand side expression (omit when passing `"lhs == rhs"`).
        #[arg(allow_hyphen_values = true, value_parser = parse_cli_expr)]
        rhs: Option<String>,
        #[command(flatten)]
        common: CommonArgs,
    },
    /// Export an expression or `.mathrix` / `.mathrixz` worksheet to LaTeX, Typst, Markdown, HTML+MathML, SVG, PNG, PDF, OBJ, STL, CSV, JSON, or Mathrixz.
    Export {
        /// Mathematical expression or path to a `.mathrix` / `.mathrixz` worksheet file.
        #[arg(allow_hyphen_values = true, value_parser = parse_cli_expr)]
        input: String,
        /// Output format (`latex`, `typst`, `markdown`, `html`, `svg`, `png`, `pdf`, `obj`, `stl`, `csv`, `json`, `mathrixz`).
        #[arg(long, value_enum, default_value_t = ExportFormatArg::Latex)]
        format: ExportFormatArg,
        /// Optional output file path (writes to stdout when omitted).
        #[arg(long, short = 'o')]
        out: Option<PathBuf>,
    },
    /// Run the JSON-RPC 2.0 MCP stdio server for external AI agents (`04-external-ai-mcp-ipc.md`).
    Mcp {
        /// Optional local Live GPUI IPC endpoint (`\\.\pipe\...` or Unix socket path; falls back to `MATHRIX_LIVE_PIPE`).
        #[arg(long)]
        live_pipe: Option<String>,
        /// Optional 256-bit Live GPUI IPC session token (falls back to `MATHRIX_LIVE_TOKEN`).
        #[arg(long)]
        live_token: Option<String>,
        /// Per-job hard timeout in seconds (default 15, capped at 120).
        #[arg(long, default_value_t = 15)]
        timeout: u64,
        /// Worker memory ceiling in `MiB` (default 2048).
        #[arg(long, alias = "mem-limit-mb", default_value_t = 2048)]
        mem: u64,
    },
    /// Inspect optional FLINT 3 dynamic bridge availability and pure-Rust fallback status.
    FlintStatus {
        /// Output structured JSON status payload.
        #[arg(long)]
        json: bool,
    },
    /// Internal isolated MXP1 worker subprocess (invoked automatically by GUI/CLI/MCP).
    #[command(hide = true)]
    Worker {
        /// Communicate via MXP1 binary frames over stdin/stdout.
        #[arg(long)]
        stdio: bool,
        /// Memory ceiling in `MiB` enforced by `CountingAlloc` inside this worker.
        #[arg(long, alias = "mem-limit-mb", default_value_t = 2048)]
        mem: u64,
    },
}

#[derive(Debug, Args)]
struct CommonArgs {
    /// Emit versioned JSON (`schema_version = "1.0"`).
    #[arg(long)]
    json: bool,

    /// Significant decimal digits for guaranteed ball evaluation.
    #[arg(long, default_value_t = 20)]
    digits: u32,

    /// Step-by-step explanation verbosity.
    #[arg(long, value_enum, default_value_t = StepArg::None)]
    steps: StepArg,

    /// Angle unit (`rad` is the external API default per ADR-0008).
    #[arg(long, value_enum, default_value_t = AngleArg::Rad)]
    angle: AngleArg,

    /// Mathematical domain (`real` default).
    #[arg(long, value_enum, default_value_t = DomainArg::Real)]
    domain: DomainArg,

    /// Language for step explanations (`en` default).
    #[arg(long, value_enum, default_value_t = LangArg::En)]
    lang: LangArg,

    /// Simplification goal for `eval`.
    #[arg(long, value_enum, default_value_t = GoalArg::Auto)]
    goal: GoalArg,

    /// Hard timeout in seconds (default 15, capped at 120).
    #[arg(long, default_value_t = 15)]
    timeout: u64,

    /// Fine-grained timeout in milliseconds (overrides `--timeout` when set; capped at 120000).
    #[arg(long)]
    timeout_ms: Option<u64>,

    /// Worker memory cap in `MiB` (default 2048).
    #[arg(long, alias = "mem-limit-mb", default_value_t = 2048)]
    mem: u64,
}

#[derive(Copy, Clone, Debug, ValueEnum)]
enum ExportFormatArg {
    Latex,
    Typst,
    Markdown,
    Html,
    Svg,
    Png,
    Pdf,
    Obj,
    Stl,
    Csv,
    Json,
    Mathrixz,
}

impl From<ExportFormatArg> for ExportFormat {
    fn from(v: ExportFormatArg) -> Self {
        match v {
            ExportFormatArg::Latex => Self::Latex,
            ExportFormatArg::Typst => Self::Typst,
            ExportFormatArg::Markdown => Self::Markdown,
            ExportFormatArg::Html => Self::HtmlMathMl,
            ExportFormatArg::Svg => Self::Svg,
            ExportFormatArg::Png => Self::Png,
            ExportFormatArg::Pdf => Self::Pdf,
            ExportFormatArg::Obj => Self::Obj,
            ExportFormatArg::Stl => Self::Stl,
            ExportFormatArg::Csv => Self::Csv,
            ExportFormatArg::Json => Self::Json,
            ExportFormatArg::Mathrixz => Self::Mathrixz,
        }
    }
}

#[derive(Copy, Clone, Debug, ValueEnum)]
enum StepArg {
    None,
    Student,
    Standard,
    Engineer,
}

impl From<StepArg> for StepLevelDto {
    fn from(v: StepArg) -> Self {
        match v {
            StepArg::None => Self::None,
            StepArg::Student => Self::Student,
            StepArg::Standard => Self::Standard,
            StepArg::Engineer => Self::Engineer,
        }
    }
}

#[derive(Copy, Clone, Debug, ValueEnum)]
enum AngleArg {
    Rad,
    Deg,
}

impl From<AngleArg> for AngleDto {
    fn from(v: AngleArg) -> Self {
        match v {
            AngleArg::Rad => Self::Rad,
            AngleArg::Deg => Self::Deg,
        }
    }
}

#[derive(Copy, Clone, Debug, ValueEnum)]
enum DomainArg {
    Real,
    Complex,
}

impl From<DomainArg> for DomainDto {
    fn from(v: DomainArg) -> Self {
        match v {
            DomainArg::Real => Self::Real,
            DomainArg::Complex => Self::Complex,
        }
    }
}

#[derive(Copy, Clone, Debug, ValueEnum)]
enum LangArg {
    En,
    Tr,
}

impl From<LangArg> for LangDto {
    fn from(v: LangArg) -> Self {
        match v {
            LangArg::En => Self::En,
            LangArg::Tr => Self::Tr,
        }
    }
}

#[derive(Copy, Clone, Debug, ValueEnum)]
enum GoalArg {
    Auto,
    Expand,
    Radicals,
}

impl From<GoalArg> for GoalDto {
    fn from(v: GoalArg) -> Self {
        match v {
            GoalArg::Auto => Self::Auto,
            GoalArg::Expand => Self::Expand,
            GoalArg::Radicals => Self::Radicals,
        }
    }
}

impl CommonArgs {
    fn to_eval_opts(&self) -> EvalOpts {
        EvalOpts {
            digits: self.digits.clamp(1, 10_000),
            steps: self.steps.into(),
            angle: self.angle.into(),
            domain: self.domain.into(),
            lang: self.lang.into(),
            goal: self.goal.into(),
        }
    }

    fn to_limits(&self) -> Limits {
        let timeout = if let Some(ms) = self.timeout_ms {
            Duration::from_millis(ms.clamp(10, 120_000))
        } else {
            Duration::from_secs(self.timeout.clamp(1, 120))
        };
        Limits {
            mem_mib: self.mem,
            timeout,
        }
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let code = match cli.command {
        Commands::Worker { stdio, mem } => {
            if !stdio {
                eprintln!("error: `mathrix worker` requires `--stdio`");
                return ExitCode::from(EXIT_SYNTAX_OR_DOMAIN as u8);
            }
            if mem > 0 {
                let limit_bytes =
                    usize::try_from(mem.saturating_mul(1024 * 1024)).unwrap_or(usize::MAX);
                mathrix_worker::os::alloc::enable_worker_memory_limit(limit_bytes);
            }
            match mathrix_worker::run_stdio_worker() {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("worker error: {e}");
                    EXIT_RUNTIME_LIMIT
                }
            }
        }
        Commands::Eval { expr, common } => run_eval(expr, &common),
        Commands::Solve {
            equation,
            var,
            common,
        } => run_solve(equation, var, &common),
        Commands::Verify { lhs, rhs, common } => run_verify(lhs, rhs, &common),
        Commands::Export { input, format, out } => {
            run_export(&input, format.into(), out.as_deref())
        }
        Commands::Mcp {
            live_pipe,
            live_token,
            timeout,
            mem,
        } => run_mcp(live_pipe, live_token, timeout, mem),
        Commands::FlintStatus { json } => run_flint_status(json),
    };
    ExitCode::from(code as u8)
}

fn run_flint_status(json: bool) -> i32 {
    let st = mathrix_eval::flint_status();
    if json {
        match serde_json::to_string_pretty(&st) {
            Ok(s) => println!("{s}"),
            Err(e) => {
                eprintln!("json serialization error: {e}");
                return EXIT_RUNTIME_LIMIT;
            }
        }
    } else {
        println!("{}", st.summary_line());
    }
    0
}

fn run_eval(expr: String, common: &CommonArgs) -> i32 {
    let opts = common.to_eval_opts();
    let body = RequestBody::Eval {
        input: expr,
        opts: opts.clone(),
    };
    execute_and_print("eval", body, &opts, common)
}

fn run_export(input: &str, format: ExportFormat, out: Option<&std::path::Path>) -> i32 {
    use std::io::Write as _;
    let path = std::path::Path::new(input);
    let rendered = if input.ends_with(".mathrixz") && path.is_file() {
        let raw = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("export error: failed to read `{input}`: {e}");
                return EXIT_SYNTAX_OR_DOMAIN;
            }
        };
        let doc = match import_mathrixz(&raw) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("export error: invalid `.mathrixz` in `{input}`: {e}");
                return EXIT_SYNTAX_OR_DOMAIN;
            }
        };
        export_worksheet_bytes(&doc, format)
    } else if input.ends_with(".mathrix") || path.is_file() {
        let raw = match std::fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("export error: failed to read `{input}`: {e}");
                return EXIT_SYNTAX_OR_DOMAIN;
            }
        };
        let doc: WorksheetDoc = match serde_json::from_str(&raw) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("export error: invalid `.mathrix` JSON in `{input}`: {e}");
                return EXIT_SYNTAX_OR_DOMAIN;
            }
        };
        export_worksheet_bytes(&doc, format)
    } else {
        export_expression_bytes(input, format)
    };

    match rendered {
        Ok(bytes) => {
            if let Some(target) = out {
                if let Err(e) = std::fs::write(target, &bytes) {
                    eprintln!("export error: failed to write `{}`: {e}", target.display());
                    return EXIT_RUNTIME_LIMIT;
                }
            } else if let Err(e) = std::io::stdout().write_all(&bytes) {
                eprintln!("export error: failed to write stdout: {e}");
                return EXIT_RUNTIME_LIMIT;
            }
            0
        }
        Err(e) => {
            eprintln!("export error: {e}");
            EXIT_SYNTAX_OR_DOMAIN
        }
    }
}

fn run_solve(equation: String, var: String, common: &CommonArgs) -> i32 {
    let opts = common.to_eval_opts();
    let body = RequestBody::Solve {
        input: equation,
        var,
        opts: opts.clone(),
    };
    execute_and_print("solve", body, &opts, common)
}

fn run_mcp(
    live_pipe: Option<String>,
    live_token: Option<String>,
    timeout_secs: u64,
    mem_mib: u64,
) -> i32 {
    let env_live = LiveClientConfig::from_env();
    let cfg = McpConfig {
        worker_exe: None,
        limits: Limits {
            mem_mib,
            timeout: Duration::from_secs(timeout_secs.clamp(1, 120)),
        },
        live: LiveClientConfig {
            endpoint: live_pipe.or(env_live.endpoint),
            token: live_token.or(env_live.token),
            client_name: "mathrix-mcp".to_owned(),
        },
    };
    match serve_stdio(cfg) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("mcp error: {e}");
            EXIT_RUNTIME_LIMIT
        }
    }
}

fn run_verify(lhs: String, rhs: Option<String>, common: &CommonArgs) -> i32 {
    let (lhs_expr, rhs_expr) = match rhs {
        Some(r) => (lhs, r),
        None => {
            if let Some((a, b)) = lhs.split_once("==") {
                (a.trim().to_owned(), b.trim().to_owned())
            } else if let Some((a, b)) = lhs.split_once('=') {
                (a.trim().to_owned(), b.trim().to_owned())
            } else {
                let err = ErrorDto {
                    kind: ErrorKind::Syntax,
                    message: "verify expects `<lhs> <rhs>` or `\"<lhs> == <rhs>\"`".to_owned(),
                    span: None,
                };
                let opts = common.to_eval_opts();
                let env = ExternalEnvelope::from_error("verify", opts.domain, opts.angle, err);
                emit_envelope(&env, None, common.json);
                return env.exit_code();
            }
        }
    };
    let opts = common.to_eval_opts();
    let body = RequestBody::Verify {
        lhs: lhs_expr,
        rhs: rhs_expr,
        opts: opts.clone(),
    };
    execute_and_print("verify", body, &opts, common)
}

fn execute_and_print(
    command: &str,
    body: RequestBody,
    opts: &EvalOpts,
    common: &CommonArgs,
) -> i32 {
    let limits = common.to_limits();
    let mut handle = match WorkerHandle::spawn(WorkerKind::Interactive, limits) {
        Ok(h) => h,
        Err(err) => {
            let env = ExternalEnvelope::from_error(command, opts.domain, opts.angle, err);
            emit_envelope(&env, None, common.json);
            return env.exit_code();
        }
    };

    let req = Request {
        job_id: 1,
        session_rev: 0,
        body,
    };
    let resp = handle.execute(req, None);
    handle.shutdown();

    match resp.result {
        Ok(dto) => {
            let unicode = dto.exact_unicode.clone();
            let env = ExternalEnvelope::from_result(command, opts.domain, opts.angle, dto);
            emit_envelope(&env, Some(&unicode), common.json);
            env.exit_code()
        }
        Err(err) => {
            let env = ExternalEnvelope::from_error(command, opts.domain, opts.angle, err);
            emit_envelope(&env, None, common.json);
            env.exit_code()
        }
    }
}

fn emit_envelope(env: &ExternalEnvelope, exact_unicode: Option<&str>, as_json: bool) {
    if as_json {
        match env.to_json_pretty() {
            Ok(s) => println!("{s}"),
            Err(e) => eprintln!("serialization error: {e}"),
        }
        return;
    }

    if let Some(err) = &env.error {
        eprintln!("error [{:?}]: {}", err.kind, err.message);
        return;
    }

    if let Some(res) = &env.result {
        if env.command == "verify" {
            let status = match res.verdict {
                Some(VerdictDto::Proven) => "PROVEN",
                Some(VerdictDto::Refuted) => "REFUTED",
                Some(VerdictDto::Unknown) => "UNKNOWN",
                None => match res.zero_equiv {
                    Some(ZeroEquivDto::True) => "PROVEN",
                    Some(ZeroEquivDto::False) => "REFUTED",
                    _ => "UNKNOWN",
                },
            };
            println!("{status}");
            if let Some(ce) = &res.counterexample {
                println!("counterexample: {ce}");
            }
        } else if env.command == "solve"
            && let Some(solve) = &res.solve
        {
            match solve.kind {
                SolutionSetKindDto::Finite => {
                    let var_prefix = res
                        .exact_code
                        .split_once(" = ")
                        .map_or("x", |(lhs, _)| lhs.trim());
                    for (idx, sol) in solve.solutions_unicode.iter().enumerate() {
                        let dec_suffix = solve
                            .solutions_decimal
                            .get(idx)
                            .and_then(|d| d.as_deref())
                            .map(|d| format!("  (≈ {d})"))
                            .unwrap_or_default();
                        println!("{var_prefix}{} = {sol}{dec_suffix}", idx + 1);
                    }
                    if !solve.extraneous_code.is_empty() {
                        println!("rejected extraneous: {}", solve.extraneous_code.join(", "));
                    }
                }
                SolutionSetKindDto::AllReals => match env.context.domain {
                    DomainDto::Real => println!("All real numbers (ℝ)"),
                    DomainDto::Complex => println!("All complex numbers (ℂ)"),
                },
                SolutionSetKindDto::NoSolution => {
                    println!("No solution");
                    if solve.complex_hint {
                        println!("hint: complex solutions exist (use --domain complex)");
                    }
                }
                SolutionSetKindDto::Unsupported => {
                    println!("Unsupported equation class");
                }
            }
        } else {
            let shown = exact_unicode
                .filter(|s| !s.is_empty())
                .unwrap_or(&res.exact_code);
            println!("= {shown}");
            if let Some(dec) = &res.decimal_guaranteed {
                println!("≈ {dec}");
            } else if let Some(est) = &res.size_estimate {
                let kind = if est.is_reciprocal {
                    "reciprocal digits"
                } else {
                    "digits"
                };
                println!(
                    "≈ {}…×10^{} ({} {kind}, unmaterialized)",
                    est.leading, est.exp10, est.digits
                );
            }
        }

        if !env.context.assumptions.is_empty() {
            println!("assuming: {}", env.context.assumptions.join(", "));
        }
    }

    if !env.steps.is_empty() {
        println!("\nSteps:");
        for (idx, step) in env.steps.iter().enumerate() {
            println!(
                "  {}. [{}] {} -> {}",
                idx + 1,
                step.rule,
                step.before,
                step.after
            );
            if !step.why.is_empty() {
                println!("     {}", step.why);
            }
        }
    }

    for diag in &env.diagnostics {
        eprintln!("note [{}]: {}", diag.code, diag.message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_accepts_leading_hyphen_expressions_and_rejects_unknown_flags() {
        for ok_args in [
            vec!["mathrix", "eval", "-2^2"],
            vec!["mathrix", "eval", "-x^2", "--json"],
            vec!["mathrix", "eval", "--json", "-(x+1)"],
            vec!["mathrix", "solve", "-x^2 + 4 = 0"],
            vec!["mathrix", "verify", "-x^2", "-(x^2)"],
        ] {
            assert!(
                Cli::try_parse_from(&ok_args).is_ok(),
                "expected valid CLI parse for {ok_args:?}"
            );
        }

        for bad_args in [
            vec!["mathrix", "eval", "--bogus-flag", "1+1"],
            vec!["mathrix", "eval", "1+1", "--bogus-flag"],
            vec!["mathrix", "solve", "--bogus-flag", "x = 1"],
            vec!["mathrix", "verify", "1+1", "--bogus-flag"],
            vec!["mathrix", "eval", "-z", "1+1"],
        ] {
            assert!(
                Cli::try_parse_from(&bad_args).is_err(),
                "expected CLI parse rejection for {bad_args:?}"
            );
        }
    }
}
