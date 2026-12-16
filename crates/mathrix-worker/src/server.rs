//! Stdio MXP1 server loop executed inside `mathrix worker --stdio` subprocesses.
//!
//! Concurrency model:
//! - A dedicated stdin reader thread decodes incoming MXP1 frames continuously so
//!   `Frame::Cancel { job_id }` flips the active job's [`CancelToken`] immediately without
//!   waiting for the compute loop to finish, and `Frame::Ping` answers `Frame::Pong` directly.
//! - The compute loop executes `Eval`, `Verify`, and `Replay` sequentially against a single
//!   [`SessionState`] and emits `Frame::Response` over a mutex-protected `BufWriter<Stdout>`.

use std::io::{self, BufReader, BufWriter, Write};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;

use mathrix_ir::CancelToken;
use mathrix_proto::{
    ErrorDto, ErrorKind, Frame, ProtoError, Request, RequestBody, Response, ResultDto,
    current_build_id, read_frame, write_frame,
};
use rustc_hash::FxHashMap;

use crate::eval::{SessionState, run_diff, run_eval, run_solve, run_verify};

enum WorkerCmd {
    Request(Request, CancelToken),
    Shutdown,
}

/// Runs the blocking MXP1 stdio worker protocol until `Frame::Shutdown` or stdin EOF.
pub fn run_stdio_worker() -> Result<(), ProtoError> {
    let mut stdin = BufReader::new(io::stdin());
    let stdout = Arc::new(Mutex::new(BufWriter::new(io::stdout())));

    // 1. Strict `Hello { build_id }` handshake (Contract v1.1 §8.1).
    match read_frame(&mut stdin)? {
        Some(Frame::Hello { build_id }) => {
            let local_id = current_build_id();
            if build_id != local_id {
                let err_resp = Frame::Response(Box::new(Response {
                    job_id: 0,
                    session_rev: 0,
                    result: Err(ErrorDto {
                        kind: ErrorKind::Internal,
                        message: format!(
                            "worker build_id mismatch: worker is `{local_id}`, client sent `{build_id}`"
                        ),
                        span: None,
                    }),
                }));
                send_frame(&stdout, &err_resp)?;
                return Ok(());
            }
            send_frame(
                &stdout,
                &Frame::HelloAck {
                    build_id: local_id.to_owned(),
                },
            )?;
        }
        Some(Frame::Shutdown) | None => return Ok(()),
        Some(other) => {
            let err_resp = Frame::Response(Box::new(Response {
                job_id: 0,
                session_rev: 0,
                result: Err(ErrorDto {
                    kind: ErrorKind::Internal,
                    message: format!("expected Hello handshake frame, received {other:?}"),
                    span: None,
                }),
            }));
            send_frame(&stdout, &err_resp)?;
            return Ok(());
        }
    }

    // 2. Spawn stdin reader thread for instant out-of-band `Cancel { job_id }` delivery.
    let cancel_map: Arc<Mutex<FxHashMap<u64, CancelToken>>> =
        Arc::new(Mutex::new(FxHashMap::default()));
    let (tx, rx) = mpsc::channel::<WorkerCmd>();

    let reader_cancels = Arc::clone(&cancel_map);
    let reader_stdout = Arc::clone(&stdout);
    let reader_handle = thread::Builder::new()
        .name("mathrix-worker-stdin".to_owned())
        .spawn(move || {
            loop {
                match read_frame(&mut stdin) {
                    Ok(Some(Frame::Request(req))) => {
                        let token = CancelToken::new();
                        if let Ok(mut map) = reader_cancels.lock() {
                            map.insert(req.job_id, token.clone());
                        }
                        if tx.send(WorkerCmd::Request(req, token)).is_err() {
                            break;
                        }
                    }
                    Ok(Some(Frame::Cancel { job_id })) => {
                        if let Ok(map) = reader_cancels.lock() {
                            if let Some(tok) = map.get(&job_id) {
                                tok.cancel();
                            } else if job_id == 0 {
                                for tok in map.values() {
                                    tok.cancel();
                                }
                            }
                        }
                    }
                    Ok(Some(Frame::Ping)) => {
                        let _ = send_frame(&reader_stdout, &Frame::Pong);
                    }
                    Ok(Some(Frame::Shutdown) | None) | Err(_) => {
                        if let Ok(map) = reader_cancels.lock() {
                            for tok in map.values() {
                                tok.cancel();
                            }
                        }
                        let _ = tx.send(WorkerCmd::Shutdown);
                        break;
                    }
                    Ok(Some(_)) => {}
                }
            }
        })
        .map_err(ProtoError::Io)?;

    // 3. Main compute loop.
    let mut state = SessionState::new();
    let mut stdout_broken = false;
    for cmd in rx {
        match cmd {
            WorkerCmd::Shutdown => break,
            WorkerCmd::Request(req, cancel) => {
                let job_id = req.job_id;
                let result = match req.body {
                    RequestBody::Replay { log } => {
                        state.apply_replay(log);
                        Ok(ResultDto::default())
                    }
                    RequestBody::Eval { input, opts } => {
                        run_eval(&mut state, &input, &opts, &cancel)
                    }
                    RequestBody::Verify { lhs, rhs, opts } => {
                        run_verify(&mut state, &lhs, &rhs, &opts, &cancel)
                    }
                    RequestBody::Diff { input, var, opts } => {
                        run_diff(&mut state, &input, &var, &opts, &cancel)
                    }
                    RequestBody::Solve { input, var, opts } => {
                        run_solve(&mut state, &input, &var, &opts, &cancel)
                    }
                };
                if let Ok(mut map) = cancel_map.lock() {
                    map.remove(&job_id);
                }
                let resp = Frame::Response(Box::new(Response {
                    job_id,
                    session_rev: state.session_rev(),
                    result,
                }));
                if send_frame(&stdout, &resp).is_err() {
                    stdout_broken = true;
                    break;
                }
            }
        }
    }

    // If stdout broke while stdin is still open, do not block forever waiting on the stdin reader
    // thread; the process exits immediately after returning from `run_worker_stdio`.
    if !stdout_broken {
        let _ = reader_handle.join();
    }
    Ok(())
}

fn send_frame(stdout: &Arc<Mutex<BufWriter<io::Stdout>>>, frame: &Frame) -> Result<(), ProtoError> {
    let mut out = stdout
        .lock()
        .map_err(|_| ProtoError::Io(io::Error::other("worker stdout mutex poisoned")))?;
    write_frame(&mut *out, frame)?;
    out.flush()?;
    Ok(())
}
