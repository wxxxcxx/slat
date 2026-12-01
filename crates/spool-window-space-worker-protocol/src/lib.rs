#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Private one-shot wire contract shared by the WindowServer worker and its supervisor.

use serde::{Deserialize, Serialize};

pub const WORKER_ARGUMENT: &str = "__spool-window-space-worker-v1";
pub const PROTOCOL_VERSION: u32 = 1;
pub const MAX_PROTOCOL_BYTES: usize = 64 * 1024;
pub const MAX_WINDOW_BATCH: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerRequest {
    pub version: u32,
    pub space: u64,
    pub windows: Vec<u32>,
}

impl WorkerRequest {
    pub fn new(space: u64, windows: Vec<u32>) -> Result<Self, String> {
        if windows.is_empty() {
            return Err("window batch is empty".into());
        }
        if windows.len() > MAX_WINDOW_BATCH {
            return Err(format!(
                "window batch exceeds {MAX_WINDOW_BATCH} identifiers"
            ));
        }
        Ok(Self {
            version: PROTOCOL_VERSION,
            space,
            windows,
        })
    }

    pub fn encode(&self) -> Result<Vec<u8>, String> {
        encode_frame(self)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        let request: Self = decode_frame(bytes)?;
        if request.version != PROTOCOL_VERSION {
            return Err("worker protocol version is unsupported".into());
        }
        if request.windows.is_empty() || request.windows.len() > MAX_WINDOW_BATCH {
            return Err("worker window batch is invalid".into());
        }
        Ok(request)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerReply {
    pub version: u32,
    #[serde(flatten)]
    pub event: WorkerEvent,
}

impl WorkerReply {
    pub fn new(event: WorkerEvent) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            event,
        }
    }

    pub fn encode(&self) -> Result<Vec<u8>, String> {
        encode_frame(self)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        let reply: Self = decode_frame(bytes)?;
        if reply.version != PROTOCOL_VERSION {
            return Err("worker protocol version is unsupported".into());
        }
        Ok(reply)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum WorkerEvent {
    Started,
    Dispatched,
    Unsupported {
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    Failed {
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerOutcome {
    Dispatched,
    Unsupported,
    Failed,
    Indeterminate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WorkerPhase {
    AwaitingStart,
    Started,
    Dispatched,
    Unsupported,
    Failed,
    Indeterminate,
}

pub struct WorkerState {
    phase: WorkerPhase,
    started_seen: bool,
    protocol_valid: bool,
}

impl Default for WorkerState {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkerState {
    pub fn new() -> Self {
        Self {
            phase: WorkerPhase::AwaitingStart,
            started_seen: false,
            protocol_valid: true,
        }
    }

    pub fn apply(&mut self, event: WorkerEvent) -> Result<(), String> {
        let next = match (&self.phase, &event) {
            (WorkerPhase::AwaitingStart, WorkerEvent::Started) => WorkerPhase::Started,
            (WorkerPhase::Started, WorkerEvent::Dispatched) => WorkerPhase::Dispatched,
            (WorkerPhase::AwaitingStart, WorkerEvent::Unsupported { .. }) => {
                WorkerPhase::Unsupported
            }
            (WorkerPhase::AwaitingStart, WorkerEvent::Failed { .. }) => WorkerPhase::Failed,
            _ => {
                self.reject_protocol();
                return Err("worker event sequence is invalid".into());
            }
        };
        if next == WorkerPhase::Started {
            self.started_seen = true;
        }
        self.phase = next;
        Ok(())
    }

    pub fn reject_protocol(&mut self) {
        self.protocol_valid = false;
        if self.started_seen {
            self.phase = WorkerPhase::Indeterminate;
        }
    }

    pub fn finish(&self, status_success: bool) -> WorkerOutcome {
        if !self.protocol_valid {
            return if self.started_seen {
                WorkerOutcome::Indeterminate
            } else {
                WorkerOutcome::Failed
            };
        }
        match self.phase {
            WorkerPhase::Dispatched => WorkerOutcome::Dispatched,
            WorkerPhase::Unsupported if status_success => WorkerOutcome::Unsupported,
            WorkerPhase::Started | WorkerPhase::Indeterminate => WorkerOutcome::Indeterminate,
            WorkerPhase::AwaitingStart | WorkerPhase::Unsupported | WorkerPhase::Failed => {
                WorkerOutcome::Failed
            }
        }
    }
}

fn encode_frame<T: Serialize>(value: &T) -> Result<Vec<u8>, String> {
    let mut bytes =
        serde_json::to_vec(value).map_err(|error| format!("encode worker frame: {error}"))?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn decode_frame<T: for<'de> Deserialize<'de>>(bytes: &[u8]) -> Result<T, String> {
    if bytes.len() > MAX_PROTOCOL_BYTES {
        return Err("worker protocol frame exceeds protocol limit".into());
    }
    let mut lines = bytes
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty());
    let line = lines
        .next()
        .ok_or_else(|| "worker protocol frame is empty".to_string())?;
    if lines.next().is_some() {
        return Err("worker protocol has multiple frames".into());
    }
    serde_json::from_slice(line).map_err(|_| "worker protocol frame is malformed".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_events_keep_the_v1_wire_names() {
        let started = WorkerReply::new(WorkerEvent::Started).encode().unwrap();
        let failed = WorkerReply::new(WorkerEvent::Failed {
            reason: Some("prepare failed".into()),
        })
        .encode()
        .unwrap();

        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&started).unwrap(),
            serde_json::json!({"version": 1, "event": "started"})
        );
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&failed).unwrap(),
            serde_json::json!({
                "version": 1,
                "event": "failed",
                "reason": "prepare failed"
            })
        );
    }

    #[test]
    fn worker_request_round_trips_the_v1_wire_shape() {
        let request = WorkerRequest::new(8, vec![41, 7, 99]).unwrap();

        let bytes = request.encode().unwrap();
        let decoded = WorkerRequest::decode(&bytes).unwrap();

        assert_eq!(decoded, request);
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
            serde_json::json!({"version": 1, "space": 8, "windows": [41, 7, 99]})
        );
    }

    #[test]
    fn started_then_failed_is_indeterminate() {
        let mut state = WorkerState::new();
        state.apply(WorkerEvent::Started).unwrap();

        assert!(
            state
                .apply(WorkerEvent::Failed {
                    reason: Some("late failure".into()),
                })
                .is_err()
        );
        assert_eq!(state.finish(true), WorkerOutcome::Indeterminate);
    }
}
