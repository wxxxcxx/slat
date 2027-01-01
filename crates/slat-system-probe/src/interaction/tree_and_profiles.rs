use super::pointer::pump_main_loop;
use crate::restore_probes::{send_probe_rpc, wait_for_child_exit};
use crate::*;
use slat_core::DEFAULT_SLOT_RATIO;
use slat_platform_api::legacy::{SpaceId, WindowId};

pub(crate) fn stop_probe_daemon(socket: &Path, child: &mut std::process::Child) {
    let _ = send_probe_rpc(
        socket,
        r#"{"id":"handle-daemon-quit","method":"quit"}"#,
        Duration::from_secs(12),
    );
    let _ = wait_for_child_exit(child, Duration::from_secs(8));
    if child.try_wait().ok().flatten().is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

pub(crate) fn wait_for_daemon_responsive(
    socket: &Path,
    timeout: Duration,
) -> Result<(), ProbeFailure> {
    let deadline = Instant::now() + timeout;
    let mut consecutive = 0;
    let mut latencies = Vec::new();
    while Instant::now() < deadline {
        let started = Instant::now();
        let response = send_probe_rpc(
            socket,
            r#"{"id":"drag-responsiveness","method":"status"}"#,
            Duration::from_millis(500),
        );
        let elapsed = started.elapsed();
        if response.is_ok_and(|response| {
            response.contains(r#""success":true"#) && elapsed <= Duration::from_millis(75)
        }) {
            consecutive += 1;
            latencies.push(elapsed);
            if consecutive == 3 {
                let max_latency = latencies.iter().copied().max().unwrap_or_default();
                probe_log!("daemon_quiescent=pass probes:3 max_rpc_latency:{max_latency:?}");
                return Ok(());
            }
        } else {
            consecutive = 0;
        }
        pump_main_loop(Duration::from_millis(50));
    }
    Err(ProbeFailure::Failed(format!(
        "daemon did not become responsive within {timeout:?}"
    )))
}

pub(super) fn current_tree(response: &str) -> Option<serde_json::Value> {
    let value: serde_json::Value = serde_json::from_str(response).ok()?;
    value
        .get("data")?
        .get("spaces")?
        .as_array()?
        .iter()
        .find(|space| space.get("current").and_then(serde_json::Value::as_bool) == Some(true))?
        .get("tree")
        .cloned()
}

pub(crate) fn tree_window_ids(response: &str) -> Vec<WindowId> {
    fn visit(value: &serde_json::Value, windows: &mut Vec<WindowId>) {
        match value {
            serde_json::Value::Object(fields) => {
                if let Some(window_id) = fields
                    .get("windowId")
                    .and_then(serde_json::Value::as_str)
                    .and_then(|value| value.parse::<u32>().ok())
                    .map(WindowId)
                {
                    windows.push(window_id);
                }
                for value in fields.values() {
                    visit(value, windows);
                }
            }
            serde_json::Value::Array(values) => {
                for value in values {
                    visit(value, windows);
                }
            }
            _ => {}
        }
    }
    let mut windows = Vec::new();
    if let Some(tree) = current_tree(response) {
        visit(&tree, &mut windows);
    }
    windows
}

pub(crate) fn tree_ratios(response: &str) -> Vec<f64> {
    fn visit(value: &serde_json::Value, ratios: &mut Vec<f64>) {
        match value {
            serde_json::Value::Object(fields) => {
                if let Some(values) = fields.get("ratios").and_then(serde_json::Value::as_array) {
                    ratios.extend(values.iter().filter_map(serde_json::Value::as_f64));
                }
                for value in fields.values() {
                    visit(value, ratios);
                }
            }
            serde_json::Value::Array(values) => {
                for value in values {
                    visit(value, ratios);
                }
            }
            _ => {}
        }
    }
    let mut ratios = Vec::new();
    if let Ok(value) = serde_json::from_str(response) {
        visit(&value, &mut ratios);
    }
    ratios
}

pub(super) fn current_space_id(response: &str) -> Result<SpaceId, ProbeFailure> {
    let value: serde_json::Value = serde_json::from_str(response)
        .map_err(|error| ProbeFailure::Failed(format!("decode tree response: {error}")))?;
    value
        .get("data")
        .and_then(|data| data.get("spaces"))
        .and_then(serde_json::Value::as_array)
        .and_then(|spaces| {
            spaces.iter().find(|space| {
                space.get("current").and_then(serde_json::Value::as_bool) == Some(true)
            })
        })
        .and_then(|space| space.get("spaceId"))
        .and_then(serde_json::Value::as_str)
        .and_then(|space| space.parse::<u64>().ok())
        .map(SpaceId)
        .ok_or_else(|| ProbeFailure::Failed("tree response had no current SpaceId".into()))
}

/// The ratios the product has persisted for one Space, or `None` when it has
/// none.
///
/// The product never creates the store on its own: `SlotProfileStore::load`
/// reports "slot profile store missing; using defaults" for a missing file and
/// only a `save` writes it. A probe that requires the file to exist therefore
/// asserts behaviour the product does not have, so a missing store — or a
/// store without an entry for this Space — reads as `None`, the default
/// profile. Every other read or decode failure is missing evidence
/// (`UNVERIFIED`), never a pass and never a fabricated failure.
pub(super) fn persisted_profile_ratios(
    root: &Path,
    space: SpaceId,
) -> Result<Option<Vec<f64>>, ProbeFailure> {
    let path = root.join("profiles.json");
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(ProbeFailure::Unverified(format!(
                "read profile store {}: {error}",
                path.display()
            )));
        }
    };
    let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|error| {
        ProbeFailure::Unverified(format!("decode profile store {}: {error}", path.display()))
    })?;
    let Some(profiles) = value.get("spaces").and_then(serde_json::Value::as_object) else {
        return Err(ProbeFailure::Unverified(format!(
            "profile store {} had no spaces object",
            path.display()
        )));
    };
    let Some(ratios) = profiles
        .get(&space.0.to_string())
        .and_then(serde_json::Value::as_array)
    else {
        return Ok(None);
    };
    let ratios = ratios
        .iter()
        .map(|ratio| {
            ratio.as_f64().ok_or_else(|| {
                ProbeFailure::Unverified(format!(
                    "profile store {} had a non-numeric ratio for Space {space:?}",
                    path.display()
                ))
            })
        })
        .collect::<Result<Vec<f64>, ProbeFailure>>()?;
    Ok(Some(ratios))
}

/// The effective persisted profile for a chain of `slots` leaves: the stored
/// ratios, or the product's default (`DEFAULT_SLOT_RATIO` per Slot) when it has
/// never written a store. Comparing the effective profile keeps "unchanged"
/// meaningful whether or not the product materialised the default file.
pub(super) fn effective_profile_ratios(
    root: &Path,
    space: SpaceId,
    slots: usize,
) -> Result<Vec<f64>, ProbeFailure> {
    Ok(persisted_profile_ratios(root, space)?.unwrap_or_else(|| vec![DEFAULT_SLOT_RATIO; slots]))
}

/// The stored profile a lifecycle assertion requires; a missing store here is a
/// real failure because the step under test must have persisted it.
pub(super) fn required_profile_ratios(
    root: &Path,
    space: SpaceId,
    context: &str,
) -> Result<Vec<f64>, ProbeFailure> {
    persisted_profile_ratios(root, space)?.ok_or_else(|| {
        ProbeFailure::Failed(format!(
            "{context}: no persisted profile for Space {space:?} at {}",
            root.join("profiles.json").display()
        ))
    })
}

pub(super) fn rpc_response_succeeded(response: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(response)
        .ok()
        .and_then(|value| value.get("success").and_then(serde_json::Value::as_bool))
        == Some(true)
}

pub(super) fn profile_applied(response: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(response)
        .ok()
        .is_some_and(|value| {
            value.get("success").and_then(serde_json::Value::as_bool) == Some(true)
                && value
                    .get("data")
                    .and_then(|data| data.get("status"))
                    .and_then(serde_json::Value::as_str)
                    == Some("applied")
        })
}

pub(super) fn profile_outcome(response: &str, expected: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(response)
        .ok()
        .is_some_and(|value| {
            value.get("success").and_then(serde_json::Value::as_bool) == Some(true)
                && value
                    .get("data")
                    .and_then(|data| data.get("outcome"))
                    .and_then(serde_json::Value::as_str)
                    == Some(expected)
        })
}

pub(super) fn ratios_changed(before: &[f64], after: &[f64]) -> bool {
    before.len() == after.len()
        && before
            .iter()
            .zip(after)
            .any(|(before, after)| (before - after).abs() > 0.001)
}
