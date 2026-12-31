use super::probe::{
    RECONCILE_CONVERGENCE_INTERVAL, RECONCILE_CONVERGENCE_POLLS, RECONCILE_RPC_TIMEOUT,
    RECONCILE_START_TIMEOUT,
};
use super::space::helper_space_membership;
use crate::focus_floating_probes::frame_matches;
use crate::restore_probes::send_probe_rpc;
use crate::*;

/// The two finished statuses a Manual Reconcile may report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ManualReconcileReply {
    /// The pass finished its membership reads inside the request.
    Ran,
    /// The pass could not read membership facts and left a retry mark. The
    /// next engine loop finishes it, so the request is not complete yet.
    Retrying,
}

impl ManualReconcileReply {
    pub(super) fn parse(response: &serde_json::Value, label: &str) -> Result<Self, ProbeFailure> {
        match response["data"]["status"].as_str() {
            Some("ran") => Ok(Self::Ran),
            Some("retrying") => Ok(Self::Retrying),
            other => Err(ProbeFailure::Failed(format!(
                "{label} Manual Reconcile returned {other:?} instead of ran or retrying: {response}"
            ))),
        }
    }

    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Ran => "ran",
            Self::Retrying => "retrying",
        }
    }

    pub(super) const fn is_retrying(self) -> bool {
        matches!(self, Self::Retrying)
    }
}

/// One live sample of the facts that decide whether a request has finished.
#[derive(Debug)]
pub(super) struct ReconcileObservation {
    pub(super) status: serde_json::Value,
    pub(super) completed_reconciles: u64,
    pub(super) frame: Rect,
}

impl ReconcileObservation {
    /// A request is finished only when a later reconcile actually completed
    /// *and* the live frame reached the target. The count alone is not enough:
    /// a `retrying` reply leaves the drift in place, and the engine loop
    /// increments the count before its pass can fail again. The frame alone is
    /// not enough either: the second request has no drift to fix.
    pub(super) fn converged(&self, completed_before: u64, target: Rect) -> bool {
        self.completed_reconciles > completed_before && frame_matches(self.frame, target)
    }
}

/// Poll the completed-reconcile count and the live frame until both say the
/// request finished, or the poll budget runs out.
pub(super) fn poll_until_reconcile_converged(
    label: &str,
    completed_before: u64,
    target: Rect,
    polls: usize,
    interval: Duration,
    mut observe: impl FnMut() -> Result<ReconcileObservation, ProbeFailure>,
) -> Result<ReconcileObservation, ProbeFailure> {
    let polls = polls.max(1);
    let mut last = None;
    for poll in 0..polls {
        let observation = observe()?;
        if observation.converged(completed_before, target) {
            return Ok(observation);
        }
        last = Some(observation);
        if poll + 1 < polls {
            thread::sleep(interval);
        }
    }
    let last = last.expect("the poll budget is clamped to at least one");
    Err(ProbeFailure::Failed(format!(
        "{label} did not converge within {} polls (~{}ms): completedReconciles {completed_before} -> {}, \
         frame {:.0}x{:.0} at {:.0},{:.0}, target {:.0}x{:.0} at {:.0},{:.0}, status {}",
        polls,
        (polls as u64) * interval.as_millis() as u64,
        last.completed_reconciles,
        last.frame.size.width,
        last.frame.size.height,
        last.frame.origin.x,
        last.frame.origin.y,
        target.size.width,
        target.size.height,
        target.origin.x,
        target.origin.y,
        last.status
    )))
}

pub(super) fn wait_for_reconcile_convergence(
    desktop: &SystemDesktop,
    socket: &Path,
    window_id: WindowId,
    target: Rect,
    completed_before: u64,
    label: &str,
) -> Result<ReconcileObservation, ProbeFailure> {
    poll_until_reconcile_converged(
        label,
        completed_before,
        target,
        RECONCILE_CONVERGENCE_POLLS,
        RECONCILE_CONVERGENCE_INTERVAL,
        || {
            let status = query_rpc(socket, "reconcile-status-convergence", "status")?;
            Ok(ReconcileObservation {
                completed_reconciles: completed_reconciles(&status)?,
                frame: observed_frame(desktop, window_id, label)?,
                status,
            })
        },
    )
}

/// How the probe confirmed that the deliberate drift write took effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DriftEvidence {
    /// The live frame was sampled away from the target before the continuous
    /// convergence engine put it back.
    ObservedFrame,
    /// The convergence engine corrected the write before the next frame
    /// sample; the daemon still recorded the move/resize fact.
    WindowFact,
}

impl DriftEvidence {
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::ObservedFrame => "observed-frame",
            Self::WindowFact => "window-fact",
        }
    }
}

fn moved_or_resized_count(status: &serde_json::Value) -> u64 {
    let Some(counts) = status["data"]["engineLoop"]["dirtyReasonCounts"].as_object() else {
        return 0;
    };
    counts
        .get("windowMoved")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0)
        + counts
            .get("windowResized")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0)
}

/// Wait until the drift write either left the target frame or produced a
/// WindowMoved/WindowResized fact. The convergence engine may correct the
/// drift on the very next tick before a 50 ms frame poll can see it, so the
/// fact counter is accepted as proof that the write reached the daemon.
pub(super) fn wait_for_drift_evidence(
    desktop: &SystemDesktop,
    socket: &Path,
    window_id: WindowId,
    target: Rect,
    before_status: &serde_json::Value,
) -> Result<DriftEvidence, ProbeFailure> {
    let before_facts = moved_or_resized_count(before_status);
    let mut last_frame = None;
    let mut last_status = None;
    for poll in 0..RECONCILE_CONVERGENCE_POLLS {
        let frame = observed_frame(desktop, window_id, "ManualReconcile drift")?;
        if !frame_matches(frame, target) {
            return Ok(DriftEvidence::ObservedFrame);
        }
        let status = query_rpc(socket, "reconcile-status-drift", "status")?;
        if moved_or_resized_count(&status) > before_facts {
            return Ok(DriftEvidence::WindowFact);
        }
        last_frame = Some(frame);
        last_status = Some(status);
        if poll + 1 < RECONCILE_CONVERGENCE_POLLS {
            thread::sleep(RECONCILE_CONVERGENCE_INTERVAL);
        }
    }
    Err(ProbeFailure::Failed(format!(
        "ManualReconcile drift write neither left the target frame {target:?} nor produced a \
         WindowMoved/WindowResized fact: last frame {last_frame:?}, status {last_status:?}"
    )))
}

pub(super) fn wait_for_initial_reconcile(socket: &Path) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + RECONCILE_START_TIMEOUT;
    loop {
        let status = query_rpc(socket, "reconcile-status-start", "status")?;
        if status["data"]["engineLoop"]["completedReconciles"]
            .as_u64()
            .is_some_and(|count| count > 0)
        {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(ProbeFailure::Failed(format!(
                "daemon did not complete its initial reconcile: {status}"
            )));
        }
        thread::sleep(Duration::from_millis(50));
    }
}

pub(super) fn wait_for_reconcile_quiescence(
    socket: &Path,
    stable_for: Duration,
) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + RECONCILE_START_TIMEOUT;
    let initial =
        completed_reconciles(&query_rpc(socket, "reconcile-status-quiescent", "status")?)?;
    let mut last_count = initial;
    let mut stable_since = Instant::now();
    while Instant::now() < deadline {
        thread::sleep(Duration::from_millis(50));
        let current =
            completed_reconciles(&query_rpc(socket, "reconcile-status-quiescent", "status")?)?;
        if current != last_count {
            last_count = current;
            stable_since = Instant::now();
        } else if stable_since.elapsed() >= stable_for {
            return Ok(());
        }
    }
    Err(ProbeFailure::Failed(format!(
        "daemon reconciles did not remain quiescent for {stable_for:?}"
    )))
}

pub(super) fn wait_for_chain(
    desktop: &SystemDesktop,
    socket: &Path,
    window_ids: &[WindowId],
) -> Result<serde_json::Value, ProbeFailure> {
    let deadline = Instant::now() + RECONCILE_START_TIMEOUT;
    loop {
        let tree = query_rpc(socket, "reconcile-tree-before", "tree")?;
        if window_ids
            .iter()
            .all(|window_id| json_contains_window_id(&tree["data"], &window_id.0.to_string()))
        {
            return Ok(tree);
        }
        if Instant::now() >= deadline {
            // A helper left in another Space looks identical to a daemon that
            // never adopted it; name the Space facts so the next reader can
            // tell the precondition apart from an adoption defect.
            let membership = helper_space_membership(desktop, window_ids).unwrap_or_default();
            let active = desktop.active_space().ok().flatten();
            return Err(ProbeFailure::Failed(format!(
                "daemon never adopted reconcile helper windows: {tree}; \
                 active space: {active:?}; helper spaces: {membership:?}"
            )));
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn frame_is_within_display(desktop: &SystemDesktop, frame: Rect) -> bool {
    desktop.displays().is_ok_and(|displays| {
        displays.iter().any(|display| {
            let bounds = display.frame;
            frame.origin.x >= bounds.origin.x
                && frame.origin.y >= bounds.origin.y
                && frame.origin.x + frame.size.width <= bounds.origin.x + bounds.size.width
                && frame.origin.y + frame.size.height <= bounds.origin.y + bounds.size.height
        })
    })
}

pub(super) fn wait_for_stable_frame(
    desktop: &SystemDesktop,
    window_id: WindowId,
    rejected_frame: Option<Rect>,
    timeout: Duration,
) -> Result<Rect, ProbeFailure> {
    let deadline = Instant::now() + timeout;
    let mut previous = None;
    let mut stable_samples = 0;
    loop {
        let frame = observed_frame(desktop, window_id, "ManualReconcile target")?;
        let on_display = frame_is_within_display(desktop, frame);
        if on_display && rejected_frame != Some(frame) && previous == Some(frame) {
            stable_samples += 1;
            if stable_samples >= 2 {
                return Ok(frame);
            }
        } else {
            previous = on_display.then_some(frame);
            stable_samples = 0;
        }
        if Instant::now() >= deadline {
            return Err(ProbeFailure::Failed(format!(
                "reconcile helper frame did not settle before timeout: {frame:?}"
            )));
        }
        thread::sleep(Duration::from_millis(50));
    }
}

pub(super) fn query_rpc(
    socket: &Path,
    id: &str,
    method: &str,
) -> Result<serde_json::Value, ProbeFailure> {
    let payload = format!(r#"{{"id":"{id}","method":"{method}"}}"#);
    let response = send_probe_rpc(socket, &payload, RECONCILE_RPC_TIMEOUT)?;
    let value: serde_json::Value = serde_json::from_str(&response).map_err(|error| {
        ProbeFailure::Failed(format!(
            "{method} RPC returned malformed JSON: {error}: {response}"
        ))
    })?;
    if value["success"].as_bool() != Some(true) {
        return Err(ProbeFailure::Failed(format!(
            "{method} RPC failed: {response}"
        )));
    }
    Ok(value)
}

pub(super) fn query_layout(
    socket: &Path,
    id: &str,
    params: serde_json::Value,
) -> Result<serde_json::Value, ProbeFailure> {
    let payload = serde_json::json!({"id": id, "method": "layout", "params": params}).to_string();
    let response = send_probe_rpc(socket, &payload, RECONCILE_RPC_TIMEOUT)?;
    let value: serde_json::Value = serde_json::from_str(&response).map_err(|error| {
        ProbeFailure::Failed(format!(
            "layout RPC returned malformed JSON: {error}: {response}"
        ))
    })?;
    if value["success"].as_bool() != Some(true) {
        return Err(ProbeFailure::Failed(format!(
            "layout RPC failed: {response}"
        )));
    }
    Ok(value)
}

pub(super) fn completed_reconciles(status: &serde_json::Value) -> Result<u64, ProbeFailure> {
    status["data"]["engineLoop"]["completedReconciles"]
        .as_u64()
        .ok_or_else(|| {
            ProbeFailure::Failed(format!(
                "status omitted numeric engineLoop.completedReconciles: {status}"
            ))
        })
}

pub(super) fn json_contains_window_id(value: &serde_json::Value, window_id: &str) -> bool {
    match value {
        serde_json::Value::Object(object) => object.iter().any(|(key, value)| {
            (key == "windowId" && value.as_str() == Some(window_id))
                || json_contains_window_id(value, window_id)
        }),
        serde_json::Value::Array(values) => values
            .iter()
            .any(|value| json_contains_window_id(value, window_id)),
        _ => false,
    }
}

pub(super) fn current_tree_window_order(
    tree: &serde_json::Value,
) -> Result<Vec<WindowId>, ProbeFailure> {
    let root = tree["data"]["spaces"]
        .as_array()
        .and_then(|spaces| {
            spaces
                .iter()
                .find(|space| space["current"].as_bool() == Some(true))
        })
        .and_then(|space| space["tree"].as_object())
        .ok_or_else(|| {
            ProbeFailure::Failed(format!(
                "reconcile probe tree omitted the current Window Chain: {tree}"
            ))
        })?;
    let mut order = Vec::new();
    collect_tree_window_order(root, &mut order)?;
    Ok(order)
}

fn collect_tree_window_order(
    node: &serde_json::Map<String, serde_json::Value>,
    order: &mut Vec<WindowId>,
) -> Result<(), ProbeFailure> {
    if node.get("kind").and_then(serde_json::Value::as_str) == Some("leaf") {
        let window_id = node
            .get("windowId")
            .and_then(serde_json::Value::as_str)
            .and_then(|window_id| window_id.parse().ok())
            .map(WindowId)
            .ok_or_else(|| ProbeFailure::Failed("Window Chain leaf omitted windowId".into()))?;
        order.push(window_id);
        return Ok(());
    }
    let children = node
        .get("children")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| ProbeFailure::Failed("Window Chain split omitted children".into()))?;
    for child in children {
        let child = child
            .as_object()
            .ok_or_else(|| ProbeFailure::Failed("Window Chain child was not an object".into()))?;
        collect_tree_window_order(child, order)?;
    }
    Ok(())
}
