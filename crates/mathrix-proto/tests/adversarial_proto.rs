#![forbid(unsafe_code)]

//! Adversarial framing, wire corruption, and schema roundtrip tests for `mathrix-proto`.

use std::io::Cursor;

use mathrix_proto::{
    EvalOpts, ExternalEnvelope, Frame, HEADER_LEN, MAGIC, MAX_FRAME_LEN, MsgType, PROTO_VERSION,
    ProtoError, Request, RequestBody, SceneKind, decode_frame, encode_frame, read_frame,
};

#[test]
fn corrupted_truncated_and_oversized_frames_fail_cleanly() {
    // Empty stream -> clean EOF None.
    assert!(
        read_frame(&mut Cursor::new(Vec::<u8>::new()))
            .unwrap()
            .is_none()
    );

    // Truncated header -> UnexpectedEof.
    assert!(matches!(
        read_frame(&mut Cursor::new(b"MXP1\x01".to_vec())),
        Err(ProtoError::UnexpectedEof)
    ));
    assert!(matches!(
        decode_frame(b"MXP1"),
        Err(ProtoError::UnexpectedEof)
    ));

    // Corrupted magic bytes.
    let mut bad_magic = encode_frame(&Frame::Ping).unwrap();
    bad_magic[3] = b'2';
    assert!(matches!(
        decode_frame(&bad_magic),
        Err(ProtoError::BadMagic(_))
    ));

    // Version mismatch (0 and 2).
    for bad_v in [0u16, 2u16] {
        let mut buf = encode_frame(&Frame::Ping).unwrap();
        buf[4..6].copy_from_slice(&bad_v.to_le_bytes());
        assert!(matches!(
            decode_frame(&buf),
            Err(ProtoError::UnsupportedVersion(v)) if v == bad_v
        ));
    }

    // Unknown message type.
    let mut bad_type = encode_frame(&Frame::Ping).unwrap();
    bad_type[6..8].copy_from_slice(&999u16.to_le_bytes());
    assert!(matches!(
        decode_frame(&bad_type),
        Err(ProtoError::UnknownMsgType(999))
    ));

    // Oversized frame (> 64 MiB).
    let mut oversized = [0u8; HEADER_LEN];
    oversized[0..4].copy_from_slice(&MAGIC);
    oversized[4..6].copy_from_slice(&PROTO_VERSION.to_le_bytes());
    oversized[6..8].copy_from_slice(&(MsgType::Request as u16).to_le_bytes());
    oversized[8..12].copy_from_slice(&((MAX_FRAME_LEN as u32) + 1).to_le_bytes());
    assert!(matches!(
        decode_frame(&oversized),
        Err(ProtoError::FrameTooLarge(_))
    ));

    // Truncated payload (claims 10 bytes, only 3 present).
    let mut trunc_payload = Vec::from(oversized);
    trunc_payload[8..12].copy_from_slice(&10u32.to_le_bytes());
    trunc_payload.extend_from_slice(&[1, 2, 3]);
    assert!(matches!(
        read_frame(&mut Cursor::new(trunc_payload)),
        Err(ProtoError::UnexpectedEof)
    ));

    // Invalid postcard bytes for Request frame -> Codec error (never panics!).
    let mut bad_postcard = Vec::with_capacity(HEADER_LEN + 3);
    bad_postcard.extend_from_slice(&MAGIC);
    bad_postcard.extend_from_slice(&PROTO_VERSION.to_le_bytes());
    bad_postcard.extend_from_slice(&(MsgType::Request as u16).to_le_bytes());
    bad_postcard.extend_from_slice(&3u32.to_le_bytes());
    bad_postcard.extend_from_slice(&[0xFF, 0xFF, 0xFF]);
    assert!(matches!(
        decode_frame(&bad_postcard),
        Err(ProtoError::Codec(_))
    ));

    // Trailing garbage after a valid frame: first frame decodes cleanly, second fails cleanly.
    let mut with_garbage = encode_frame(&Frame::Pong).unwrap();
    with_garbage.extend_from_slice(b"JUNK_TRAILING_BYTES!!");
    let mut cur = Cursor::new(with_garbage);
    assert_eq!(read_frame(&mut cur).unwrap(), Some(Frame::Pong));
    assert!(matches!(read_frame(&mut cur), Err(ProtoError::BadMagic(_))));
}

#[test]
fn all_21_scene_kinds_and_diff_request_roundtrip_json_and_postcard() {
    assert_eq!(SceneKind::ALL.len(), 21);
    for &kind in &SceneKind::ALL {
        let json = serde_json::to_string(&kind).unwrap();
        let back_json: SceneKind = serde_json::from_str(&json).unwrap();
        assert_eq!(back_json, kind);

        let bin = postcard::to_stdvec(&kind).unwrap();
        let back_bin: SceneKind = postcard::from_bytes(&bin).unwrap();
        assert_eq!(back_bin, kind);
    }

    // RequestBody::Diff wire roundtrip.
    let diff_frame = Frame::Request(Request {
        job_id: 42,
        session_rev: 3,
        body: RequestBody::Diff {
            input: "x^3 * sin(x)".to_owned(),
            var: "x".to_owned(),
            opts: EvalOpts::default(),
        },
    });
    let bytes = encode_frame(&diff_frame).unwrap();
    assert_eq!(decode_frame(&bytes).unwrap(), diff_frame);

    // External JSON ignores unknown nested and top-level fields.
    let env = ExternalEnvelope::from_json_str(
        r#"{
            "schema_version": "1.0",
            "ok": true,
            "command": "eval",
            "unknown_top_level": { "nested": [1, 2, 3] },
            "context": { "domain": "real", "angle_unit": "rad", "extra_ctx": true },
            "result": { "exact_code": "42", "exact_latex": "42", "future_field": "ok" }
        }"#,
    )
    .unwrap();
    assert!(env.ok);
    assert_eq!(env.result.unwrap().exact_code, "42");
}
