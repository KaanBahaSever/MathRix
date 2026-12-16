//! Deterministic `.mathrix` worksheet document schema (`ADR-0013`, `MIT OR Apache-2.0`).
//!
//! Guarantees:
//! - Canonical UTF-8 JSON with `"format": "mathrix-worksheet"` and `"format_version": "1.0"`.
//! - Stable field order, 2-space indent, LF (`\n`) line endings, single trailing newline.
//! - Zero volatile fields (no timestamps, `session_rev`, window geometry, paths, or usernames).
//! - Unknown fields are preserved losslessly on round-trip via `#[serde(flatten)]` `BTreeMap`s.
//! - A newer `MAJOR` format version opens read-only with an explicit warning instead of failing.
//! - Opening a worksheet **never** triggers computation; cached display strings are strictly
//!   untrusted, capped at 64 `KiB` per cell, and discarded whenever `build_id` or input hash differs.

use std::collections::BTreeMap;
use std::f64::consts::TAU;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ipc::{AngleDto, DomainDto};
use crate::scene::SceneKind;

/// Canonical format discriminator stored in every `.mathrix` document.
pub const FORMAT_ID: &str = "mathrix-worksheet";

/// Current `.mathrix` schema version (`MAJOR.MINOR`).
pub const FORMAT_VERSION: &str = "1.0";

/// Supported `MAJOR` format version (newer `MAJOR` opens read-only).
pub const SUPPORTED_MAJOR: u32 = 1;

/// Maximum total display-string bytes permitted in an untrusted [`CellCacheDto`] (64 `KiB`, ADR-0013).
pub const MAX_CELL_CACHE_BYTES: usize = 64 * 1024;

/// Errors returned when parsing or validating a `.mathrix` document.
#[derive(Debug, Error)]
pub enum WorksheetError {
    /// Invalid UTF-8 / JSON syntax.
    #[error("invalid .mathrix JSON: {0}")]
    Json(#[from] serde_json::Error),
    /// Missing or mismatched `"format"` header.
    #[error("unsupported worksheet format `{0}` (expected `{FORMAT_ID}`)")]
    InvalidFormat(String),
    /// Malformed `"format_version"` string (expected `"MAJOR.MINOR"`).
    #[error("invalid format_version `{0}` (expected `MAJOR.MINOR`)")]
    InvalidVersion(String),
}

/// Kind of cell stored in a `.mathrix` worksheet.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CellKindDto {
    /// Mathematical expression, equation, or relation cell.
    #[default]
    Math,
    /// Markdown narrative note cell.
    Note,
}

/// Decimal separator display preference persisted in worksheet settings.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecimalDisplayDto {
    #[default]
    Auto,
    Dot,
    Comma,
}

/// Serializable 2D / `Polar2D` (and future `SceneKind`) plot configuration (ADR-0013).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlotConfigDto {
    pub kind: SceneKind,
    pub expr: String,
    pub x_min: f64,
    pub x_max: f64,
    pub y_min: f64,
    pub y_max: f64,
    pub theta_min: f64,
    pub theta_max: f64,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Default for PlotConfigDto {
    fn default() -> Self {
        Self {
            kind: SceneKind::Curve2D,
            expr: String::new(),
            x_min: -10.0,
            x_max: 10.0,
            y_min: -6.0,
            y_max: 6.0,
            theta_min: 0.0,
            theta_max: TAU,
            extra: BTreeMap::new(),
        }
    }
}

/// Document-level mathematical defaults (authoritative, zero volatile fields).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorksheetSettingsDto {
    pub angle: AngleDto,
    pub domain: DomainDto,
    pub decimal_display: DecimalDisplayDto,
    pub digits: u32,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Default for WorksheetSettingsDto {
    fn default() -> Self {
        Self {
            angle: AngleDto::Deg,
            domain: DomainDto::Real,
            decimal_display: DecimalDisplayDto::Auto,
            digits: 20,
            extra: BTreeMap::new(),
        }
    }
}

/// Optional untrusted display cache attached to a cell (`ADR-0013`).
///
/// Never used for verification; discarded when `build_id` or `input_hash` mismatches or when
/// total cached bytes exceed [`MAX_CELL_CACHE_BYTES`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CellCacheDto {
    pub build_id: String,
    pub input_hash: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exact_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exact_unicode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decimal_guaranteed: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl CellCacheDto {
    /// Total display bytes carried by this cache entry.
    pub fn display_bytes(&self) -> usize {
        self.exact_code.as_ref().map_or(0, String::len)
            + self.exact_unicode.as_ref().map_or(0, String::len)
            + self.decimal_guaranteed.as_ref().map_or(0, String::len)
    }

    /// Returns `true` iff this cache entry matches `build_id`, `input_code`, and the 64 `KiB` cap.
    pub fn is_valid_for(&self, build_id: &str, input_code: &str) -> bool {
        self.build_id == build_id
            && self.input_hash == hash_cell_input(input_code)
            && self.display_bytes() <= MAX_CELL_CACHE_BYTES
    }
}

/// Single ordered cell inside a `.mathrix` worksheet.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorksheetCellDto {
    pub id: String,
    pub kind: CellKindDto,
    pub input_code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note_markdown: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub ai_authored: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plot: Option<PlotConfigDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache: Option<CellCacheDto>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

#[allow(clippy::trivially_copy_pass_by_ref)]
const fn is_false(v: &bool) -> bool {
    !*v
}

fn default_worksheet_title() -> String {
    "Untitled Worksheet".to_owned()
}

/// Root `.mathrix` worksheet document (`ADR-0013`).
///
/// `format` and `format_version` are mandatory header fields so arbitrary JSON objects (`{}`)
/// are rejected cleanly rather than silently defaulted.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorksheetDoc {
    pub format: String,
    pub format_version: String,
    #[serde(default = "default_worksheet_title")]
    pub title: String,
    #[serde(default)]
    pub settings: WorksheetSettingsDto,
    #[serde(default)]
    pub definitions: Vec<(String, String)>,
    #[serde(default)]
    pub assumptions: Vec<String>,
    #[serde(default)]
    pub cells: Vec<WorksheetCellDto>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Default for WorksheetDoc {
    fn default() -> Self {
        Self {
            format: FORMAT_ID.to_owned(),
            format_version: FORMAT_VERSION.to_owned(),
            title: "Untitled Worksheet".to_owned(),
            settings: WorksheetSettingsDto::default(),
            definitions: Vec::new(),
            assumptions: Vec::new(),
            cells: Vec::new(),
            extra: BTreeMap::new(),
        }
    }
}

/// Outcome of parsing a `.mathrix` document via [`WorksheetDoc::from_json_str`].
#[derive(Clone, Debug, PartialEq)]
pub struct ParsedWorksheet {
    /// Parsed document with unknown fields preserved in `extra`.
    pub doc: WorksheetDoc,
    /// `true` when the file declares a newer `MAJOR` format version (ADR-0013 read-only guard).
    pub read_only: bool,
    /// Optional human-readable compatibility warning (populated when `read_only == true`).
    pub warning: Option<String>,
}

impl WorksheetDoc {
    /// Serializes this worksheet to deterministic, Git-diffable canonical UTF-8 JSON:
    /// 2-space indent, LF line endings, and a single trailing newline.
    pub fn to_canonical_json(&self) -> Result<String, serde_json::Error> {
        let mut s = serde_json::to_string_pretty(self)?;
        if s.contains('\r') {
            s = s.replace("\r\n", "\n");
        }
        if !s.ends_with('\n') {
            s.push('\n');
        }
        Ok(s)
    }

    /// Parses and validates a `.mathrix` JSON document, preserving all unknown fields and flagging
    /// newer `MAJOR` versions as read-only (never executing any math!).
    pub fn from_json_str(raw: &str) -> Result<ParsedWorksheet, WorksheetError> {
        let doc: Self = serde_json::from_str(raw)?;
        if doc.format != FORMAT_ID {
            return Err(WorksheetError::InvalidFormat(doc.format));
        }
        let (major, _minor) = parse_major_minor(&doc.format_version)?;
        let (read_only, warning) = if major > SUPPORTED_MAJOR {
            (
                true,
                Some(format!(
                    "Worksheet format version {} is newer than supported {}.x; opened read-only to avoid data loss.",
                    doc.format_version, SUPPORTED_MAJOR
                )),
            )
        } else {
            (false, None)
        };
        Ok(ParsedWorksheet {
            doc,
            read_only,
            warning,
        })
    }

    /// Strips any untrusted cell cache entries whose `build_id`, `input_hash`, or 64 `KiB` cap does
    /// not match `build_id` and the cell's authoritative `input_code`.
    pub fn sanitize_caches(&mut self, build_id: &str) {
        for cell in &mut self.cells {
            if let Some(cache) = &cell.cache
                && !cache.is_valid_for(build_id, &cell.input_code)
            {
                cell.cache = None;
            }
        }
    }
}

/// Deterministic 64-bit FNV-1a hex digest used to stamp untrusted `.mathrix` cell caches.
pub fn hash_cell_input(input_code: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in input_code.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("fnv1a64:{hash:016x}")
}

fn parse_major_minor(version: &str) -> Result<(u32, u32), WorksheetError> {
    let Some((maj_s, min_s)) = version.split_once('.') else {
        return Err(WorksheetError::InvalidVersion(version.to_owned()));
    };
    let maj = maj_s
        .parse::<u32>()
        .map_err(|_| WorksheetError::InvalidVersion(version.to_owned()))?;
    let min = min_s
        .parse::<u32>()
        .map_err(|_| WorksheetError::InvalidVersion(version.to_owned()))?;
    Ok((maj, min))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_json_is_deterministic_lf_and_preserves_unknown_fields() {
        let raw = r#"{
  "format": "mathrix-worksheet",
  "format_version": "1.0",
  "title": "Analysis HW",
  "settings": {
    "angle": "rad",
    "domain": "real",
    "decimal_display": "dot",
    "digits": 20,
    "future_setting": 42
  },
  "definitions": [["a", "3"]],
  "assumptions": ["x > 0"],
  "cells": [
    {
      "id": "cell-001",
      "kind": "math",
      "input_code": "sqrt(8) + 2",
      "future_cell_meta": { "tag": "kept" }
    }
  ],
  "future_root_field": "preserved"
}"#;
        let parsed = WorksheetDoc::from_json_str(raw).unwrap();
        assert!(!parsed.read_only);
        assert!(parsed.warning.is_none());

        let out1 = parsed.doc.to_canonical_json().unwrap();
        assert!(!out1.contains('\r'));
        assert!(out1.ends_with('\n'));
        assert!(out1.contains("\"future_root_field\": \"preserved\""));
        assert!(out1.contains("\"future_setting\": 42"));
        assert!(out1.contains("\"future_cell_meta\""));

        // Exact byte-for-byte determinism across repeated round-trips.
        let reparsed = WorksheetDoc::from_json_str(&out1).unwrap();
        let out2 = reparsed.doc.to_canonical_json().unwrap();
        assert_eq!(out1, out2);
    }

    #[test]
    fn newer_major_version_opens_read_only_with_warning() {
        let raw = r#"{
  "format": "mathrix-worksheet",
  "format_version": "2.0",
  "title": "Future Doc",
  "cells": []
}"#;
        let parsed = WorksheetDoc::from_json_str(raw).unwrap();
        assert!(parsed.read_only);
        assert!(parsed.warning.is_some());
    }

    #[test]
    fn arbitrary_json_without_mandatory_header_is_rejected() {
        assert!(WorksheetDoc::from_json_str("{}").is_err());
        assert!(WorksheetDoc::from_json_str(r#"{"name": "package.json"}"#).is_err());
        assert!(WorksheetDoc::from_json_str(r#"{"format": "mathrix-worksheet"}"#).is_err());
    }

    #[test]
    fn cache_sanitization_drops_stale_or_oversized_entries() {
        let mut doc = WorksheetDoc::default();
        doc.cells.push(WorksheetCellDto {
            id: "c1".to_owned(),
            kind: CellKindDto::Math,
            input_code: "2+2".to_owned(),
            cache: Some(CellCacheDto {
                build_id: "build-A".to_owned(),
                input_hash: hash_cell_input("2+2"),
                exact_code: Some("4".to_owned()),
                ..CellCacheDto::default()
            }),
            ..WorksheetCellDto::default()
        });
        doc.cells.push(WorksheetCellDto {
            id: "c2".to_owned(),
            kind: CellKindDto::Math,
            input_code: "3+3".to_owned(),
            cache: Some(CellCacheDto {
                build_id: "build-A".to_owned(),
                input_hash: hash_cell_input("3+3"),
                exact_code: Some("9".repeat(MAX_CELL_CACHE_BYTES + 1)),
                ..CellCacheDto::default()
            }),
            ..WorksheetCellDto::default()
        });

        doc.sanitize_caches("build-A");
        assert!(doc.cells[0].cache.is_some());
        assert!(doc.cells[1].cache.is_none());

        doc.sanitize_caches("build-B");
        assert!(doc.cells[0].cache.is_none());
    }
}
