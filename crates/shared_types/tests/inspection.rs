use spool_shared_types::inspection::{Resource, Selection, Source};

#[test]
fn title_filter_preserves_conflict_and_distinguishes_absent_from_inapplicable() {
    use spool_shared_types::inspection::{FieldEvidence, Filter, Match};
    let filter = Filter::new(Resource::Window, "title", vec!["Report".into()]).unwrap();
    let cg = FieldEvidence::Value(serde_json::json!("Untitled"));
    let ax = FieldEvidence::Value(serde_json::json!("Report"));
    assert_eq!(filter.evaluate(&[cg.clone(), ax.clone()]), Match::Unknown);
    assert_eq!(filter.evaluate(&[ax.clone(), cg]), Match::Unknown);
    assert_eq!(
        filter.evaluate(&[ax.clone(), FieldEvidence::NotApplicable]),
        Match::True
    );
    assert_eq!(
        filter.evaluate(&[ax, FieldEvidence::Unavailable]),
        Match::Unknown
    );
    assert_eq!(Match::False.and(Match::Unknown), Match::False);
    assert!(Filter::new(Resource::Display, "title", vec!["Report".into()]).is_err());
}

#[test]
fn ax_group_and_leaf_expand_to_the_same_reads_without_losing_unadvertised_requests() {
    let group = Selection::new(Resource::Window, Source::Native, &["ax".into()]).unwrap();
    let combined = Selection::new(
        Resource::Window,
        Source::Native,
        &["ax".into(), "ax.AXTitle".into()],
    )
    .unwrap();
    assert_eq!(
        group.ax_attributes(&["AXTitle", "AXRole"]),
        vec!["AXRole", "AXTitle"]
    );
    assert_eq!(
        combined.ax_attributes(&["AXTitle", "AXRole"]),
        vec!["AXRole", "AXTitle"]
    );
    assert_eq!(
        combined.ax_attributes(&["AXRole"]),
        vec!["AXRole", "AXTitle"]
    );
    assert!(Selection::new(Resource::Window, Source::Spool, &["ax".into()]).is_err());
}

#[test]
fn focus_diagnostics_are_selectable_only_from_the_source_that_builds_them() {
    // The Spool projection builds `focus` on both resources, and the session
    // row is the documented place to read `focus.actual` / `focus.activation`
    // (ARCHITECTURE.md, "Declarative focus activation"). The group must be
    // selectable, and so must the leaves, or the promise is unreachable.
    for (resource, group, leaves) in [(
        Resource::Session,
        "focus",
        ["focus.actual", "focus.activation"].as_slice(),
    )] {
        let selected = Selection::new(resource, Source::Spool, &[group.into()]).unwrap();
        assert!(selected.wants(group), "{resource:?} must select {group}");
        for leaf in leaves {
            assert!(
                Selection::new(resource, Source::Spool, &[(*leaf).into()]).is_ok(),
                "{resource:?} must select {leaf}"
            );
        }
    }

    // The native source has no focus counterpart. Accepting the selection there
    // would answer an empty object instead of naming the unsupported request,
    // which is worse than refusing it.
    for resource in [Resource::Session, Resource::Space] {
        assert!(
            Selection::new(resource, Source::Native, &["focus".into()]).is_err(),
            "the native source must keep refusing 'focus' for {resource:?}"
        );
    }
    assert!(
        Selection::new(Resource::Session, Source::Native, &["focus.actual".into()]).is_err(),
        "a focus leaf is equally absent from the native source"
    );

    // Defaults carry the group, so a bare `inspect` reports focus without the
    // caller having to know the selection name.
    let defaults = Selection::new(Resource::Session, Source::Spool, &[]).unwrap();
    assert!(defaults.wants("focus"));
}

#[test]
fn deck_presentation_is_selectable_only_for_spool_space_layout() {
    let paths = [
        "presentation",
        "presentation.mode",
        "presentation.status",
        "presentation.status_detail",
        "presentation.display_id",
        "presentation.strip_id",
        "presentation.viewport",
        "presentation.viewport.width",
        "presentation.viewport.height",
        "presentation.columns",
    ];
    for path in paths {
        let selected = Selection::new(Resource::SpaceLayout, Source::Spool, &[path.into()])
            .unwrap_or_else(|error| panic!("the Spool source must select {path}: {error}"));
        assert!(selected.paths().eq([path]));
    }

    let viewport = Selection::new(
        Resource::SpaceLayout,
        Source::Spool,
        &["presentation.viewport".into()],
    )
    .unwrap();
    assert!(viewport.wants("presentation.viewport.width"));
    assert!(viewport.wants("presentation.viewport.height"));

    for path in ["presentation.unknown", "presentation.viewport.origin"] {
        assert!(
            Selection::new(Resource::SpaceLayout, Source::Spool, &[path.into()]).is_err(),
            "the Spool source must refuse nonexistent path {path}"
        );
    }

    let defaults = Selection::new(Resource::SpaceLayout, Source::Spool, &[]).unwrap();
    assert!(
        !defaults.wants("presentation"),
        "adding the diagnostic path must not expand the default selection"
    );

    for path in paths {
        assert!(
            Selection::new(Resource::SpaceLayout, Source::Native, &[path.into()]).is_err(),
            "the native source must refuse {path}"
        );
    }
}

#[test]
fn window_state_geometry_leaves_are_selectable_only_from_the_spool_source() {
    // `state.display_id` and `state.on_screen` are retained-state projections:
    // the Spool source builds them, and the native source must keep refusing
    // the selection rather than answering an empty object.
    for leaf in ["state.display_id", "state.on_screen"] {
        assert!(
            Selection::new(Resource::Window, Source::Spool, &[leaf.into()]).is_ok(),
            "the Spool source must select {leaf}"
        );
        assert!(
            Selection::new(Resource::Window, Source::Native, &[leaf.into()]).is_err(),
            "the native source must refuse {leaf}"
        );
    }
}

#[test]
fn inspection_envelope_survives_binary_transport_and_partial_status() {
    use spool_shared_types::inspection::{ReadRequest, Report, Status};
    let request = ReadRequest::detail(Resource::Window, Source::Native, Some(42));
    let mut report = Report::failure(&request, "timeout", "AX did not finish");
    report.status = Status::Partial;
    report.data = serde_json::json!({"identity": {"window_id": 42}, "ax": {"AXTitle": "Report"}});
    let encoded = postcard::to_stdvec(&report).unwrap();
    let decoded: Report = postcard::from_bytes(&encoded).unwrap();
    assert_eq!(decoded.exit_code(), 3);
    assert_eq!(decoded.data["ax"]["AXTitle"], "Report");
    assert_eq!(serde_json::to_value(&decoded).unwrap()["status"], "partial");
}

#[test]
fn checked_action_and_read_envelopes_roundtrip_through_version_six_payloads() {
    use spool_shared_types::{
        commands::{Action, Operation},
        inspection::ReadRequest,
        wire::{AdmissionReceipt, CheckedAction, Request, Response},
    };
    let action = Request::Command(CheckedAction {
        request_id: "abc".into(),
        action: Action::TargetedWindow {
            window_id: 42,
            operation: Operation::Center,
        },
    });
    let decoded: Request = postcard::from_bytes(&postcard::to_stdvec(&action).unwrap()).unwrap();
    assert_eq!(
        serde_json::to_value(decoded).unwrap(),
        serde_json::to_value(action).unwrap()
    );
    let request = Request::Inspect(ReadRequest::detail(
        Resource::Window,
        Source::Spool,
        Some(42),
    ));
    let decoded: Request = postcard::from_bytes(&postcard::to_stdvec(&request).unwrap()).unwrap();
    assert_eq!(
        serde_json::to_value(decoded).unwrap(),
        serde_json::to_value(request).unwrap()
    );
    let receipt = Response::Admission(AdmissionReceipt::from_result(
        "abc".into(),
        Err("window_not_found".into()),
    ));
    let decoded: Response = postcard::from_bytes(&postcard::to_stdvec(&receipt).unwrap()).unwrap();
    assert_eq!(
        serde_json::to_value(decoded).unwrap(),
        serde_json::to_value(receipt).unwrap()
    );
}
