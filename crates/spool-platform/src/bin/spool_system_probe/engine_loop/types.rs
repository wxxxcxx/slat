use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Duration;

pub(super) const ENGINE_LOOP_CASE_ID: &str = "RM-PERF-003";
pub(super) const ENGINE_LOOP_ARTIFACT: &str = "engine-loop-diagnostics.json";
pub(super) const ENGINE_LOOP_PROFILE_SECONDS: &str = "1";
pub(super) const ENGINE_LOOP_STALL_MILLISECONDS: u64 = 40;
pub(super) const IME_FIXTURE_INVENTORY_ATTEMPTS: usize = 3;
pub(super) const IME_FIXTURE_INVENTORY_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct EngineLoopMetrics {
    pub(super) target_hz: u32,
    pub(super) actual_hz: f64,
    pub(super) completed_loops: u64,
    pub(super) overrun_loops: u64,
    pub(super) last_frame_milliseconds: f64,
    pub(super) max_frame_milliseconds: f64,
    #[serde(default)]
    pub(super) max_frame_milliseconds_scope: String,
    #[serde(default)]
    pub(super) dirty_reason_counts: BTreeMap<String, u64>,
    #[serde(default)]
    pub(super) completed_reconciles: u64,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct StatusSnapshot {
    pub(super) label: String,
    pub(super) elapsed_seconds: f64,
    pub(super) metrics: EngineLoopMetrics,
    pub(super) raw_response: String,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct CpuUsage {
    pub(super) process: String,
    pub(super) pid: i32,
    pub(super) wall_seconds: f64,
    pub(super) cpu_seconds: f64,
    pub(super) percent: f64,
    pub(super) start_raw: String,
    pub(super) end_raw: String,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct ProfileArtifact {
    pub(super) command: String,
    pub(super) path: String,
    pub(super) stderr_path: String,
    pub(super) size_bytes: u64,
    pub(super) exit_code: i32,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct ScenarioReport {
    pub(super) name: String,
    pub(super) duration_seconds: f64,
    pub(super) completed_loops_delta: u64,
    pub(super) overrun_loops_delta: u64,
    pub(super) interval_actual_hz: f64,
    pub(super) status_before: StatusSnapshot,
    pub(super) status_after: StatusSnapshot,
    pub(super) daemon_cpu: CpuUsage,
    pub(super) window_server_cpu: CpuUsage,
    pub(super) profile: ProfileArtifact,
    pub(super) completed_reconciles_delta: u64,
    pub(super) dirty_reason_counts_delta: BTreeMap<String, u64>,
    pub(super) window_appeared_delta: u64,
    pub(super) window_vanished_delta: u64,
    pub(super) last_frame_milliseconds_after: f64,
    pub(super) max_frame_milliseconds_after: f64,
    pub(super) max_frame_milliseconds_growth: f64,
    pub(super) max_frame_milliseconds_scope: &'static str,
    pub(super) notes: String,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct EngineLoopDiagnostics {
    pub(super) schema: &'static str,
    pub(super) case_id: &'static str,
    pub(super) window_ids: Vec<u32>,
    pub(super) normal_config: &'static str,
    pub(super) idle: ScenarioReport,
    pub(super) real_drag: ScenarioReport,
    pub(super) ime_auxiliary: ScenarioReport,
    pub(super) overrun_injection: ScenarioReport,
    pub(super) window_server_baseline_after_daemon_stop: CpuUsage,
    pub(super) release_build_stall_injection: &'static str,
    pub(super) screenshot: String,
    pub(super) artifact: String,
}
