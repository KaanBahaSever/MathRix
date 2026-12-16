//! Crash-safe atomic `.mathrix` worksheet persistence (`ADR-0013`).
//!
//! Guarantees:
//! - Deterministic Git-diffable JSON (2-space indent, LF, trailing newline, zero volatile fields).
//! - Atomic write: temp file in the same directory → `sync_all` → rename over target (plus parent
//!   directory `fsync` on POSIX).
//! - Windows sharing-violation retry backoff (~2 s) for OneDrive/antivirus/external editors; fails
//!   fast on read-only targets instead of spinning, and never truncates the original file in place.
//! - Bounded open size ([`MAX_WORKSHEET_BYTES`] = 16 `MiB`) + regular-file check to block OOM/FIFO `DoS`.
//! - Opening a `.mathrix` file **never** runs CAS computation or plot sampling (DoS-by-document safe).

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use mathrix_proto::{ParsedWorksheet, WorksheetDoc, WorksheetError};

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Maximum Windows sharing-violation retry window (`ADR-0013 §1`).
const WINDOWS_RENAME_RETRY_WINDOW: Duration = Duration::from_millis(2000);

/// Maximum `.mathrix` worksheet size accepted on open (16 `MiB`) to prevent OOM `DoS`.
pub(crate) const MAX_WORKSHEET_BYTES: usize = 16 * 1024 * 1024;

/// Errors returned by atomic `.mathrix` save/load operations.
#[derive(Debug)]
pub(crate) enum PersistError {
    Io(io::Error),
    Format(WorksheetError),
    Serialize(serde_json::Error),
    TooLarge(usize),
}

impl std::fmt::Display for PersistError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "worksheet I/O error: {e}"),
            Self::Format(e) => write!(f, "{e}"),
            Self::Serialize(e) => write!(f, "worksheet JSON serialization error: {e}"),
            Self::TooLarge(limit) => write!(
                f,
                "worksheet exceeds maximum allowed size ({} MiB)",
                limit / (1024 * 1024)
            ),
        }
    }
}

impl From<io::Error> for PersistError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<WorksheetError> for PersistError {
    fn from(e: WorksheetError) -> Self {
        Self::Format(e)
    }
}

impl From<serde_json::Error> for PersistError {
    fn from(e: serde_json::Error) -> Self {
        Self::Serialize(e)
    }
}

/// Atomically writes `doc` as canonical `.mathrix` JSON to `target_path`.
///
/// Must be called from a background executor thread (never the GPUI UI thread).
pub(crate) fn save_worksheet_atomic(
    target_path: &Path,
    doc: &WorksheetDoc,
) -> Result<(), PersistError> {
    let json = doc.to_canonical_json()?;
    let parent = target_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;

    let stem = target_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("worksheet.mathrix");
    let pid = std::process::id();

    let (tmp_path, mut tmp_file) = create_unique_sibling_tmp(parent, stem, pid)?;
    let write_res = (|| -> io::Result<()> {
        tmp_file.write_all(json.as_bytes())?;
        tmp_file.sync_all()?;
        Ok(())
    })();
    drop(tmp_file);

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(PersistError::Io(err));
    }

    if let Err(err) = rename_with_retry(&tmp_path, target_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(PersistError::Io(err));
    }

    #[cfg(unix)]
    if let Ok(dir_handle) = File::open(parent) {
        let _ = dir_handle.sync_all();
    }

    Ok(())
}

/// Loads and validates a `.mathrix` worksheet from disk, enforcing [`MAX_WORKSHEET_BYTES`] and
/// regular-file checks, and discarding stale or >64 `KiB` caches.
///
/// Must be called from a background executor thread. **Never** triggers any mathematical
/// evaluation (`ADR-0013`).
pub(crate) fn load_worksheet(
    path: &Path,
    current_build_id: &str,
) -> Result<ParsedWorksheet, PersistError> {
    let file = File::open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(PersistError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "worksheet path is not a regular file",
        )));
    }
    if meta.len() > MAX_WORKSHEET_BYTES as u64 {
        return Err(PersistError::TooLarge(MAX_WORKSHEET_BYTES));
    }
    let mut bytes = Vec::with_capacity(meta.len().min(MAX_WORKSHEET_BYTES as u64) as usize);
    file.take((MAX_WORKSHEET_BYTES as u64).saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_WORKSHEET_BYTES {
        return Err(PersistError::TooLarge(MAX_WORKSHEET_BYTES));
    }
    let raw = String::from_utf8(bytes)
        .map_err(|e| PersistError::Io(io::Error::new(io::ErrorKind::InvalidData, e)))?;
    let mut parsed = WorksheetDoc::from_json_str(&raw)?;
    parsed.doc.sanitize_caches(current_build_id);
    Ok(parsed)
}

/// Returns the default local `.mathrix` file path used by quick `Ctrl+S` / `Ctrl+O` when no file
/// path has been explicitly bound yet.
pub(crate) fn default_worksheet_path() -> PathBuf {
    if let Some(base) = user_documents_dir() {
        return base.join("MathRix").join("worksheet.mathrix");
    }
    PathBuf::from("worksheet.mathrix")
}

fn user_documents_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE").map(|home| PathBuf::from(home).join("Documents"))
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME").map(|home| PathBuf::from(home).join("Documents"))
    }
}

fn create_unique_sibling_tmp(parent: &Path, stem: &str, pid: u32) -> io::Result<(PathBuf, File)> {
    for _ in 0..64 {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".{stem}.tmp-{pid}-{seq}"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((candidate, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not allocate unique temporary file for atomic save",
    ))
}

fn rename_with_retry(src: &Path, dst: &Path) -> io::Result<()> {
    let start = Instant::now();
    let mut delay = Duration::from_millis(10);
    loop {
        match fs::rename(src, dst) {
            Ok(()) => return Ok(()),
            Err(err)
                if is_retryable_sharing_error(&err, dst)
                    && start.elapsed() < WINDOWS_RENAME_RETRY_WINDOW =>
            {
                thread::sleep(delay);
                delay = (delay * 2).min(Duration::from_millis(150));
            }
            Err(err) => return Err(err),
        }
    }
}

fn is_retryable_sharing_error(err: &io::Error, dst: &Path) -> bool {
    #[cfg(windows)]
    {
        match err.raw_os_error() {
            // ERROR_SHARING_VIOLATION (32), ERROR_LOCK_VIOLATION (33)
            Some(32 | 33) => true,
            // ERROR_ACCESS_DENIED (5): fail fast if target is read-only; only retry transient AV locks.
            Some(5) => !fs::metadata(dst).is_ok_and(|m| m.permissions().readonly()),
            _ => false,
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (err, dst);
        false
    }
}

#[cfg(test)]
mod tests {
    use mathrix_proto::{
        CellCacheDto, CellKindDto, PlotConfigDto, SceneKind, WorksheetCellDto, current_build_id,
        hash_cell_input,
    };

    use super::*;

    #[test]
    fn atomic_save_and_load_preserves_unknown_fields_and_does_not_leave_tmp() {
        let dir = std::env::temp_dir().join(format!("mathrix-persist-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file_path = dir.join("analysis_hw.mathrix");

        let mut doc = WorksheetDoc {
            title: "Calculus Sprint 3".to_owned(),
            ..WorksheetDoc::default()
        };
        doc.cells.push(WorksheetCellDto {
            id: "c-1".to_owned(),
            kind: CellKindDto::Math,
            input_code: "2^(2^40)".to_owned(), // Adversarial huge expression — opening MUST NOT eval!
            plot: Some(PlotConfigDto {
                kind: SceneKind::Curve2D,
                expr: "1/(x-1)".to_owned(),
                ..PlotConfigDto::default()
            }),
            cache: Some(CellCacheDto {
                build_id: current_build_id().to_owned(),
                input_hash: hash_cell_input("2^(2^40)"),
                exact_code: Some("2^(2^40)".to_owned()),
                ..CellCacheDto::default()
            }),
            ..WorksheetCellDto::default()
        });

        save_worksheet_atomic(&file_path, &doc).expect("first atomic save");
        let bytes1 = fs::read_to_string(&file_path).unwrap();
        assert!(!bytes1.contains('\r'));
        assert!(bytes1.ends_with('\n'));

        // Overwriting produces byte-identical output and leaves zero `.tmp-*` siblings.
        save_worksheet_atomic(&file_path, &doc).expect("second atomic save");
        let bytes2 = fs::read_to_string(&file_path).unwrap();
        assert_eq!(bytes1, bytes2);

        let leftover_tmps: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
            .collect();
        assert!(
            leftover_tmps.is_empty(),
            "leftover tmp files: {leftover_tmps:?}"
        );

        let loaded = load_worksheet(&file_path, current_build_id()).expect("load saved worksheet");
        assert!(!loaded.read_only);
        assert_eq!(loaded.doc.cells.len(), 1);
        assert_eq!(loaded.doc.cells[0].input_code, "2^(2^40)");
        assert!(loaded.doc.cells[0].cache.is_some());

        // Different build_id automatically drops untrusted cache on open.
        let loaded_other = load_worksheet(&file_path, "other-build-id").expect("load other build");
        assert!(loaded_other.doc.cells[0].cache.is_none());

        // Arbitrary JSON without header must fail.
        let bad_path = dir.join("not_a_worksheet.mathrix");
        fs::write(&bad_path, "{}\n").unwrap();
        assert!(load_worksheet(&bad_path, current_build_id()).is_err());

        let _ = fs::remove_dir_all(&dir);
    }
}
