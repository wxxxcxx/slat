use super::assertions::{
    received_rpc_count, require_split_inserted_without_retile, split_snapshot,
};
use super::probe::rpc_window_id_is;
use crate::*;

#[test]
fn rpc_window_ids_match_the_string_wire_shape() {
    assert!(rpc_window_id_is(&serde_json::json!("42"), WindowId(42)));
    assert!(!rpc_window_id_is(&serde_json::json!("41"), WindowId(42)));
    assert!(!rpc_window_id_is(&serde_json::json!(42), WindowId(42)));
}

#[test]
fn split_snapshot_keeps_the_exact_two_window_subtree() {
    let payload = serde_json::json!({
        "spaces": [{
            "spaceId": "7",
            "current": true,
            "tree": {
                "containerId": "t:9",
                "kind": "split",
                "orientation": "horizontal",
                "ratios": [0.5, 0.5],
                "focused": true,
                "children": [
                    {"containerId": "t:1", "kind": "leaf", "windowId": "11", "focused": false},
                    {"containerId": "t:2", "kind": "leaf", "windowId": "12", "focused": false}
                ]
            }
        }]
    });

    let snapshot = split_snapshot(&payload, slat_platform_api::legacy::SpaceId(7)).unwrap();
    assert_eq!(snapshot.window_ids, vec![WindowId(11), WindowId(12)]);
    assert_eq!(snapshot.root["containerId"], "t:9");
}

#[test]
fn split_snapshot_rejects_a_retiled_sibling_tree() {
    let payload = serde_json::json!({
        "spaces": [{
            "spaceId": "7",
            "tree": {
                "containerId": "t:9",
                "kind": "split",
                "children": [
                    {"containerId": "t:1", "kind": "leaf", "windowId": "11"},
                    {"containerId": "t:8", "kind": "split", "children": [
                        {"containerId": "t:2", "kind": "leaf", "windowId": "12"},
                        {"containerId": "t:3", "kind": "leaf", "windowId": "13"}
                    ]}
                ]
            }
        }]
    });

    assert!(split_snapshot(&payload, slat_platform_api::legacy::SpaceId(7)).is_err());
}

#[test]
fn target_insertion_preserves_the_existing_leaf_and_incoming_split() {
    let target_before = serde_json::json!({
        "containerId": "t:3",
        "kind": "leaf",
        "windowId": "13",
        "focused": true
    });
    let incoming = serde_json::json!({
        "containerId": "t:9",
        "kind": "split",
        "orientation": "horizontal",
        "ratios": [0.5, 0.5],
        "focused": true,
        "children": [
            {"containerId": "t:1", "kind": "leaf", "windowId": "11", "focused": false},
            {"containerId": "t:2", "kind": "leaf", "windowId": "12", "focused": false}
        ]
    });
    let payload = serde_json::json!({
        "spaces": [{
            "spaceId": "8",
            "tree": {
                "containerId": "t:10",
                "kind": "split",
                "ratios": [0.5, 0.5],
                "focused": false,
                "children": [
                    {"containerId": "t:3", "kind": "leaf", "windowId": "13", "focused": false},
                    incoming
                ]
            }
        }]
    });

    require_split_inserted_without_retile(
        &payload,
        slat_platform_api::legacy::SpaceId(8),
        &target_before,
        &serde_json::json!({
            "containerId": "t:9",
            "kind": "split",
            "orientation": "horizontal",
            "ratios": [0.5, 0.5],
            "focused": true,
            "children": [
                {"containerId": "t:1", "kind": "leaf", "windowId": "11", "focused": false},
                {"containerId": "t:2", "kind": "leaf", "windowId": "12", "focused": false}
            ]
        }),
    )
    .unwrap();
}

#[test]
fn received_rpc_count_reads_nested_daemon_log_fields() {
    let log = concat!(
        r#"{"stage":"rpc_received","fields":{"method":"tree"}}"#,
        "\n",
        r#"{"stage":"rpc_received","fields":{"method":"moveContainerToSpace"}}"#,
        "\n",
        r#"{"stage":"rpc_answered","fields":{"method":"moveContainerToSpace"}}"#,
        "\n",
    );

    assert_eq!(received_rpc_count(log, "moveContainerToSpace"), 1);
}
