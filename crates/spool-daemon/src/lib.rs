#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
//! Spool daemon lifecycle and main-thread orchestration.

#![forbid(unsafe_code)]

mod debug_seam;
mod engine_host;
mod engine_loop;
mod hotkey_router;
mod level_dispatch;
mod lifecycle;
mod profile_store;
mod rpc;
mod snapshot_worker;
mod standin_host;

pub(crate) use rpc::{
    DIRECTIONAL_HOTKEY_OPERATION, RATIO_CYCLE_OPERATION, RATIO_GROW_OPERATION,
    RATIO_SHRINK_OPERATION,
};
use std::path::PathBuf;

#[derive(Clone)]
pub struct LifecycleConfig {
    pub socket_path: PathBuf,
    pub log_path: PathBuf,
    pub version: String,
}

impl LifecycleConfig {
    pub fn new(
        socket_path: impl Into<PathBuf>,
        log_path: impl Into<PathBuf>,
        version: impl Into<String>,
    ) -> Self {
        Self {
            socket_path: socket_path.into(),
            log_path: log_path.into(),
            version: version.into(),
        }
    }
}

pub fn run(config: LifecycleConfig) -> Result<(), String> {
    lifecycle::run(config)
}

#[cfg(test)]
mod tests {
    use super::lifecycle::{HOTKEY_TAP_RETRY_INTERVAL, HotkeyTapRetry, hotkey_consume_decision};
    use super::rpc::{
        DIRECTIONAL_HOTKEY_OPERATION, DaemonStatusSnapshot, LayoutRequest, RpcAdmission,
        SwapRequest, note_layout_deferral, parse_display_target, parse_floating_move, parse_follow,
        parse_layout_request, parse_space_target, parse_swap_request, rpc_admission,
        rpc_response_timeout, status_payload, swap_outcome_payload,
    };
    use serde_json::json;
    use spool_ipc::{EngineLoopStatus, RPCMethod, RPCResponse};
    use spool_platform::HotkeyStartReport;
    use std::collections::HashMap;
    use std::time::{Duration, Instant};

    fn hotkey_tap_report(tap_created: bool) -> HotkeyStartReport {
        HotkeyStartReport {
            tap_created,
            local_monitor_active: !tap_created,
            tap_error: (!tap_created).then(|| "CGEventTap creation failed".to_string()),
            local_monitor_error: None,
        }
    }

    #[test]
    fn layout_deferral_keeps_the_model_result_and_says_geometry_did_not_land() {
        let inserted = RPCResponse::success("1", json!({"status": "inserted", "slot": 0}));

        let deferred = note_layout_deferral(inserted.clone(), true);
        assert_eq!(
            deferred.data,
            Some(json!({"status": "inserted", "slot": 0, "layout": "deferred"}))
        );

        let landed = note_layout_deferral(inserted, false);
        assert_eq!(
            landed.data,
            Some(json!({"status": "inserted", "slot": 0})),
            "a landed layout must not grow a new field"
        );

        let failed = note_layout_deferral(RPCResponse::failure("2", "no window"), true);
        assert!(failed.data.is_none(), "a failure has no layout to defer");
    }

    #[test]
    fn status_payload_exposes_engine_loop_metrics() {
        let engine_loop = EngineLoopStatus {
            target_hz: 60,
            actual_hz: 59.5,
            completed_loops: 120,
            overrun_loops: 3,
            last_frame_milliseconds: 12.5,
            max_frame_milliseconds: 31.25,
            max_frame_milliseconds_scope: "daemonLifetime".into(),
            dirty_reason_counts: std::collections::BTreeMap::from([
                ("windowAppeared".into(), 2),
                ("windowVanished".into(), 1),
            ]),
            completed_reconciles: 7,
        };

        let payload = status_payload(DaemonStatusSnapshot {
            version: "0.3.0".into(),
            tiling_enabled: true,
            effective_tiling_enabled: false,
            pause_reason: Some(spool_domain::PauseReason::StageManager),
            tiled_count: 3,
            floating_count: 1,
            focused_window_id: Some(spool_domain::WindowId(42)),
            focus_display_id: Some(spool_domain::DisplayId("left".into())),
            engine_loop,
            hotkey_tap: hotkey_tap_report(false),
        });

        assert_eq!(
            payload["engineLoop"],
            json!({
                "targetHz": 60,
                "actualHz": 59.5,
                "completedLoops": 120,
                "overrunLoops": 3,
                "lastFrameMilliseconds": 12.5,
                "maxFrameMilliseconds": 31.25,
                "maxFrameMillisecondsScope": "daemonLifetime",
                "dirtyReasonCounts": {
                    "windowAppeared": 2,
                    "windowVanished": 1,
                },
                "completedReconciles": 7,
            })
        );
        assert_eq!(payload["tilingEnabled"], true);
        assert_eq!(payload["effectiveTilingEnabled"], false);
        assert_eq!(payload["pauseReason"], "stageManager");
        assert_eq!(payload["focusDisplayID"], "left");
    }

    #[test]
    fn status_payload_exposes_the_daemon_side_hotkey_tap_state() {
        let engine_loop = EngineLoopStatus {
            target_hz: 60,
            actual_hz: 0.0,
            completed_loops: 0,
            overrun_loops: 0,
            last_frame_milliseconds: 0.0,
            max_frame_milliseconds: 0.0,
            max_frame_milliseconds_scope: "daemonLifetime".into(),
            dirty_reason_counts: Default::default(),
            completed_reconciles: 0,
        };
        let snapshot_for = |tap_created| DaemonStatusSnapshot {
            version: "0.3.0".into(),
            tiling_enabled: true,
            effective_tiling_enabled: true,
            pause_reason: None,
            tiled_count: 0,
            floating_count: 0,
            focused_window_id: None,
            focus_display_id: None,
            engine_loop: engine_loop.clone(),
            hotkey_tap: hotkey_tap_report(tap_created),
        };

        let degraded = status_payload(snapshot_for(false));
        assert_eq!(degraded["hotkeyTapCreated"], false);
        assert_eq!(degraded["hotkeyLocalMonitorActive"], true);
        assert_eq!(
            degraded["hotkeyTapError"],
            json!("CGEventTap creation failed")
        );

        let healthy = status_payload(snapshot_for(true));
        assert_eq!(healthy["hotkeyTapCreated"], true);
        assert_eq!(healthy["hotkeyLocalMonitorActive"], false);
        assert_eq!(healthy["hotkeyTapError"], serde_json::Value::Null);
    }

    #[test]
    fn the_hotkey_tap_retry_is_immediate_then_throttled_and_never_for_a_created_tap() {
        let now = Instant::now();
        let mut retry = HotkeyTapRetry::new();

        let degraded = hotkey_tap_report(false);
        assert!(retry.due(&degraded, now));
        assert!(
            !retry.due(
                &degraded,
                now + HOTKEY_TAP_RETRY_INTERVAL - Duration::from_millis(1)
            ),
            "within the interval no further attempt is due"
        );
        assert!(retry.due(&degraded, now + HOTKEY_TAP_RETRY_INTERVAL));

        let healthy = hotkey_tap_report(true);
        assert!(!retry.due(&healthy, now), "a created tap is never retried");
    }

    #[test]
    fn unknown_method_is_classified_before_the_busy_gate() {
        assert_eq!(rpc_admission(None, true, None), RpcAdmission::Unknown);
    }

    #[test]
    fn stage_manager_paused_rpc_admission_rejects_layout_but_allows_status_toggle_and_quit() {
        let reason = Some(spool_domain::PauseReason::StageManager);
        for method in [
            RPCMethod::Reconcile,
            RPCMethod::Maximize,
            RPCMethod::Focus,
            RPCMethod::Swap,
            RPCMethod::Layout,
            RPCMethod::Rescue,
            RPCMethod::MoveWindow,
            RPCMethod::FloatingMove,
            RPCMethod::ResizeWindow,
            RPCMethod::ToggleFloating,
            RPCMethod::SwitchSpace,
            RPCMethod::MoveContainerToSpace,
            RPCMethod::FocusDisplay,
            RPCMethod::MoveContainerToDisplay,
            RPCMethod::RulesUndo,
        ] {
            assert_eq!(
                rpc_admission(Some(method), false, reason),
                RpcAdmission::Paused(spool_domain::PauseReason::StageManager),
                "{method:?}"
            );
        }
        for method in [
            RPCMethod::Status,
            RPCMethod::Toggle,
            RPCMethod::Tree,
            RPCMethod::Dump,
            RPCMethod::RulesExplain,
            RPCMethod::Quit,
        ] {
            assert_eq!(
                rpc_admission(Some(method), false, reason),
                RpcAdmission::Handle
            );
        }
    }

    #[test]
    fn swap_outcome_payload_reports_success_rejection_and_no_neighbour_truthfully() {
        assert_eq!(
            swap_outcome_payload(spool_domain::ContainerSwapOutcome::Swapped {
                container_a: spool_domain::NodeId(11),
                container_b: spool_domain::NodeId(12),
            }),
            json!({
                "status": "swapped",
                "containerA": "t:11",
                "containerB": "t:12",
            })
        );
        assert_eq!(
            swap_outcome_payload(spool_domain::ContainerSwapOutcome::Rejected(
                spool_domain::ContainerSwapRejection::OverlappingSubtrees,
            )),
            json!({"outcome": "overlappingSubtrees"})
        );
        assert_eq!(
            swap_outcome_payload(spool_domain::ContainerSwapOutcome::Rejected(
                spool_domain::ContainerSwapRejection::NoNeighbour,
            )),
            json!({"outcome": "noNeighbour"})
        );
    }

    #[test]
    fn space_and_display_parameter_names_are_distinct_and_validated() {
        assert_eq!(
            parse_space_target(
                Some(&HashMap::from([("direction".into(), "next".into())])),
                false
            ),
            Some(spool_domain::SpaceTarget::Step(
                spool_domain::SpaceStep::Next
            ))
        );
        assert_eq!(
            parse_space_target(
                Some(&HashMap::from([("spaceId".into(), "368".into())])),
                false
            ),
            Some(spool_domain::SpaceTarget::Id(spool_domain::SpaceId(368)))
        );
        assert_eq!(
            parse_space_target(Some(&HashMap::from([("index".into(), "2".into())])), false),
            Some(spool_domain::SpaceTarget::Index(2))
        );
        for invalid_index in ["0", "two", "-1", ""] {
            assert_eq!(
                parse_space_target(
                    Some(&HashMap::from([("index".into(), invalid_index.into())])),
                    false
                ),
                None,
                "index {invalid_index:?}"
            );
        }
        assert_eq!(
            parse_space_target(
                Some(&HashMap::from([
                    ("index".into(), "2".into()),
                    ("spaceId".into(), "368".into())
                ])),
                false
            ),
            None
        );
        assert_eq!(
            parse_space_target(
                Some(&HashMap::from([
                    ("index".into(), "2".into()),
                    ("direction".into(), "next".into())
                ])),
                false
            ),
            None
        );
        assert_eq!(
            parse_space_target(
                Some(&HashMap::from([
                    ("direction".into(), "next".into()),
                    ("spaceId".into(), "368".into())
                ])),
                false
            ),
            None
        );
        assert_eq!(
            parse_space_target(
                Some(&HashMap::from([
                    ("direction".into(), "next".into()),
                    ("displayId".into(), "display-uuid".into())
                ])),
                false
            ),
            None
        );
        assert_eq!(
            parse_display_target(
                Some(&HashMap::from([("direction".into(), "right".into())])),
                false
            ),
            Some(spool_domain::DisplayTarget::Direction(
                spool_domain::FocusDirection::Right
            ))
        );
        assert_eq!(
            parse_display_target(
                Some(&HashMap::from([(
                    "displayId".into(),
                    "display-uuid".into()
                )])),
                false
            ),
            Some(spool_domain::DisplayTarget::Id(spool_domain::DisplayId(
                "display-uuid".into()
            )))
        );
        assert_eq!(
            parse_display_target(
                Some(&HashMap::from([("displayId".into(), String::new())])),
                false
            ),
            None
        );
        assert_eq!(
            parse_display_target(
                Some(&HashMap::from([
                    ("direction".into(), "right".into()),
                    ("spaceId".into(), "368".into())
                ])),
                false
            ),
            None
        );
    }

    #[test]
    fn swap_parameters_require_one_unambiguous_form() {
        assert_eq!(
            parse_swap_request(Some(&HashMap::from([("direction".into(), "left".into())]))),
            Some(SwapRequest::Direction(spool_domain::FocusDirection::Left))
        );
        assert_eq!(
            parse_swap_request(Some(&HashMap::from([
                ("direction".into(), "left".into()),
                ("scope".into(), "window".into()),
            ]))),
            Some(SwapRequest::WindowDirection(
                spool_domain::FocusDirection::Left
            ))
        );
        assert_eq!(
            parse_swap_request(Some(&HashMap::from([
                ("containerA".into(), "t:1".into()),
                ("containerB".into(), "t:2".into())
            ]))),
            Some(SwapRequest::Containers(
                spool_domain::ContainerId::tiling(spool_domain::NodeId(1)),
                spool_domain::ContainerId::tiling(spool_domain::NodeId(2)),
            ))
        );
        for mixed in [
            HashMap::from([
                ("direction".into(), "left".into()),
                ("containerA".into(), "t:1".into()),
                ("containerB".into(), "t:2".into()),
            ]),
            HashMap::from([
                ("containerA".into(), "t:1".into()),
                ("containerB".into(), "t:2".into()),
                ("extra".into(), "value".into()),
            ]),
            HashMap::from([("containerA".into(), "t:1".into())]),
        ] {
            assert_eq!(parse_swap_request(Some(&mixed)), None);
        }
    }

    #[test]
    fn directional_hotkey_router_request_reaches_the_directional_parser() {
        let binding = spool_domain::KeyBinding {
            chord: spool_domain::KeyChord::parse("alt+shift+h").unwrap(),
            command: spool_domain::HotkeyCommand::Swap(spool_domain::FocusDirection::Left),
        };
        let request = crate::hotkey_router::request_for_binding(binding, "hotkey");
        assert_eq!(request.typed_method(), Some(RPCMethod::Layout));
        assert_eq!(
            parse_layout_request(request.params.as_ref()),
            Some(LayoutRequest::DirectionalHotkey(
                spool_domain::FocusDirection::Left
            ))
        );
    }

    #[test]
    fn layout_parameters_are_typed_swap_or_insert_requests() {
        assert_eq!(
            parse_layout_request(Some(&HashMap::from([
                ("operation".into(), "swap".into()),
                ("direction".into(), "left".into()),
            ]))),
            Some(LayoutRequest::Swap(spool_domain::FocusDirection::Left))
        );
        assert_eq!(
            parse_layout_request(Some(&HashMap::from([
                ("operation".into(), DIRECTIONAL_HOTKEY_OPERATION.into()),
                ("direction".into(), "left".into()),
            ]))),
            Some(LayoutRequest::DirectionalHotkey(
                spool_domain::FocusDirection::Left
            ))
        );
        assert_eq!(
            parse_layout_request(Some(&HashMap::from([
                ("operation".into(), "insert".into()),
                ("windowId".into(), "42".into()),
                ("slot".into(), "3".into()),
            ]))),
            Some(LayoutRequest::InsertWindow {
                window_id: spool_domain::WindowId(42),
                slot: 3,
            })
        );
        assert_eq!(
            parse_layout_request(Some(&HashMap::from([
                ("operation".into(), "insert".into()),
                ("edge".into(), "last".into()),
            ]))),
            Some(LayoutRequest::InsertFocused(spool_domain::ChainEdge::Last))
        );
        assert_eq!(
            parse_layout_request(Some(&HashMap::from([
                ("operation".into(), "profileSet".into()),
                ("slot".into(), "1".into()),
                ("ratio".into(), "0.4".into()),
            ]))),
            Some(LayoutRequest::ProfileSet {
                slot: 1,
                ratio: 0.4,
            })
        );
        assert_eq!(
            parse_layout_request(Some(&HashMap::from([
                ("operation".into(), "reset".into(),)
            ]))),
            Some(LayoutRequest::ProfileReset)
        );
        for (operation, action) in [
            ("ratioCycle", spool_domain::LayoutRatioAction::Cycle),
            ("ratioGrow", spool_domain::LayoutRatioAction::Grow),
            ("ratioShrink", spool_domain::LayoutRatioAction::Shrink),
        ] {
            assert_eq!(
                parse_layout_request(Some(&HashMap::from([(
                    "operation".into(),
                    operation.into(),
                )]))),
                Some(LayoutRequest::Ratio(action))
            );
            assert_eq!(
                parse_layout_request(Some(&HashMap::from([
                    ("operation".into(), operation.into()),
                    ("ratio".into(), "0.5".into()),
                ]))),
                None,
                "ratio operations accept no extra fields"
            );
        }
        assert_eq!(
            parse_layout_request(Some(&HashMap::from([(
                "operation".into(),
                "undoReset".into(),
            )]))),
            Some(LayoutRequest::ProfileUndoReset)
        );
        for invalid in [
            HashMap::new(),
            HashMap::from([("direction".into(), "left".into())]),
            HashMap::from([
                ("operation".into(), "swap".into()),
                ("direction".into(), "diagonal".into()),
            ]),
            HashMap::from([
                ("operation".into(), "insert".into()),
                ("windowId".into(), "not-a-window".into()),
                ("slot".into(), "3".into()),
            ]),
            HashMap::from([
                ("operation".into(), "insert".into()),
                ("windowId".into(), "42".into()),
                ("slot".into(), "-1".into()),
            ]),
            HashMap::from([
                ("operation".into(), "insert".into()),
                ("edge".into(), "middle".into()),
            ]),
            HashMap::from([
                ("operation".into(), "profileSet".into()),
                ("slot".into(), "0".into()),
                ("ratio".into(), "0".into()),
            ]),
            HashMap::from([
                ("operation".into(), "profileSet".into()),
                ("slot".into(), "0".into()),
                ("ratio".into(), "1".into()),
            ]),
            HashMap::from([
                ("operation".into(), "profileSet".into()),
                ("slot".into(), "0".into()),
                ("ratio".into(), "NaN".into()),
            ]),
        ] {
            assert_eq!(parse_layout_request(Some(&invalid)), None);
        }
    }

    #[test]
    fn follow_accepts_only_boolean_strings_and_defaults_to_false() {
        assert_eq!(parse_follow(None), Some(false));
        assert_eq!(
            parse_follow(Some(&HashMap::from([("follow".into(), "true".into())]))),
            Some(true)
        );
        assert_eq!(
            parse_follow(Some(&HashMap::from([("follow".into(), "false".into())]))),
            Some(false)
        );
        assert_eq!(
            parse_follow(Some(&HashMap::from([("follow".into(), "yes".into())]))),
            None
        );
    }

    #[test]
    fn floating_move_params_require_exactly_two_finite_numbers() {
        assert_eq!(
            parse_floating_move(Some(&HashMap::from([
                ("dx".into(), "-24.5".into()),
                ("dy".into(), "0".into()),
            ]))),
            Ok(spool_ipc::FloatingMove { dx: -24.5, dy: 0.0 })
        );
        assert_eq!(
            parse_floating_move(Some(&HashMap::from([
                ("dx".into(), "0".into()),
                ("dy".into(), "0".into()),
            ]))),
            Ok(spool_ipc::FloatingMove { dx: 0.0, dy: 0.0 })
        );
        for invalid in [
            None,
            Some(HashMap::from([("dx".into(), "1".into())])),
            Some(HashMap::from([
                ("dx".into(), "1".into()),
                ("dy".into(), "2".into()),
                ("extra".into(), "3".into()),
            ])),
            Some(HashMap::from([
                ("dx".into(), "NaN".into()),
                ("dy".into(), "0".into()),
            ])),
            Some(HashMap::from([
                ("dx".into(), "0".into()),
                ("dy".into(), "inf".into()),
            ])),
            Some(HashMap::from([
                ("dx".into(), "left".into()),
                ("dy".into(), "0".into()),
            ])),
        ] {
            assert!(parse_floating_move(invalid.as_ref()).is_err());
        }
    }

    #[test]
    fn long_running_rpc_methods_outlive_the_default_main_thread_timeout() {
        assert_eq!(
            rpc_response_timeout(Some(RPCMethod::Status)),
            Duration::from_secs(3)
        );
        for method in [
            RPCMethod::Reconcile,
            RPCMethod::Rescue,
            RPCMethod::SwitchSpace,
            RPCMethod::MoveContainerToSpace,
            RPCMethod::MoveContainerToDisplay,
            RPCMethod::Quit,
        ] {
            assert_eq!(
                rpc_response_timeout(Some(method)),
                Duration::from_secs(30),
                "{method:?}"
            );
        }
    }

    #[test]
    fn floating_geometry_busy_outcomes_match_the_swift_dispatcher() {
        assert_eq!(
            rpc_admission(Some(RPCMethod::Status), true, None),
            RpcAdmission::Handle
        );
        assert_eq!(
            rpc_admission(Some(RPCMethod::Dump), true, None),
            RpcAdmission::Handle
        );
        assert_eq!(
            rpc_admission(Some(RPCMethod::RulesExplain), true, None),
            RpcAdmission::Handle,
            "rules explain is a read and stays available while geometry settles"
        );
        assert_eq!(
            rpc_admission(Some(RPCMethod::RulesUndo), true, None),
            RpcAdmission::Busy,
            "rules undo writes Space membership and waits for the settle"
        );
        assert_eq!(
            rpc_admission(Some(RPCMethod::Reconcile), true, None),
            RpcAdmission::Handle
        );
        assert_eq!(
            rpc_admission(Some(RPCMethod::MoveWindow), true, None),
            RpcAdmission::GeometryBusy
        );
        assert_eq!(
            rpc_admission(Some(RPCMethod::FloatingMove), true, None),
            RpcAdmission::GeometryBusy
        );
        assert_eq!(
            rpc_admission(Some(RPCMethod::ResizeWindow), true, None),
            RpcAdmission::GeometryBusy
        );
        assert_eq!(
            rpc_admission(Some(RPCMethod::Toggle), true, None),
            RpcAdmission::Busy
        );
        assert_eq!(
            rpc_admission(Some(RPCMethod::Toggle), false, None),
            RpcAdmission::Handle
        );
    }

    /// A Space switch pumps the main run loop so its own chord can clear the
    /// hotkey tap. That makes the tap callback reachable while the RPC handler
    /// already mutably borrows the engine. Production models that as
    /// `maximize_eligible = None`; the real decision function must consume
    /// rather than panic or leak the press.
    #[test]
    fn hotkey_decisions_consume_every_action_even_when_the_engine_is_engaged() {
        use spool_domain::HotkeyAction;

        // `None` is the engaged-engine value the callback produces on
        // `try_borrow` failure.
        assert!(
            hotkey_consume_decision(HotkeyAction::Maximize, None),
            "an engaged engine must still consume Maximize, not leak it"
        );
        assert!(
            hotkey_consume_decision(HotkeyAction::SwitchSpace, None),
            "every non-Maximize action consumes regardless of the engine"
        );
        // A reachable engine still narrows Maximize to its eligibility.
        assert!(hotkey_consume_decision(HotkeyAction::Maximize, Some(true)));
        assert!(!hotkey_consume_decision(
            HotkeyAction::Maximize,
            Some(false)
        ));
    }
}
