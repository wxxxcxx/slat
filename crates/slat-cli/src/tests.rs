use super::commands::{
    RescueCommand, RescueOutput, close_window_at, execute_rescue, fullscreen_at,
    parse_profile_ratio, quit_app_at, quit_exit_code, quit_message,
};
use super::rpc_helpers::daemon_unreachable;
use super::run;
use slat_core::RescueOutcome;
use slat_ipc::{RPCResponse, RpcCallError};
use slat_platform_api::legacy::ReadError;
use std::io;

fn args(raw: &[&str]) -> Vec<String> {
    raw.iter().map(|arg| arg.to_string()).collect()
}

/// The sample output from a run where the inventory read failed: the CLI
/// reports the failed pass as a warning and a non-zero exit, never the
/// clean "terminated" text with exit 0.
#[test]
fn quit_reports_an_incomplete_restore_as_a_failure() {
    assert_eq!(quit_exit_code(0), 0);
    assert_eq!(quit_exit_code(8), 1);
    assert_eq!(quit_exit_code(u64::MAX), 1);
}

#[test]
fn quit_output_names_the_unrestored_count_and_not_a_clean_exit() {
    let failed = quit_message(8);
    assert_eq!(quit_exit_code(8), 1);
    assert_eq!(
        failed,
        concat!(
            "⚠️  Slat daemon terminated, but 8 window(s) could not be moved back on ",
            "screen.\n   See `log show --predicate 'subsystem == \"com.slat\"'` for which ",
            "ones and why.",
        )
    );
    assert!(!failed.contains("✅"));
    assert_eq!(quit_message(0), "✅ Slat daemon terminated.");
}

/// Help at every layer prints to stdout with exit 0 through the clap
/// `DisplayHelp` path, including deep `--help` after a full argument list.
#[test]
fn help_at_every_depth_exits_zero() {
    for raw in [
        vec!["--help"],
        vec!["-h"],
        vec!["help"],
        vec!["--version"],
        vec!["-v"],
        vec!["version"],
        vec!["status", "--help"],
        vec!["config", "--help"],
        vec!["config", "show", "--help"],
        vec!["rules", "--help"],
        vec!["rescue", "--help"],
        vec!["action", "--help"],
        vec!["action", "focus", "left", "--help"],
        vec!["action", "swap", "left", "--help"],
        vec!["action", "tree", "--help"],
        vec!["action", "space", "--help"],
        vec!["action", "space", "move", "next", "--follow", "--help"],
        vec!["action", "space", "create", "--help"],
        vec!["action", "space", "destroy", "--help"],
        vec!["action", "space", "destroy", "index:2", "--help"],
        vec!["action", "space", "reorder", "prev", "--help"],
        vec!["action", "display", "move", "left", "--follow", "--help"],
        vec![
            "action", "floating", "move", "--dx", "10", "--dy", "0", "--help",
        ],
        vec!["action", "layout", "profile", "set", "0", "0.5", "--help"],
        vec!["action", "reconcile", "--help"],
        vec!["action", "toggleFloating", "--help"],
        vec!["action", "fullscreen", "--help"],
        vec!["action", "fullscreen", "enter", "--help"],
        vec!["action", "fullscreen", "exit", "--help"],
        vec!["action", "fullscreen", "toggle", "--help"],
        vec!["action", "close-window", "--help"],
        vec!["action", "quit-app", "--help"],
        vec!["action", "rules", "explain", "7", "--help"],
        vec!["action", "rules", "undo", "7", "--help"],
        vec!["action", "rpc", "status", "--help"],
        vec!["daemon", "--help"],
        vec!["daemon", "quit", "--help"],
        vec!["daemon", "toggle", "--help"],
    ] {
        assert_eq!(run(&args(&raw)), 0, "{raw:?}");
    }
}

/// Every usage error is exit 1, never clap's default 2.
#[test]
fn usage_errors_exit_one() {
    for raw in [
        vec!["status", "--json", "--json"],
        vec!["status", "bogus"],
        // A bare group is a usage error even though it prints the group help.
        vec!["action"],
        vec!["daemon"],
        vec!["config"],
        vec!["rules"],
        vec!["action", "space"],
        vec!["action", "display"],
        vec!["action", "layout"],
        vec!["action", "floating"],
        vec!["action", "fullscreen"],
        vec!["action", "fullscreen", "bogus"],
        vec!["action", "rules"],
        vec!["action", "layout", "profile"],
        vec!["config", "show", "--format", "lua"],
        vec!["action", "focus"],
        vec!["action", "focus", "left", "extra"],
        vec!["action", "layout", "insert", "not-a-window", "0"],
        vec!["action", "layout", "profile", "set", "0", "1.5"],
        vec!["action", "layout", "profile", "set", "not-a-slot", "0.5"],
        vec!["action", "space", "switch", "not-a-space"],
        vec!["action", "space", "destroy", "not-a-space"],
        vec!["action", "space", "destroy", "index:0"],
        vec!["action", "space", "reorder", "sideways"],
        vec!["action", "space", "reorder", "0"],
        vec!["action", "display", "focus", ""],
        vec!["action", "swap", "sideways"],
        vec!["action", "swap", "t:1", "not-a-container"],
        vec!["action", "floating", "move", "--dx", "NaN", "--dy", "1"],
        vec!["action", "floating", "move", "--dx", "1", "--dy", "inf"],
        vec!["action", "floating", "move", "--dx", "1"],
        vec!["action", "rpc"],
        vec!["bogus"],
    ] {
        assert_eq!(run(&args(&raw)), 1, "{raw:?}");
    }
}

/// The old top-level spellings are gone, not aliased: each is an unknown
/// command with exit 1.
#[test]
fn legacy_top_level_spellings_are_rejected() {
    for raw in [
        vec!["focus", "left"],
        vec!["swap", "left"],
        vec!["tree"],
        vec!["space", "switch", "next"],
        vec!["display", "focus", "left"],
        vec!["floating", "move", "--dx", "1", "--dy", "1"],
        vec!["move", "left"],
        vec!["resize", "left"],
        vec!["layout", "reset"],
        vec!["reconcile"],
        vec!["toggleFloating"],
        vec!["toggle"],
        vec!["quit"],
        vec!["rpc", "status"],
        vec!["rules", "explain", "7"],
        vec!["rules", "undo", "7"],
    ] {
        assert_eq!(run(&args(&raw)), 1, "{raw:?}");
    }
}

/// `slat --help` groups the three layers and lists every top-level native
/// command, so a user can tell what needs a daemon before running it.
#[test]
fn top_level_help_groups_the_three_layers() {
    let help = super::commands::help_text();
    for expected in [
        "Usage: slat",
        "run",
        "status",
        "rescue",
        "config",
        "rules",
        "action",
        "daemon",
    ] {
        assert!(help.contains(expected), "missing {expected} in:\n{help}");
    }
    assert!(
        help.contains("Daemon actions (need the running daemon)"),
        "{help}"
    );
    assert!(
        help.contains("Daemon control (need the running daemon)"),
        "{help}"
    );
}

/// `slat` with no arguments reaches `status` from the library; the parse tree
/// reports "no subcommand" so dispatch can default it.
#[test]
fn no_arguments_parses_as_no_subcommand_and_prints_status() {
    use clap::Parser as _;
    let parsed = super::cli::Cli::try_parse_from(["slat"]).unwrap();
    assert!(parsed.command.is_none());
}

/// Offline commands keep working with no daemon listening.
#[test]
fn offline_commands_do_not_need_a_daemon() {
    assert_eq!(run(&args(&["config", "show"])), 0);
    assert_eq!(run(&args(&["config", "show", "--format", "json"])), 0);
    assert_eq!(run(&args(&["rules", "list"])), 0);
    // Reaching the daemon is not required to *parse* a status query.
    assert_eq!(run(&args(&["status", "--help"])), 0);
}

/// One diagnostic for every daemon-backed command, naming the socket the CLI
/// tried and how to start a daemon.
#[test]
fn daemon_unreachable_diagnostic_names_the_socket_and_the_run_hint() {
    assert_eq!(
        daemon_unreachable(std::path::Path::new("/tmp/slat.sock")),
        "❌ Could not reach the Slat daemon at /tmp/slat.sock. Start it with `slat run`."
    );
}

#[derive(Default)]
struct Calls {
    daemon: usize,
    standalone: usize,
}

fn rpc_error(kind: io::ErrorKind) -> RpcCallError {
    RpcCallError::Connect(io::Error::new(kind, "fake"))
}

fn io_error(kind: io::ErrorKind) -> io::Error {
    io::Error::new(kind, "fake")
}

fn outcome_response(
    success: bool,
    data: Option<serde_json::Value>,
    error: Option<&str>,
) -> RPCResponse {
    RPCResponse {
        id: "cli-test".into(),
        success,
        data,
        error: error.map(str::to_string),
    }
}

fn counts(scanned: u64, offscreen: u64, moved: u64, unreadable: u64) -> Option<serde_json::Value> {
    Some(serde_json::json!({
        "status": "rescued",
        "scanned": scanned,
        "offscreen": offscreen,
        "moved": moved,
        "unreadable": unreadable,
    }))
}

/// Nothing in these tests may reach a daemon or the desktop: the closures
/// record whether they were called.
fn run_rescue(
    standalone: bool,
    calls: &mut Calls,
    daemon: Result<RPCResponse, RpcCallError>,
) -> RescueOutput {
    execute_rescue(
        RescueCommand::Run { standalone },
        || {
            calls.daemon += 1;
            daemon
        },
        || {
            calls.standalone += 1;
            Ok(RescueOutcome::new(0, 0, 0, 0))
        },
    )
}

#[test]
fn rescue_daemon_mode_reports_the_summary_and_real_exit_codes() {
    let mut calls = Calls::default();
    let complete = run_rescue(
        false,
        &mut calls,
        Ok(outcome_response(true, counts(4, 4, 4, 0), None)),
    );
    assert_eq!(complete.exit_code, 0);
    assert_eq!(
        complete.lines,
        ["✅ Rescued all offscreen parked windows to visible screen area. Moved 4 window(s)."]
    );

    let partial = run_rescue(
        false,
        &mut calls,
        Ok(outcome_response(true, counts(4, 4, 3, 0), None)),
    );
    assert_eq!(partial.exit_code, 1);
    assert!(
        partial.lines[0].contains("moved 3 of 4"),
        "{:?}",
        partial.lines
    );

    let unreadable = run_rescue(
        false,
        &mut calls,
        Ok(outcome_response(true, counts(3, 0, 0, 3), None)),
    );
    assert_eq!(unreadable.exit_code, 1);
    assert!(
        unreadable.lines[0].contains("could not be read"),
        "{:?}",
        unreadable.lines
    );

    let empty = run_rescue(
        false,
        &mut calls,
        Ok(outcome_response(true, counts(2, 0, 0, 0), None)),
    );
    assert_eq!(empty.exit_code, 0);
    assert_eq!(
        empty.lines,
        ["Nothing to rescue: no window was parked offscreen."]
    );
    assert_eq!((calls.daemon, calls.standalone), (4, 0));
}

#[test]
fn rescue_daemon_failures_exit_one_without_a_standalone_fallback() {
    let mut calls = Calls::default();
    let denied = outcome_response(false, None, Some("Accessibility permission is not granted"));
    let denied = run_rescue(false, &mut calls, Ok(denied));
    assert_eq!(denied.exit_code, 1);
    assert_eq!(
        denied.lines,
        ["❌ Failed: Accessibility permission is not granted"]
    );
    let no_error = run_rescue(false, &mut calls, Ok(outcome_response(false, None, None)));
    assert_eq!(no_error.lines, ["❌ Failed: Unknown error"]);
    assert_eq!(no_error.exit_code, 1);
    for payload in [
        None,
        counts(4, 4, 4, 0).map(|mut value| {
            value.as_object_mut().expect("object").remove("moved");
            value
        }),
    ] {
        let missing = run_rescue(false, &mut calls, Ok(outcome_response(true, payload, None)));
        assert_eq!(missing.exit_code, 1);
        assert!(
            missing.lines[0].contains("returned no outcome counts"),
            "{:?}",
            missing.lines
        );
    }
    assert_eq!((calls.daemon, calls.standalone), (4, 0));
}

#[test]
fn rescue_falls_back_to_standalone_only_when_no_daemon_listens() {
    for kind in [io::ErrorKind::NotFound, io::ErrorKind::ConnectionRefused] {
        let mut calls = Calls::default();
        let output = execute_rescue(
            RescueCommand::Run { standalone: false },
            || {
                calls.daemon += 1;
                Err(rpc_error(kind))
            },
            || {
                calls.standalone += 1;
                Ok(RescueOutcome::new(4, 4, 4, 3))
            },
        );
        assert_eq!((calls.daemon, calls.standalone), (1, 1), "{kind:?}");
        assert_eq!(output.exit_code, 1, "{kind:?}");
        assert_eq!(output.lines.len(), 2, "{kind:?}");
        assert!(
            output.lines[0].starts_with("ℹ️ Slat daemon is not running"),
            "{:?}",
            output.lines
        );
        assert!(
            output.lines[1].starts_with("[standalone] "),
            "{:?}",
            output.lines
        );
    }
    let mut calls = Calls::default();
    let denied = execute_rescue(
        RescueCommand::Run { standalone: false },
        || {
            calls.daemon += 1;
            Err(rpc_error(io::ErrorKind::NotFound))
        },
        || {
            calls.standalone += 1;
            Err(ReadError::AccessibilityDenied)
        },
    );
    assert_eq!(denied.exit_code, 1);
    assert_eq!(
        denied.lines,
        [
            "ℹ️ Slat daemon is not running; running standalone rescue across all Spaces.",
            "❌ [standalone] Accessibility permission is not granted",
        ]
    );
}

#[test]
fn rescue_timeout_protocol_and_permission_errors_never_fall_back() {
    let errors = [
        RpcCallError::Timeout(io_error(io::ErrorKind::TimedOut)),
        RpcCallError::Protocol(io_error(io::ErrorKind::UnexpectedEof)),
        RpcCallError::Connect(io_error(io::ErrorKind::PermissionDenied)),
    ];
    for error in errors {
        let mut calls = Calls::default();
        let output = run_rescue(false, &mut calls, Err(error));
        assert_eq!((calls.daemon, calls.standalone), (1, 0));
        assert_eq!(output.exit_code, 1);
        assert!(output.lines[0].starts_with("❌ "), "{:?}", output.lines);
        assert!(
            output.lines[1].contains("slat rescue --standalone"),
            "{:?}",
            output.lines
        );
    }
}

#[test]
fn rescue_standalone_flag_skips_the_daemon_and_reports_read_errors() {
    let mut calls = Calls::default();
    let empty = run_rescue(
        true,
        &mut calls,
        Ok(outcome_response(true, counts(1, 1, 1, 0), None)),
    );
    assert_eq!((calls.daemon, calls.standalone), (0, 1));
    assert_eq!(empty.exit_code, 0);
    assert_eq!(
        empty.lines,
        ["[standalone] Nothing to rescue: no window was parked offscreen."]
    );

    let mut calls = Calls::default();
    let failed = execute_rescue(
        RescueCommand::Run { standalone: true },
        || {
            calls.daemon += 1;
            Ok(outcome_response(true, counts(1, 1, 1, 0), None))
        },
        || {
            calls.standalone += 1;
            Err(ReadError::Unavailable("window list".into()))
        },
    );
    assert_eq!((calls.daemon, calls.standalone), (0, 1));
    assert_eq!(failed.exit_code, 1);
    assert_eq!(failed.lines, ["❌ [standalone] window list is unavailable"]);
}

#[test]
fn rescue_argument_errors_are_usage_errors_and_help_exits_zero() {
    assert_eq!(run(&args(&["rescue", "--standalone", "--help"])), 0);
    assert_eq!(run(&args(&["rescue", "--standalone", "--standalone"])), 1);
    assert_eq!(run(&args(&["rescue", "--unknown"])), 1);
}

#[test]
fn profile_ratio_validation_is_strict_and_finite() {
    assert_eq!(parse_profile_ratio("0.25"), Some(0.25));
    assert_eq!(parse_profile_ratio("0.000001"), Some(0.000001));
    assert_eq!(parse_profile_ratio("0.999999"), Some(0.999999));
    for invalid in ["0", "1", "-0.1", "1.1", "NaN", "inf", "not-a-number"] {
        assert_eq!(parse_profile_ratio(invalid), None, "{invalid}");
    }
}

#[test]
fn fullscreen_cli_sends_each_method_and_accepts_the_outcome() {
    use super::cli::FullscreenCommand;
    use slat_ipc::{AfterResponse, RpcServer};
    for (command, expected_method) in [
        (FullscreenCommand::Enter, "enterFullscreen"),
        (FullscreenCommand::Exit, "exitFullscreen"),
        (FullscreenCommand::Toggle, "toggleFullscreen"),
    ] {
        let socket = std::env::temp_dir().join(format!(
            "slat-cli-fullscreen-{}-{expected_method}.sock",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&socket);
        let server = RpcServer::bind(&socket).unwrap();
        let handle = std::thread::spawn(move || {
            server
                .serve_next(|request| {
                    assert_eq!(request.method, expected_method);
                    (
                        RPCResponse::success(request.id, serde_json::json!({"outcome": "entered"})),
                        AfterResponse::Continue,
                    )
                })
                .unwrap();
        });
        let code = fullscreen_at(command, &socket);
        handle.join().unwrap();
        let _ = std::fs::remove_file(&socket);
        assert_eq!(code, 0, "{expected_method}");
    }
}

#[test]
fn window_action_cli_sends_each_method_and_accepts_the_outcome() {
    for (call, expected_method, expected_outcome) in [
        (
            close_window_at as fn(&std::path::Path) -> i32,
            "closeWindow",
            "closed",
        ),
        (quit_app_at, "quitApp", "terminated"),
    ] {
        let socket = std::env::temp_dir().join(format!(
            "slat-cli-window-action-{}-{expected_method}.sock",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&socket);
        let server = slat_ipc::RpcServer::bind(&socket).unwrap();
        let handle = std::thread::spawn(move || {
            server
                .serve_next(|request| {
                    assert_eq!(request.method, expected_method);
                    (
                        RPCResponse::success(
                            request.id,
                            serde_json::json!({"outcome": expected_outcome}),
                        ),
                        slat_ipc::AfterResponse::Continue,
                    )
                })
                .unwrap();
        });
        let code = call(&socket);
        handle.join().unwrap();
        let _ = std::fs::remove_file(&socket);
        assert_eq!(code, 0, "{expected_method}");
    }
}
