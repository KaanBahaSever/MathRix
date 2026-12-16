//! Bounded multi-turn session manager for `mathrix-mcp` (`04-external-ai-mcp-ipc.md §3`).
//!
//! Invariants:
//! - Stateless by default when `session_id` is omitted.
//! - Capped at [`MAX_SESSIONS`] (16) concurrent sessions with 30-minute idle LRU eviction.
//! - Each session is strictly bounded in definition count, assumption count, and total serialized
//!   journal bytes so a client cannot OOM the server or exceed IPC frame limits.
//! - Stores only lightweight [`SessionLogDto`] journals (definitions + assumptions), never
//!   heavy computed values.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use mathrix_proto::SessionLogDto;

/// Maximum concurrent stateful MCP sessions (`04-external-ai-mcp-ipc.md §3`).
pub const MAX_SESSIONS: usize = 16;

/// Maximum symbolic definitions permitted in a single session.
pub const MAX_DEFINITIONS_PER_SESSION: usize = 64;

/// Maximum symbolic assumptions permitted in a single session.
pub const MAX_ASSUMPTIONS_PER_SESSION: usize = 64;

/// Maximum total UTF-8 byte budget of definitions + assumptions inside one session (64 `KiB`).
pub const MAX_SESSION_BYTES: usize = 64 * 1024;

/// Maximum byte length of a `session_id` key.
pub const MAX_SESSION_ID_BYTES: usize = 128;

/// Idle duration after which an inactive session is evicted (30 minutes).
pub const SESSION_IDLE_TIMEOUT: Duration = Duration::from_secs(30 * 60);

#[derive(Clone, Debug)]
struct SessionEntry {
    log: SessionLogDto,
    last_used: Instant,
}

impl SessionEntry {
    fn total_bytes(&self) -> usize {
        let def_bytes: usize = self
            .log
            .definitions
            .iter()
            .map(|(k, v)| k.len().saturating_add(v.len()))
            .sum();
        let assump_bytes: usize = self.log.assumptions.iter().map(String::len).sum();
        def_bytes.saturating_add(assump_bytes)
    }
}

/// Manages isolated multi-turn [`SessionLogDto`] instances keyed by `session_id`.
#[derive(Debug, Default)]
pub struct SessionManager {
    sessions: HashMap<String, SessionEntry>,
    next_id: u64,
}

impl SessionManager {
    /// Creates an empty session manager.
    pub fn new() -> Self {
        Self::default()
    }

    /// Evicts sessions idle for longer than [`SESSION_IDLE_TIMEOUT`].
    pub fn evict_expired(&mut self) {
        let now = Instant::now();
        self.sessions
            .retain(|_, entry| now.duration_since(entry.last_used) < SESSION_IDLE_TIMEOUT);
    }

    /// Creates a new named or auto-numbered session, evicting the least-recently-used session if
    /// already at [`MAX_SESSIONS`].
    pub fn create(
        &mut self,
        requested_id: Option<&str>,
    ) -> Result<(String, SessionLogDto), String> {
        self.evict_expired();
        let id = if let Some(custom) = requested_id.map(str::trim).filter(|s| !s.is_empty()) {
            if custom.len() > MAX_SESSION_ID_BYTES {
                return Err(format!(
                    "session_id exceeds maximum length of {MAX_SESSION_ID_BYTES} bytes"
                ));
            }
            custom.to_owned()
        } else {
            self.next_id += 1;
            format!("sess-{}", self.next_id)
        };
        if !self.sessions.contains_key(&id) && self.sessions.len() >= MAX_SESSIONS {
            self.evict_lru();
        }
        let log = SessionLogDto {
            session_rev: 1,
            ..SessionLogDto::default()
        };
        self.sessions.insert(
            id.clone(),
            SessionEntry {
                log: log.clone(),
                last_used: Instant::now(),
            },
        );
        Ok((id, log))
    }

    /// Returns a cloned snapshot of the session's [`SessionLogDto`], refreshing its LRU timestamp.
    pub fn get(&mut self, session_id: &str) -> Option<SessionLogDto> {
        self.evict_expired();
        let entry = self.sessions.get_mut(session_id)?;
        entry.last_used = Instant::now();
        Some(entry.log.clone())
    }

    /// Defines or updates `name = expr` in `session_id` (creating the session if it doesn't exist).
    pub fn define(
        &mut self,
        session_id: &str,
        name: &str,
        expr: &str,
    ) -> Result<SessionLogDto, String> {
        if session_id.len() > MAX_SESSION_ID_BYTES {
            return Err(format!(
                "session_id exceeds maximum length of {MAX_SESSION_ID_BYTES} bytes"
            ));
        }
        let entry = self.get_or_create_entry(session_id);
        let existing_idx = entry.log.definitions.iter().position(|(k, _)| k == name);
        let current_bytes = entry.total_bytes();
        let delta_bytes = if let Some(idx) = existing_idx {
            let old_len = entry.log.definitions[idx].1.len();
            expr.len().saturating_sub(old_len)
        } else {
            if entry.log.definitions.len() >= MAX_DEFINITIONS_PER_SESSION {
                return Err(format!(
                    "session `{session_id}` reached maximum of {MAX_DEFINITIONS_PER_SESSION} definitions"
                ));
            }
            name.len().saturating_add(expr.len())
        };
        if current_bytes.saturating_add(delta_bytes) > MAX_SESSION_BYTES {
            return Err(format!(
                "session `{session_id}` exceeds maximum journal size of {MAX_SESSION_BYTES} bytes"
            ));
        }

        if let Some(idx) = existing_idx {
            expr.clone_into(&mut entry.log.definitions[idx].1);
        } else {
            entry
                .log
                .definitions
                .push((name.to_owned(), expr.to_owned()));
        }
        entry.log.session_rev = entry.log.session_rev.saturating_add(1);
        entry.last_used = Instant::now();
        Ok(entry.log.clone())
    }

    /// Removes a previously defined symbol from `session_id`.
    pub fn undefine(&mut self, session_id: &str, name: &str) -> Option<SessionLogDto> {
        self.evict_expired();
        let entry = self.sessions.get_mut(session_id)?;
        let before = entry.log.definitions.len();
        entry.log.definitions.retain(|(k, _)| k != name);
        if entry.log.definitions.len() != before {
            entry.log.session_rev = entry.log.session_rev.saturating_add(1);
        }
        entry.last_used = Instant::now();
        Some(entry.log.clone())
    }

    /// Adds a symbolic assumption (e.g. `"x > 0"`) to `session_id`.
    pub fn assume(&mut self, session_id: &str, assumption: &str) -> Result<SessionLogDto, String> {
        if session_id.len() > MAX_SESSION_ID_BYTES {
            return Err(format!(
                "session_id exceeds maximum length of {MAX_SESSION_ID_BYTES} bytes"
            ));
        }
        let entry = self.get_or_create_entry(session_id);
        if !entry.log.assumptions.iter().any(|a| a == assumption) {
            if entry.log.assumptions.len() >= MAX_ASSUMPTIONS_PER_SESSION {
                return Err(format!(
                    "session `{session_id}` reached maximum of {MAX_ASSUMPTIONS_PER_SESSION} assumptions"
                ));
            }
            if entry.total_bytes().saturating_add(assumption.len()) > MAX_SESSION_BYTES {
                return Err(format!(
                    "session `{session_id}` exceeds maximum journal size of {MAX_SESSION_BYTES} bytes"
                ));
            }
            entry.log.assumptions.push(assumption.to_owned());
            entry.log.session_rev = entry.log.session_rev.saturating_add(1);
        }
        entry.last_used = Instant::now();
        Ok(entry.log.clone())
    }

    /// Resets definitions and assumptions in `session_id` while incrementing `session_rev`.
    pub fn reset(&mut self, session_id: &str) -> Result<SessionLogDto, String> {
        if session_id.len() > MAX_SESSION_ID_BYTES {
            return Err(format!(
                "session_id exceeds maximum length of {MAX_SESSION_ID_BYTES} bytes"
            ));
        }
        let entry = self.get_or_create_entry(session_id);
        entry.log.definitions.clear();
        entry.log.assumptions.clear();
        entry.log.session_rev = entry.log.session_rev.saturating_add(1);
        entry.last_used = Instant::now();
        Ok(entry.log.clone())
    }

    /// Closes and removes `session_id`, returning `true` if it existed.
    pub fn close(&mut self, session_id: &str) -> bool {
        self.sessions.remove(session_id).is_some()
    }

    /// Lists all active `(session_id, SessionLogDto)` pairs in deterministic sorted order.
    pub fn list(&mut self) -> Vec<(String, SessionLogDto)> {
        self.evict_expired();
        let mut out: Vec<(String, SessionLogDto)> = self
            .sessions
            .iter()
            .map(|(k, v)| (k.clone(), v.log.clone()))
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    fn get_or_create_entry(&mut self, session_id: &str) -> &mut SessionEntry {
        self.evict_expired();
        if !self.sessions.contains_key(session_id) {
            if self.sessions.len() >= MAX_SESSIONS {
                self.evict_lru();
            }
            self.sessions.insert(
                session_id.to_owned(),
                SessionEntry {
                    log: SessionLogDto {
                        session_rev: 1,
                        ..SessionLogDto::default()
                    },
                    last_used: Instant::now(),
                },
            );
        }
        self.sessions
            .get_mut(session_id)
            .expect("session was just inserted")
    }

    fn evict_lru(&mut self) {
        if let Some(oldest_key) = self
            .sessions
            .iter()
            .min_by_key(|(_, v)| v.last_used)
            .map(|(k, _)| k.clone())
        {
            self.sessions.remove(&oldest_key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_lifecycle_and_max_cap_lru() {
        let mut mgr = SessionManager::new();
        let (sid, _) = mgr.create(None).unwrap();
        let log1 = mgr.define(&sid, "k", "21").unwrap();
        assert_eq!(log1.definitions, vec![("k".to_owned(), "21".to_owned())]);
        let log2 = mgr.assume(&sid, "x > 0").unwrap();
        assert_eq!(log2.assumptions, vec!["x > 0".to_owned()]);
        let log3 = mgr.undefine(&sid, "k").unwrap();
        assert!(log3.definitions.is_empty());
        let log4 = mgr.reset(&sid).unwrap();
        assert!(log4.assumptions.is_empty());
        assert!(mgr.close(&sid));
        assert!(!mgr.close(&sid));

        // Verify MAX_SESSIONS LRU cap.
        for i in 0..20 {
            mgr.create(Some(&format!("s-{i:02}"))).unwrap();
        }
        assert_eq!(mgr.list().len(), MAX_SESSIONS);

        // Verify per-session byte and definition count caps.
        let huge = "x".repeat(MAX_SESSION_BYTES + 1);
        assert!(mgr.define("s-19", "big", &huge).is_err());
        for i in 0..MAX_DEFINITIONS_PER_SESSION {
            mgr.define("s-19", &format!("v{i}"), "1").unwrap();
        }
        assert!(mgr.define("s-19", "overflow", "1").is_err());
    }
}
