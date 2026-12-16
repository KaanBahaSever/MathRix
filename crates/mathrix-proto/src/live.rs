//! Opt-in Live GPUI IPC protocol DTOs (`MIT OR Apache-2.0`, `04-external-ai-mcp-ipc.md §4`).
//!
//! Security invariants:
//! - Deleting, modifying, or overwriting existing user cells **does not exist** in [`LiveAction`].
//! - Every [`LiveRequest`] carries a per-session 256-bit hex token verified in constant time by
//!   the Live IPC Gate.
//! - Granular permission scopes ([`LiveScope`]) default to OFF and require explicit user opt-in.

use serde::{Deserialize, Serialize};

use crate::worksheet::PlotConfigDto;

/// Live IPC protocol version (`MAJOR.MINOR`).
pub const LIVE_PROTOCOL_VERSION: &str = "1.0";

/// Maximum Live IPC JSON message size (4 `MiB`) to prevent memory exhaustion over local pipes.
pub const MAX_LIVE_MESSAGE_BYTES: usize = 4 * 1024 * 1024;

/// Granular user-consented permission scopes for Live AI connections.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveScope {
    /// Read-only inspection of open worksheet cells and computed summaries.
    ReadWorksheet,
    /// Append a new `[AI]`-badged cell at the end of the worksheet (never edits/deletes).
    AppendCell,
    /// Render a typed 2D / `Polar2D` / 3D plot scene in the right plot drawer.
    RenderPlotScene,
}

/// Read-only cell summary returned by `ReadWorksheet`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LiveCellSummary {
    pub id: String,
    pub input_code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exact_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decimal_guaranteed: Option<String>,
    pub ai_authored: bool,
}

/// Live canvas action requested by an external AI client.
///
/// Notice that deleting or mutating existing user cells is intentionally unrepresentable.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum LiveAction {
    /// Read a snapshot of the open worksheet.
    ReadWorksheet,
    /// Append a new `[AI]`-badged math cell with canonical dot-decimal `input_code`.
    AppendCell { input_code: String },
    /// Render a typed plot scene (`Curve2D`, `Polar2D`, etc.) in the right plot drawer.
    RenderPlotScene { config: PlotConfigDto },
}

impl LiveAction {
    /// Returns the [`LiveScope`] required to authorize this action.
    pub const fn required_scope(&self) -> LiveScope {
        match self {
            Self::ReadWorksheet => LiveScope::ReadWorksheet,
            Self::AppendCell { .. } => LiveScope::AppendCell,
            Self::RenderPlotScene { .. } => LiveScope::RenderPlotScene,
        }
    }
}

/// Authenticated Live IPC request sent by `mathrix-mcp` to the open MathRix GPUI window.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LiveRequest {
    #[serde(default = "default_live_version")]
    pub protocol_version: String,
    pub token: String,
    #[serde(default)]
    pub client_name: String,
    pub payload: LiveAction,
}

/// Live IPC response returned by the open MathRix GPUI window.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LiveResponse {
    pub protocol_version: String,
    pub applied: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cell_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scene_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cells: Option<Vec<LiveCellSummary>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permission_denied_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl LiveResponse {
    /// Builds a permission-denied response with an explicit reason.
    pub fn denied(reason: impl Into<String>) -> Self {
        Self {
            protocol_version: LIVE_PROTOCOL_VERSION.to_owned(),
            applied: false,
            permission_denied_reason: Some(reason.into()),
            ..Self::default()
        }
    }

    /// Builds an internal/protocol error response.
    pub fn err(message: impl Into<String>) -> Self {
        Self {
            protocol_version: LIVE_PROTOCOL_VERSION.to_owned(),
            applied: false,
            error: Some(message.into()),
            ..Self::default()
        }
    }
}

/// Discovery record written with `0600` / current-user ACL permissions while Live IPC is active.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveDiscoveryDto {
    pub pid: u32,
    pub endpoint: String,
    pub protocol_version: String,
    pub token: String,
}

fn default_live_version() -> String {
    LIVE_PROTOCOL_VERSION.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SceneKind;

    #[test]
    fn live_request_response_roundtrip_json() {
        let req = LiveRequest {
            protocol_version: LIVE_PROTOCOL_VERSION.to_owned(),
            token: "a".repeat(64),
            client_name: "test-agent".to_owned(),
            payload: LiveAction::RenderPlotScene {
                config: PlotConfigDto {
                    kind: SceneKind::Polar2D,
                    expr: "1 + cos(theta)".to_owned(),
                    ..PlotConfigDto::default()
                },
            },
        };
        assert_eq!(req.payload.required_scope(), LiveScope::RenderPlotScene);
        let raw = serde_json::to_string(&req).unwrap();
        let back: LiveRequest = serde_json::from_str(&raw).unwrap();
        assert_eq!(back, req);

        let denied = LiveResponse::denied("scope append_cell is disabled");
        assert!(!denied.applied);
        assert_eq!(
            denied.permission_denied_reason.as_deref(),
            Some("scope append_cell is disabled")
        );
    }
}
