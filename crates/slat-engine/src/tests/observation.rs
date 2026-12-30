use crate::observation::ObservationDirtyReason;
use crate::reconcile::DirtyReason;
use slat_core::WindowId;
use slat_platform_api::{SystemEvent, WindowFactChange};

#[test]
fn a_focus_change_schedules_the_focus_reconcile() {
    assert_eq!(
        SystemEvent::FocusChanged(Some(WindowId(7))).dirty_reason(),
        DirtyReason::FocusChanged
    );
    assert_eq!(
        SystemEvent::FocusChanged(None).dirty_reason(),
        DirtyReason::FocusChanged
    );
}

#[test]
fn six_window_fact_changes_map_to_distinct_dirty_reasons() {
    let id = WindowId(42);
    assert_eq!(
        WindowFactChange::Appeared(id).dirty_reason(),
        DirtyReason::WindowAppeared
    );
    assert_eq!(
        WindowFactChange::Moved(id).dirty_reason(),
        DirtyReason::WindowMoved
    );
    assert_eq!(
        WindowFactChange::Resized(id).dirty_reason(),
        DirtyReason::WindowResized
    );
    assert_eq!(
        WindowFactChange::Minimized(id).dirty_reason(),
        DirtyReason::WindowMinimized
    );
    assert_eq!(
        WindowFactChange::Restored(id).dirty_reason(),
        DirtyReason::WindowRestored
    );
    assert_eq!(
        WindowFactChange::Vanished(id).dirty_reason(),
        DirtyReason::WindowVanished
    );
}
