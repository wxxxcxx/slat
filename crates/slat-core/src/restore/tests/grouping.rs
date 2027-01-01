use crate::restore::{RestoreGroup, group_windows_by_pid};
use crate::{LogicalWindowId, ProcessId};

#[test]
fn candidates_group_by_application_with_windows_in_order() {
    let groups = group_windows_by_pid([
        (LogicalWindowId(5), Some(ProcessId(9))),
        (LogicalWindowId(2), Some(ProcessId(3))),
        (LogicalWindowId(7), Some(ProcessId(3))),
        (LogicalWindowId(4), None),
    ]);
    assert_eq!(
        groups,
        vec![
            RestoreGroup {
                pid: Some(ProcessId(3)),
                windows: vec![LogicalWindowId(2), LogicalWindowId(7)],
            },
            RestoreGroup {
                pid: Some(ProcessId(9)),
                windows: vec![LogicalWindowId(5)],
            },
            RestoreGroup {
                pid: None,
                windows: vec![LogicalWindowId(4)],
            },
        ],
        "groups are ordered by pid, windows ascending, unknown owners last"
    );
}

#[test]
fn grouping_an_empty_plan_has_no_groups() {
    assert!(group_windows_by_pid([]).is_empty());
}
