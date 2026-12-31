use super::super::{
    FocusedWindowSnapshot, RecentFocusedWindow, RefreshRequest, SnapshotCacheState, WindowSnapshot,
};
use slat_platform_api::legacy::{ProcessId, Window, WindowId};
use std::time::Duration;

pub(super) fn snapshot() -> WindowSnapshot {
    WindowSnapshot {
        captured_at: std::time::Instant::now(),
        request_id: 0,
        invalidation_epoch: 0,
        windows: Vec::new(),
        windows_by_id: Default::default(),
        facts_by_window: Default::default(),
        facts_read_seq: Default::default(),
        facts_age_by_window: Default::default(),
        errors_by_window: Default::default(),
        errors_by_pid: Default::default(),
        enumeration_gaps: Vec::new(),
        hidden_by_pid: Default::default(),
        bundle_ids_by_pid: Default::default(),
        focused: Ok(None),
        capture_error: None,
        inventory_elapsed: Duration::ZERO,
    }
}

pub(super) fn snapshot_with_recent_fact(
    window_id: WindowId,
    frame: slat_platform_api::legacy::Rect,
    full_screen: bool,
) -> WindowSnapshot {
    let mut snapshot = snapshot();
    snapshot.windows.push(Window {
        id: window_id,
        pid: ProcessId(1),
        app_name: None,
        layer: slat_platform_api::legacy::WindowLayer::Normal,
        is_on_screen: true,
        snapshot: None,
        cg_bounds: None,
    });
    snapshot
        .windows_by_id
        .insert(window_id, snapshot.windows[0].clone());
    snapshot.facts_by_window.insert(
        window_id,
        crate::accessibility::AXWindowFacts {
            frame: Some(frame),
            is_full_screen: full_screen,
            ..Default::default()
        },
    );
    snapshot
}

pub(super) fn snapshot_with_focused(window_id: WindowId) -> WindowSnapshot {
    let mut snapshot = snapshot_with_recent_fact(
        window_id,
        slat_platform_api::legacy::Rect::new(0.0, 0.0, 10.0, 10.0),
        false,
    );
    snapshot.focused = Ok(Some(FocusedWindowSnapshot {
        window_id,
        pid: ProcessId(1),
        facts: Default::default(),
    }));
    snapshot
}

pub(super) fn retained_focused(window_id: WindowId) -> RecentFocusedWindow {
    RecentFocusedWindow {
        window: Window {
            id: window_id,
            pid: ProcessId(1),
            app_name: None,
            layer: slat_platform_api::legacy::WindowLayer::Normal,
            is_on_screen: true,
            snapshot: None,
            cg_bounds: None,
        },
        facts: Default::default(),
        hidden: false,
    }
}

pub(super) fn retained_focus_id(state: &SnapshotCacheState) -> Option<WindowId> {
    state
        .recent_focused_window()
        .map(|focused| focused.window.id)
}

pub(super) fn focused_window(window_id: WindowId) -> FocusedWindowSnapshot {
    FocusedWindowSnapshot {
        window_id,
        pid: ProcessId(1),
        facts: Default::default(),
    }
}

pub(super) fn inventory_window(window_id: WindowId, pid: ProcessId, is_on_screen: bool) -> Window {
    Window {
        id: window_id,
        pid,
        app_name: Some("Terminal".into()),
        layer: slat_platform_api::legacy::WindowLayer::Normal,
        is_on_screen,
        snapshot: None,
        cg_bounds: None,
    }
}

/// One generation whose inventory contains exactly these windows; only the
/// windows in `enumerated` also carry facts, like a Space-scoped
/// `AXWindows` read.
pub(super) fn generation_snapshot(
    windows: Vec<Window>,
    enumerated: &[(WindowId, slat_platform_api::legacy::Rect)],
    hidden: &[ProcessId],
) -> WindowSnapshot {
    let mut snapshot = snapshot();
    snapshot.windows_by_id = windows
        .iter()
        .cloned()
        .map(|window| (window.id, window))
        .collect();
    snapshot.windows = windows;
    for (window_id, frame) in enumerated {
        snapshot.facts_by_window.insert(
            *window_id,
            crate::accessibility::AXWindowFacts {
                title: Some(format!("title {}", window_id.0)),
                frame: Some(*frame),
                is_minimized: true,
                ..Default::default()
            },
        );
        // Read before any invalidation: the first invalidation this test
        // raises supersedes it.
        snapshot.facts_read_seq.insert(*window_id, 0);
    }
    snapshot.hidden_by_pid = hidden.iter().map(|pid| (*pid, true)).collect();
    snapshot
}

/// Publish one generation the way the worker loop does: prepare, take the
/// request, publish, consume.
pub(super) fn publish_generation(
    state: &mut SnapshotCacheState,
    snapshot: WindowSnapshot,
) -> RefreshRequest {
    assert!(state.prepare().is_none());
    let request = state.next_refresh().expect("refresh is in flight");
    assert!(state.publish(request, snapshot));
    state.consume();
    request
}

pub(super) fn two_window_generation() -> WindowSnapshot {
    generation_snapshot(
        vec![
            inventory_window(WindowId(7), ProcessId(1), true),
            inventory_window(WindowId(8), ProcessId(2), true),
        ],
        &[
            (
                WindowId(7),
                slat_platform_api::legacy::Rect::new(0.0, 0.0, 100.0, 100.0),
            ),
            (
                WindowId(8),
                slat_platform_api::legacy::Rect::new(200.0, 0.0, 100.0, 100.0),
            ),
        ],
        &[],
    )
}

pub(super) fn cg_window(
    id: u32,
    pid: i32,
    layer: slat_platform_api::legacy::WindowLayer,
    bounds: slat_platform_api::legacy::Rect,
) -> Window {
    Window {
        id: WindowId(id),
        pid: ProcessId(pid),
        app_name: None,
        layer,
        is_on_screen: false,
        snapshot: None,
        cg_bounds: Some(bounds),
    }
}
