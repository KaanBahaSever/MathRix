#![forbid(unsafe_code)]

//! Pure data wire protocol definitions for MathRix (`MIT OR Apache-2.0`).
//!
//! This crate intentionally has **zero internal workspace dependencies** so external AI
//! clients, tooling, and SDKs can depend on or vendor MathRix's external JSON schema
//! without pulling copyleft crates.
//!
//! Modules:
//! - [`mxp1`]: 12-byte little-endian framing (`MXP1`) + `postcard` codec for internal
//!   GUI/CLI/MCP ↔ `mathrix worker` IPC (same binary).
//! - [`ipc`]: append-only internal request/response DTOs.
//! - [`json`]: self-describing external JSON `schema_version = "1.0"` envelope and CLI exit codes.
//! - [`scene`]: canonical 20-variant [`SceneKind`] enum shared by UI, curriculum, and Live IPC.

pub mod ipc;
pub mod json;
pub mod live;
pub mod mxp1;
pub mod scene;
pub mod worksheet;

pub use ipc::{
    AngleDto, DiagnosticDto, DomainDto, ErrorDto, ErrorKind, EvalOpts, GoalDto, LangDto, MetaDto,
    PrecisionTagDto, Request, RequestBody, Response, ResultDto, SessionLogDto, SizeEstimateDto,
    SolutionSetKindDto, SolveDto, SpanDto, StepDto, StepLevelDto, VerdictDto, VerificationDto,
    VerificationStatusDto, ZeroEquivDto,
};
pub use json::{
    ContextDto, EXIT_OK, EXIT_REFUTED, EXIT_RUNTIME_LIMIT, EXIT_SYNTAX_OR_DOMAIN, EXIT_UNKNOWN,
    ExternalEnvelope, ExternalErrorDto, ResultPayloadDto, SCHEMA_VERSION,
};
pub use live::{
    LIVE_PROTOCOL_VERSION, LiveAction, LiveCellSummary, LiveDiscoveryDto, LiveRequest,
    LiveResponse, LiveScope, MAX_LIVE_MESSAGE_BYTES,
};
pub use mxp1::{
    Frame, HEADER_LEN, MAGIC, MAX_FRAME_LEN, MsgType, PROTO_VERSION, ProtoError, current_build_id,
    decode_frame, encode_frame, read_frame, write_frame,
};
pub use scene::SceneKind;
pub use worksheet::{
    CellCacheDto, CellKindDto, DecimalDisplayDto, FORMAT_ID, FORMAT_VERSION, MAX_CELL_CACHE_BYTES,
    ParsedWorksheet, PlotConfigDto, SUPPORTED_MAJOR, WorksheetCellDto, WorksheetDoc,
    WorksheetError, WorksheetSettingsDto, hash_cell_input,
};
