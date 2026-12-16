use std::io::{self, Read, Write};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ipc::{Request, Response};

/// 4-byte wire magic for MathRix internal IPC framing.
pub const MAGIC: [u8; 4] = *b"MXP1";

/// Current MXP1 wire protocol version.
pub const PROTO_VERSION: u16 = 1;

/// Fixed little-endian header length in bytes: `magic(4) + ver(2) + type(2) + len(4)`.
pub const HEADER_LEN: usize = 12;

/// Hard maximum payload length per frame (`64 MiB`).
pub const MAX_FRAME_LEN: usize = 64 * 1024 * 1024;

/// Returns the compile-time embedded build identifier (`<version>+<git-hash>`).
/// Used in the `Hello` / `HelloAck` handshake to reject client/worker skew.
pub fn current_build_id() -> &'static str {
    env!("MATHRIX_BUILD_ID")
}

/// MXP1 message type codes (`u16` little-endian in frame header).
#[repr(u16)]
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum MsgType {
    Hello = 1,
    HelloAck = 2,
    Request = 10,
    Cancel = 11,
    Progress = 20,
    Response = 21,
    Shutdown = 30,
    Ping = 40,
    Pong = 41,
}

impl MsgType {
    /// Decodes a raw `u16` message type code.
    pub const fn from_u16(raw: u16) -> Option<Self> {
        match raw {
            1 => Some(Self::Hello),
            2 => Some(Self::HelloAck),
            10 => Some(Self::Request),
            11 => Some(Self::Cancel),
            20 => Some(Self::Progress),
            21 => Some(Self::Response),
            30 => Some(Self::Shutdown),
            40 => Some(Self::Ping),
            41 => Some(Self::Pong),
            _ => None,
        }
    }
}

/// Typed MXP1 wire frames.
#[derive(Clone, Debug, PartialEq)]
pub enum Frame {
    Hello { build_id: String },
    HelloAck { build_id: String },
    Request(Request),
    Cancel { job_id: u64 },
    Progress { job_id: u64, permille: u16 },
    Response(Box<Response>),
    Shutdown,
    Ping,
    Pong,
}

impl Frame {
    /// Returns the wire [`MsgType`] tag for this frame.
    pub const fn msg_type(&self) -> MsgType {
        match self {
            Self::Hello { .. } => MsgType::Hello,
            Self::HelloAck { .. } => MsgType::HelloAck,
            Self::Request(_) => MsgType::Request,
            Self::Cancel { .. } => MsgType::Cancel,
            Self::Progress { .. } => MsgType::Progress,
            Self::Response(_) => MsgType::Response,
            Self::Shutdown => MsgType::Shutdown,
            Self::Ping => MsgType::Ping,
            Self::Pong => MsgType::Pong,
        }
    }
}

/// Errors produced during MXP1 frame encoding, decoding, or stream I/O.
#[derive(Debug, Error)]
pub enum ProtoError {
    #[error("invalid MXP1 magic bytes: {0:?}")]
    BadMagic([u8; 4]),

    #[error("unsupported MXP1 protocol version {0} (expected {PROTO_VERSION})")]
    UnsupportedVersion(u16),

    #[error("unknown MXP1 message type {0}")]
    UnknownMsgType(u16),

    #[error("MXP1 payload length {0} exceeds maximum {MAX_FRAME_LEN} bytes")]
    FrameTooLarge(usize),

    #[error("build_id mismatch: client `{expected}`, worker `{actual}`")]
    BuildIdMismatch { expected: String, actual: String },

    #[error("unexpected EOF while reading MXP1 frame")]
    UnexpectedEof,

    #[error("postcard serialization error: {0}")]
    Codec(#[from] postcard::Error),

    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
}

#[derive(Serialize, Deserialize)]
struct HelloPayload {
    build_id: String,
}

#[derive(Serialize, Deserialize)]
struct CancelPayload {
    job_id: u64,
}

#[derive(Serialize, Deserialize)]
struct ProgressPayload {
    job_id: u64,
    permille: u16,
}

/// Encodes a [`Frame`] into a complete `MXP1` byte buffer (12-byte LE header + postcard payload).
pub fn encode_frame(frame: &Frame) -> Result<Vec<u8>, ProtoError> {
    let payload: Vec<u8> = match frame {
        Frame::Hello { build_id } | Frame::HelloAck { build_id } => {
            postcard::to_stdvec(&HelloPayload {
                build_id: build_id.clone(),
            })?
        }
        Frame::Request(req) => postcard::to_stdvec(req)?,
        Frame::Cancel { job_id } => postcard::to_stdvec(&CancelPayload { job_id: *job_id })?,
        Frame::Progress { job_id, permille } => postcard::to_stdvec(&ProgressPayload {
            job_id: *job_id,
            permille: *permille,
        })?,
        Frame::Response(resp) => postcard::to_stdvec(resp.as_ref())?,
        Frame::Shutdown | Frame::Ping | Frame::Pong => Vec::new(),
    };

    if payload.len() > MAX_FRAME_LEN {
        return Err(ProtoError::FrameTooLarge(payload.len()));
    }

    let mut buf = Vec::with_capacity(HEADER_LEN + payload.len());
    buf.extend_from_slice(&MAGIC);
    buf.extend_from_slice(&PROTO_VERSION.to_le_bytes());
    buf.extend_from_slice(&(frame.msg_type() as u16).to_le_bytes());
    buf.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    buf.extend_from_slice(&payload);
    Ok(buf)
}

/// Decodes a single `MXP1` frame from an in-memory byte slice.
pub fn decode_frame(bytes: &[u8]) -> Result<Frame, ProtoError> {
    if bytes.len() < HEADER_LEN {
        return Err(ProtoError::UnexpectedEof);
    }
    let header: [u8; HEADER_LEN] = bytes[..HEADER_LEN]
        .try_into()
        .map_err(|_| ProtoError::UnexpectedEof)?;
    let (msg_type, payload_len) = parse_header(header)?;
    if bytes.len() < HEADER_LEN + payload_len {
        return Err(ProtoError::UnexpectedEof);
    }
    decode_payload(msg_type, &bytes[HEADER_LEN..HEADER_LEN + payload_len])
}

/// Writes an `MXP1` frame to `writer` and flushes it.
pub fn write_frame<W: Write>(writer: &mut W, frame: &Frame) -> Result<(), ProtoError> {
    let buf = encode_frame(frame)?;
    writer.write_all(&buf)?;
    writer.flush()?;
    Ok(())
}

/// Reads the next `MXP1` frame from `reader`.
///
/// Returns `Ok(None)` on a clean EOF before any header bytes are read.
/// Returns `Err(ProtoError::UnexpectedEof)` if EOF occurs mid-header or mid-payload.
pub fn read_frame<R: Read>(reader: &mut R) -> Result<Option<Frame>, ProtoError> {
    let mut first = [0u8; 1];
    match reader.read(&mut first) {
        Ok(0) => return Ok(None),
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(ProtoError::Io(e)),
    }

    let mut header = [0u8; HEADER_LEN];
    header[0] = first[0];
    if let Err(e) = reader.read_exact(&mut header[1..]) {
        return if e.kind() == io::ErrorKind::UnexpectedEof {
            Err(ProtoError::UnexpectedEof)
        } else {
            Err(ProtoError::Io(e))
        };
    }

    let (msg_type, payload_len) = parse_header(header)?;
    let mut payload = vec![0u8; payload_len];
    if payload_len > 0
        && let Err(e) = reader.read_exact(&mut payload)
    {
        return if e.kind() == io::ErrorKind::UnexpectedEof {
            Err(ProtoError::UnexpectedEof)
        } else {
            Err(ProtoError::Io(e))
        };
    }

    decode_payload(msg_type, &payload).map(Some)
}

fn parse_header(header: [u8; HEADER_LEN]) -> Result<(MsgType, usize), ProtoError> {
    let magic: [u8; 4] = [header[0], header[1], header[2], header[3]];
    if magic != MAGIC {
        return Err(ProtoError::BadMagic(magic));
    }
    let ver = u16::from_le_bytes([header[4], header[5]]);
    if ver != PROTO_VERSION {
        return Err(ProtoError::UnsupportedVersion(ver));
    }
    let raw_type = u16::from_le_bytes([header[6], header[7]]);
    let msg_type = MsgType::from_u16(raw_type).ok_or(ProtoError::UnknownMsgType(raw_type))?;
    let payload_len = u32::from_le_bytes([header[8], header[9], header[10], header[11]]) as usize;
    if payload_len > MAX_FRAME_LEN {
        return Err(ProtoError::FrameTooLarge(payload_len));
    }
    Ok((msg_type, payload_len))
}

fn decode_payload(msg_type: MsgType, payload: &[u8]) -> Result<Frame, ProtoError> {
    match msg_type {
        MsgType::Hello => {
            let p: HelloPayload = postcard::from_bytes(payload)?;
            Ok(Frame::Hello {
                build_id: p.build_id,
            })
        }
        MsgType::HelloAck => {
            let p: HelloPayload = postcard::from_bytes(payload)?;
            Ok(Frame::HelloAck {
                build_id: p.build_id,
            })
        }
        MsgType::Request => Ok(Frame::Request(postcard::from_bytes(payload)?)),
        MsgType::Cancel => {
            let p: CancelPayload = postcard::from_bytes(payload)?;
            Ok(Frame::Cancel { job_id: p.job_id })
        }
        MsgType::Progress => {
            let p: ProgressPayload = postcard::from_bytes(payload)?;
            Ok(Frame::Progress {
                job_id: p.job_id,
                permille: p.permille,
            })
        }
        MsgType::Response => Ok(Frame::Response(Box::new(postcard::from_bytes(payload)?))),
        MsgType::Shutdown => Ok(Frame::Shutdown),
        MsgType::Ping => Ok(Frame::Ping),
        MsgType::Pong => Ok(Frame::Pong),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::ipc::{
        AngleDto, DomainDto, ErrorDto, ErrorKind, EvalOpts, GoalDto, LangDto, MetaDto,
        PrecisionTagDto, RequestBody, ResultDto, StepLevelDto, ZeroEquivDto,
    };
    use crate::json::{
        EXIT_OK, EXIT_REFUTED, EXIT_RUNTIME_LIMIT, EXIT_SYNTAX_OR_DOMAIN, EXIT_UNKNOWN,
        ExternalEnvelope, SCHEMA_VERSION,
    };
    use crate::scene::SceneKind;

    #[test]
    fn mxp1_frame_roundtrip_all_variants() {
        let frames = vec![
            Frame::Hello {
                build_id: current_build_id().to_owned(),
            },
            Frame::HelloAck {
                build_id: current_build_id().to_owned(),
            },
            Frame::Request(Request {
                job_id: 7,
                session_rev: 2,
                body: RequestBody::Eval {
                    input: "sqrt(8) + 2".to_owned(),
                    opts: EvalOpts {
                        digits: 20,
                        steps: StepLevelDto::Student,
                        angle: AngleDto::Rad,
                        domain: DomainDto::Real,
                        lang: LangDto::En,
                        goal: GoalDto::Auto,
                    },
                },
            }),
            Frame::Cancel { job_id: 7 },
            Frame::Progress {
                job_id: 7,
                permille: 450,
            },
            Frame::Response(Box::new(Response {
                job_id: 7,
                session_rev: 2,
                result: Ok(ResultDto {
                    exact_code: "2 + 2*sqrt(2)".to_owned(),
                    exact_latex: "2 + 2\\sqrt{2}".to_owned(),
                    exact_unicode: "2 + 2√2".to_owned(),
                    decimal_guaranteed: Some("4.8284271247461900976".to_owned()),
                    error_bound: Some("1e-20".to_owned()),
                    meta: MetaDto {
                        precision_tag: PrecisionTagDto::Guaranteed,
                        backend_used: "pure_rust".to_owned(),
                        hardware_used: "cpu_worker".to_owned(),
                        timing_ms: 1.5,
                    },
                    ..ResultDto::default()
                }),
            })),
            Frame::Shutdown,
            Frame::Ping,
            Frame::Pong,
        ];

        let mut wire = Vec::new();
        for f in &frames {
            write_frame(&mut wire, f).unwrap();
        }
        let mut cursor = Cursor::new(wire);
        for expected in &frames {
            let got = read_frame(&mut cursor).unwrap().unwrap();
            assert_eq!(&got, expected);
        }
        assert!(read_frame(&mut cursor).unwrap().is_none());
    }

    #[test]
    fn mxp1_rejects_bad_magic_version_and_oversized_frame() {
        let mut bad_magic = encode_frame(&Frame::Ping).unwrap();
        bad_magic[0] = b'X';
        assert!(matches!(
            decode_frame(&bad_magic),
            Err(ProtoError::BadMagic(_))
        ));

        let mut bad_ver = encode_frame(&Frame::Ping).unwrap();
        bad_ver[4..6].copy_from_slice(&99u16.to_le_bytes());
        assert!(matches!(
            decode_frame(&bad_ver),
            Err(ProtoError::UnsupportedVersion(99))
        ));

        let mut huge = [0u8; HEADER_LEN];
        huge[0..4].copy_from_slice(&MAGIC);
        huge[4..6].copy_from_slice(&PROTO_VERSION.to_le_bytes());
        huge[6..8].copy_from_slice(&(MsgType::Ping as u16).to_le_bytes());
        huge[8..12].copy_from_slice(&((MAX_FRAME_LEN as u32) + 1).to_le_bytes());
        assert!(matches!(
            decode_frame(&huge),
            Err(ProtoError::FrameTooLarge(_))
        ));
    }

    #[test]
    fn external_json_ignores_unknown_fields_and_maps_exit_codes() {
        let raw = r#"{
            "schema_version": "1.0",
            "ok": true,
            "command": "verify",
            "future_extra_field": 12345,
            "context": { "domain": "real", "angle_unit": "rad", "assumptions": [] },
            "result": {
                "exact_code": "0",
                "exact_latex": "0",
                "zero_equiv": "true"
            }
        }"#;
        let env: ExternalEnvelope = serde_json::from_str(raw).unwrap();
        assert_eq!(env.schema_version, SCHEMA_VERSION);
        assert_eq!(env.exit_code(), EXIT_OK);

        let refuted = ExternalEnvelope::from_result(
            "verify",
            DomainDto::Real,
            AngleDto::Rad,
            ResultDto {
                zero_equiv: Some(ZeroEquivDto::False),
                counterexample: Some("x = 2".to_owned()),
                ..ResultDto::default()
            },
        );
        assert_eq!(refuted.exit_code(), EXIT_REFUTED);

        let unknown = ExternalEnvelope::from_result(
            "verify",
            DomainDto::Real,
            AngleDto::Rad,
            ResultDto {
                zero_equiv: Some(ZeroEquivDto::Unknown),
                ..ResultDto::default()
            },
        );
        assert_eq!(unknown.exit_code(), EXIT_UNKNOWN);

        let syn_err = ExternalEnvelope::from_error(
            "eval",
            DomainDto::Real,
            AngleDto::Rad,
            ErrorDto {
                kind: ErrorKind::Syntax,
                message: "bad token".to_owned(),
                span: None,
            },
        );
        assert_eq!(syn_err.exit_code(), EXIT_SYNTAX_OR_DOMAIN);

        let oom_err = ExternalEnvelope::from_error(
            "eval",
            DomainDto::Real,
            AngleDto::Rad,
            ErrorDto {
                kind: ErrorKind::MemoryLimit,
                message: "oom".to_owned(),
                span: None,
            },
        );
        assert_eq!(oom_err.exit_code(), EXIT_RUNTIME_LIMIT);
    }

    #[test]
    fn scene_kind_has_all_21_canonical_variants() {
        assert_eq!(SceneKind::ALL.len(), 21);
        let serialized = serde_json::to_string(&SceneKind::Frenet3D).unwrap();
        assert_eq!(serialized, "\"frenet_3d\"");
        let back: SceneKind = serde_json::from_str(&serialized).unwrap();
        assert_eq!(back, SceneKind::Frenet3D);
        assert_eq!(
            serde_json::to_string(&SceneKind::Curve2D).unwrap(),
            "\"curve_2d\""
        );
        assert_eq!(
            serde_json::to_string(&SceneKind::ModularEC).unwrap(),
            "\"modular_ec\""
        );
        assert_eq!(
            serde_json::to_string(&SceneKind::Polar2D).unwrap(),
            "\"polar_2d\""
        );
    }
}
