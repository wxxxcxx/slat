//! Tree payload identities, namespacing and remembered focus per known Space.

use super::super::*;
use slat_platform_api::legacy::LogicalWindowId;

#[test]
fn tree_payload_marks_the_focused_container_only_in_the_space_the_event_names() {
    fn focused_window(node: &serde_json::Value) -> Option<&str> {
        if node["focused"].as_bool() == Some(true) {
            return node["windowId"].as_str();
        }
        node["children"]
            .as_array()
            .into_iter()
            .flatten()
            .find_map(focused_window)
    }

    let (mut host, _, _) = host_with_state();
    host.start();
    // The system reports one focus event; the engine keeps that and nothing
    // else, so exactly one Space can name a focused container.
    host.note_focus_event(Some(WindowId(2)));
    let _ = host.facts.execute(
        &mut host.spaces,
        EngineCommand::Focus {
            command: FocusCommand::Right,
            floating_entry: None,
        },
        FocusOwner::Tiling(LogicalWindowId(3)),
    );

    host.spaces.ensure_space(SpaceId(8));
    host.spaces.switch_space(SpaceId(8));
    host.facts.retile(
        &mut host.spaces,
        &[LogicalWindowId(3), LogicalWindowId(4)],
        Rect::new(0.0, 0.0, 1000.0, 750.0),
    );
    let _ = host.facts.execute(
        &mut host.spaces,
        EngineCommand::Focus {
            command: FocusCommand::Right,
            floating_entry: None,
        },
        FocusOwner::Tiling(LogicalWindowId(3)),
    );
    host.spaces.ensure_space(SpaceId(7));
    host.spaces.switch_space(SpaceId(7));

    let payload = host.tree_payload();
    let spaces = payload["spaces"].as_array().unwrap();
    let focused_in = |space_id: &str| {
        spaces
            .iter()
            .find(|space| space["spaceId"] == space_id)
            .and_then(|space| focused_window(&space["tree"]))
    };

    assert_eq!(focused_in("7"), Some("2"), "{payload}");
    assert_eq!(
        focused_in("8"),
        None,
        "the focus event names Space 7's window; Space 8 owns no focus: {payload}"
    );
}

#[test]
fn tree_payload_marks_nothing_in_a_hidden_space_after_its_container_is_removed() {
    fn focused_window(node: &serde_json::Value) -> Option<&str> {
        if node["focused"].as_bool() == Some(true) {
            return node["windowId"].as_str();
        }
        node["children"]
            .as_array()
            .into_iter()
            .flatten()
            .find_map(focused_window)
    }

    let (mut host, _, _) = host_with_state();
    host.start();
    host.spaces.ensure_space(SpaceId(8));
    host.spaces.switch_space(SpaceId(8));
    host.facts.retile(
        &mut host.spaces,
        &[LogicalWindowId(3), LogicalWindowId(4)],
        Rect::new(0.0, 0.0, 1000.0, 750.0),
    );
    let _ = host.facts.execute(
        &mut host.spaces,
        EngineCommand::Focus {
            command: FocusCommand::Right,
            floating_entry: None,
        },
        FocusOwner::Tiling(LogicalWindowId(3)),
    );
    host.spaces.ensure_space(SpaceId(7));
    host.spaces.switch_space(SpaceId(7));
    host.spaces
        .remove_from_space(SpaceId(8), LogicalWindowId(4));

    let payload = host.tree_payload();
    let hidden_space = payload["spaces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|space| space["spaceId"] == "8")
        .unwrap();

    assert_eq!(
        focused_window(&hidden_space["tree"]),
        None,
        "the focus event names no window of the hidden Space, so it owns none"
    );
}

#[test]
fn tree_payload_exposes_namespaced_container_ids_and_structure() {
    let (mut host, _, _) = host_with_state();
    host.start();
    let payload = host.tree_payload();
    let space = &payload["spaces"][0];
    assert_eq!(space["spaceId"], "7");
    let root = &space["tree"];
    assert!(
        root["containerId"]
            .as_str()
            .is_some_and(|id| id.starts_with("t:"))
    );
    assert!(root.get("children").is_some());
}

#[test]
fn tree_payload_marks_only_the_active_floating_container_when_focus_leaves_the_tree() {
    let (mut host, _, _) = host_with_state();
    host.start();
    host.spaces.add_floating_window(LogicalWindowId(77));
    host.spaces.focus_floating_window(LogicalWindowId(77));
    host.note_focus_event(Some(WindowId(77)));

    let payload = host.tree_payload();
    let mut focused_tree_containers = Vec::new();
    fn collect_focused(node: &serde_json::Value, found: &mut Vec<String>) {
        if node["focused"].as_bool() == Some(true) {
            found.push(node["containerId"].as_str().unwrap_or("?").into());
        }
        for child in node["children"].as_array().into_iter().flatten() {
            collect_focused(child, found);
        }
    }
    collect_focused(&payload["spaces"][0]["tree"], &mut focused_tree_containers);

    assert!(focused_tree_containers.is_empty());
    assert_eq!(
        payload["spaces"][0]["floating"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|container| container["focused"] == true)
            .count(),
        1
    );
}
