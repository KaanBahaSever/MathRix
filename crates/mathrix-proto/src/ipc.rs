use serde::{Deserialize, Serialize};

/// Angle mode serialized across IPC and external JSON.
///
/// Postcard append-only rule: never reorder or remove variants.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AngleDto {
    #[default]
    Rad,
    Deg,
}

/// Mathematical domain serialized across IPC and external JSON.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DomainDto {
    #[default]
    Real,
    Complex,
}

/// Localization language selector for rendered step explanations.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LangDto {
    #[default]
    En,
    Tr,
}

/// Step-by-step detail level requested by a caller.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepLevelDto {
    #[default]
    None,
    Student,
    Standard,
    Engineer,
}

/// Simplification goal for `eval` requests.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalDto {
    #[default]
    Auto,
    Expand,
    Radicals,
}

/// Precision contract label attached to every computation result (ADR-0007).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrecisionTagDto {
    #[default]
    Exact,
    Guaranteed,
    Answer,
    Visual,
    Statistical,
}

/// Three-valued zero-equivalence flag.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZeroEquivDto {
    True,
    False,
    Unknown,
}

/// Three-valued structural/proof verdict.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerdictDto {
    Proven,
    Refuted,
    Unknown,
}

/// Verification status reported in external JSON `verification.status`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationStatusDto {
    Proven,
    Disproven,
    NumericallyConsistent,
    Unknown,
}

/// Structured error categories shared by internal IPC and external JSON.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    Syntax,
    Domain,
    Unsupported,
    Cancelled,
    Timeout,
    MemoryLimit,
    BackendUnavailable,
    Internal,
}

/// Byte offset span in the source input.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct SpanDto {
    pub start: u32,
    pub end: u32,
}

/// Evaluation options carried on `Eval` and `Verify` requests.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EvalOpts {
    pub digits: u32,
    pub steps: StepLevelDto,
    pub angle: AngleDto,
    pub domain: DomainDto,
    pub lang: LangDto,
    pub goal: GoalDto,
}

impl Default for EvalOpts {
    fn default() -> Self {
        Self {
            digits: 20,
            steps: StepLevelDto::None,
            angle: AngleDto::Rad,
            domain: DomainDto::Real,
            lang: LangDto::En,
            goal: GoalDto::Auto,
        }
    }
}

/// Lightweight replayable session journal owned by GUI/CLI/MCP supervisors (ADR-0006).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionLogDto {
    pub session_rev: u64,
    pub angle: AngleDto,
    pub domain: DomainDto,
    pub digits: u32,
    pub definitions: Vec<(String, String)>,
    pub assumptions: Vec<String>,
}

/// Internal worker request envelope.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub job_id: u64,
    pub session_rev: u64,
    pub body: RequestBody,
}

/// Append-only internal request body enum (never reorder variants).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RequestBody {
    Eval {
        input: String,
        opts: EvalOpts,
    },
    Verify {
        lhs: String,
        rhs: String,
        opts: EvalOpts,
    },
    Replay {
        log: SessionLogDto,
    },
    /// Differentiate `input` symbolically with respect to `var` (Sprint 2, append-only).
    Diff {
        input: String,
        var: String,
        opts: EvalOpts,
    },
    /// Solve equation or expression `input` for variable `var` (Sprint 3, append-only).
    Solve {
        input: String,
        var: String,
        opts: EvalOpts,
    },
}

/// Internal worker response envelope.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub job_id: u64,
    pub session_rev: u64,
    pub result: Result<ResultDto, ErrorDto>,
}

/// Localized step entry produced by the worker.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StepDto {
    pub rule: String,
    pub level: StepLevelDto,
    pub before: String,
    pub after: String,
    pub why: String,
}

/// Verification summary block.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VerificationDto {
    pub status: VerificationStatusDto,
    pub method: String,
    pub digits: Option<u32>,
}

impl Default for VerificationDto {
    fn default() -> Self {
        Self {
            status: VerificationStatusDto::Unknown,
            method: String::new(),
            digits: None,
        }
    }
}

/// Metadata attached to every computed result.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MetaDto {
    pub precision_tag: PrecisionTagDto,
    pub backend_used: String,
    pub hardware_used: String,
    pub timing_ms: f64,
}

/// Diagnostic warning or informational message (e.g., `AmbiguousImplicitMul`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DiagnosticDto {
    pub code: String,
    pub message: String,
    pub span: Option<SpanDto>,
}

/// Estimated size of an unmaterialized huge power (e.g., `2^(2^30)`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SizeEstimateDto {
    /// Total number of decimal digits (formatted as string in external JSON if needed).
    pub digits: u64,
    /// Guaranteed leading digits (e.g. `"4.197157"`).
    pub leading: String,
    /// Base-10 scientific exponent (`digits - 1` for positive powers).
    pub exp10: i64,
    /// True if exponent was negative (`1 / base^|exp|`).
    pub is_reciprocal: bool,
}

/// Structured error DTO returned across IPC and JSON.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ErrorDto {
    pub kind: ErrorKind,
    pub message: String,
    pub span: Option<SpanDto>,
}

impl Default for ErrorDto {
    fn default() -> Self {
        Self {
            kind: ErrorKind::Internal,
            message: String::new(),
            span: None,
        }
    }
}

/// Symbolic equation solver outcome category (Sprint 3, append-only).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SolutionSetKindDto {
    Finite,
    AllReals,
    NoSolution,
    #[default]
    Unsupported,
}

/// Structured equation solver result returned inside [`ResultDto::solve`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SolveDto {
    pub kind: SolutionSetKindDto,
    pub solutions_code: Vec<String>,
    pub solutions_latex: Vec<String>,
    pub solutions_unicode: Vec<String>,
    pub solutions_decimal: Vec<Option<String>>,
    pub extraneous_code: Vec<String>,
    pub complex_hint: bool,
}

/// Successful worker computation payload.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResultDto {
    pub exact_code: String,
    pub exact_latex: String,
    pub exact_unicode: String,
    pub decimal_guaranteed: Option<String>,
    pub error_bound: Option<String>,
    pub size_estimate: Option<SizeEstimateDto>,
    pub zero_equiv: Option<ZeroEquivDto>,
    pub verdict: Option<VerdictDto>,
    pub counterexample: Option<String>,
    pub assumptions: Vec<String>,
    pub steps: Vec<StepDto>,
    pub verification: Option<VerificationDto>,
    pub meta: MetaDto,
    pub diagnostics: Vec<DiagnosticDto>,
    /// Set to `true` when calculus encountered degree-mode trig (`sin(x)` with `AngleMode::Degree`)
    /// so the UI can surface the calm one-line "Switch to radians" chip (ADR-0008).
    pub degree_calculus_hint: bool,
    /// Structured equation solver payload when computed via `RequestBody::Solve` or `solve(...)`
    /// (Sprint 3, append-only).
    pub solve: Option<SolveDto>,
}
