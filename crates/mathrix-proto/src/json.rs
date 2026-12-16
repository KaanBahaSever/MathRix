use serde::{Deserialize, Serialize};

use crate::ipc::{
    AngleDto, DiagnosticDto, DomainDto, ErrorDto, ErrorKind, MetaDto, ResultDto, SizeEstimateDto,
    SolveDto, StepDto, VerdictDto, VerificationDto, VerificationStatusDto, ZeroEquivDto,
};

/// External JSON schema version (`MAJOR.MINOR`).
pub const SCHEMA_VERSION: &str = "1.0";

/// Deterministic CLI exit code: success (or `verify`/`decide` proven/true).
pub const EXIT_OK: i32 = 0;

/// Deterministic CLI exit code: `verify`/`decide` refuted/false (counterexample exists).
pub const EXIT_REFUTED: i32 = 1;

/// Deterministic CLI exit code: `verify`/`decide` honestly undecided (`unknown`).
pub const EXIT_UNKNOWN: i32 = 2;

/// Deterministic CLI exit code: syntax, type, or domain error.
pub const EXIT_SYNTAX_OR_DOMAIN: i32 = 3;

/// Deterministic CLI exit code: timeout, cancellation, OOM (`_exit(42)`), or missing backend.
pub const EXIT_RUNTIME_LIMIT: i32 = 4;

/// Context section of the external JSON 1.0 envelope.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContextDto {
    pub domain: DomainDto,
    pub angle_unit: AngleDto,
    pub assumptions: Vec<String>,
}

/// Result section of the external JSON 1.0 envelope.
///
/// Big numbers and guaranteed decimals are **always JSON strings**, never JSON numbers.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResultPayloadDto {
    pub exact_code: String,
    pub exact_latex: String,
    pub decimal_guaranteed: Option<String>,
    pub error_bound: Option<String>,
    pub size_estimate: Option<SizeEstimateDto>,
    pub zero_equiv: Option<ZeroEquivDto>,
    pub verdict: Option<VerdictDto>,
    pub counterexample: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub solve: Option<SolveDto>,
}

/// Alias for structured error in external JSON 1.0.
pub type ExternalErrorDto = ErrorDto;

/// External versioned JSON 1.0 response envelope shared by `mathrix --json` and `mathrix-mcp`.
///
/// Readers ignore unknown fields (`#[serde(default)]`, never `deny_unknown_fields`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExternalEnvelope {
    pub schema_version: String,
    pub ok: bool,
    pub command: String,
    pub context: ContextDto,
    pub result: Option<ResultPayloadDto>,
    pub steps: Vec<StepDto>,
    pub verification: Option<VerificationDto>,
    pub meta: MetaDto,
    pub diagnostics: Vec<DiagnosticDto>,
    pub error: Option<ExternalErrorDto>,
}

impl Default for ExternalEnvelope {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION.to_owned(),
            ok: false,
            command: String::new(),
            context: ContextDto::default(),
            result: None,
            steps: Vec::new(),
            verification: None,
            meta: MetaDto::default(),
            diagnostics: Vec::new(),
            error: None,
        }
    }
}

impl ExternalEnvelope {
    /// Builds a successful external JSON envelope from a worker [`ResultDto`].
    pub fn from_result(
        command: impl Into<String>,
        domain: DomainDto,
        angle_unit: AngleDto,
        dto: ResultDto,
    ) -> Self {
        Self {
            schema_version: SCHEMA_VERSION.to_owned(),
            ok: true,
            command: command.into(),
            context: ContextDto {
                domain,
                angle_unit,
                assumptions: dto.assumptions,
            },
            result: Some(ResultPayloadDto {
                exact_code: dto.exact_code,
                exact_latex: dto.exact_latex,
                decimal_guaranteed: dto.decimal_guaranteed,
                error_bound: dto.error_bound,
                size_estimate: dto.size_estimate,
                zero_equiv: dto.zero_equiv,
                verdict: dto.verdict,
                counterexample: dto.counterexample,
                solve: dto.solve,
            }),
            steps: dto.steps,
            verification: dto.verification,
            meta: dto.meta,
            diagnostics: dto.diagnostics,
            error: None,
        }
    }

    /// Builds an error external JSON envelope from a worker [`ErrorDto`].
    pub fn from_error(
        command: impl Into<String>,
        domain: DomainDto,
        angle_unit: AngleDto,
        err: ErrorDto,
    ) -> Self {
        Self {
            schema_version: SCHEMA_VERSION.to_owned(),
            ok: false,
            command: command.into(),
            context: ContextDto {
                domain,
                angle_unit,
                assumptions: Vec::new(),
            },
            result: None,
            steps: Vec::new(),
            verification: None,
            meta: MetaDto::default(),
            diagnostics: Vec::new(),
            error: Some(err),
        }
    }

    /// Serializes this envelope as compact JSON 1.0 string.
    pub fn to_json_string(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }

    /// Serializes this envelope as pretty-printed JSON 1.0 string.
    pub fn to_json_pretty(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }

    /// Parses an external JSON 1.0 envelope, ignoring unknown fields.
    pub fn from_json_str(s: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(s)
    }

    /// Maps this envelope to the deterministic CLI exit code (`0..=4`).
    pub fn exit_code(&self) -> i32 {
        if let Some(err) = &self.error {
            return error_kind_exit_code(err.kind);
        }
        if !self.ok {
            return EXIT_RUNTIME_LIMIT;
        }
        if let Some(res) = &self.result {
            if let Some(verdict) = res.verdict {
                return match verdict {
                    VerdictDto::Proven => EXIT_OK,
                    VerdictDto::Refuted => EXIT_REFUTED,
                    VerdictDto::Unknown => EXIT_UNKNOWN,
                };
            }
            if let Some(ze) = res.zero_equiv {
                return match ze {
                    ZeroEquivDto::True => EXIT_OK,
                    ZeroEquivDto::False => EXIT_REFUTED,
                    ZeroEquivDto::Unknown => EXIT_UNKNOWN,
                };
            }
        }
        if let Some(v) = &self.verification {
            return match v.status {
                VerificationStatusDto::Proven => EXIT_OK,
                VerificationStatusDto::Disproven => EXIT_REFUTED,
                VerificationStatusDto::NumericallyConsistent | VerificationStatusDto::Unknown => {
                    EXIT_UNKNOWN
                }
            };
        }
        EXIT_OK
    }
}

/// Maps an [`ErrorKind`] to its deterministic CLI exit code (`3` or `4`).
pub const fn error_kind_exit_code(kind: ErrorKind) -> i32 {
    match kind {
        ErrorKind::Syntax | ErrorKind::Domain => EXIT_SYNTAX_OR_DOMAIN,
        ErrorKind::Unsupported
        | ErrorKind::Cancelled
        | ErrorKind::Timeout
        | ErrorKind::MemoryLimit
        | ErrorKind::BackendUnavailable
        | ErrorKind::Internal => EXIT_RUNTIME_LIMIT,
    }
}
