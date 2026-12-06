use super::commands::{
    HELP, RescueCommand, RescueOutput, StatusOptions, display, execute_rescue, floating, layout,
    parse_floating_move_args, parse_profile_ratio, parse_rescue_options, parse_status_options,
    quit_exit_code, quit_message, rescue as run_rescue_command, space, status, tree,
};
use spool_domain::{ReadError, RescueOutcome};
use spool_ipc::{RPCResponse, RpcCallError};
use std::io;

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
            "⚠️  Spool daemon terminated, but 8 window(s) could not be moved back on ",
            "screen.\n   See `log show --predicate 'subsystem == \"com.spool\"'` for which ",
            "ones and why.",
        )
    );
    assert!(!failed.contains("✅"));
    assert_eq!(quit_message(0), "✅ Spool daemon terminated.");
}

#[test]
fn status_options_accept_each_flag_once_in_any_order() {
    let args = |raw: &[&str]| raw.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
    assert_eq!(
        parse_status_options(&args(&[])),
        Some(StatusOptions::default())
    );
    assert_eq!(
        parse_status_options(&args(&["--json"])),
        Some(StatusOptions {
            json: true,
            windows: false,
        })
    );
    assert_eq!(
        parse_status_options(&args(&["--windows"])),
        Some(StatusOptions {
            json: false,
            windows: true,
        })
    );
    let combined = Some(StatusOptions {
        json: true,
        windows: true,
    });
    assert_eq!(
        parse_status_options(&args(&["--json", "--windows"])),
        combined
    );
    assert_eq!(
        parse_status_options(&args(&["--windows", "--json"])),
        combined
    );
}

#[test]
fn status_options_reject_unknown_and_repeated_flags() {
    let args = |raw: &[&str]| raw.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
    for invalid in [
        vec!["--json", "--json"],
        vec!["--windows", "--windows"],
        vec!["--json", "extra"],
        vec!["--windows", "--json", "--json"],
        vec!["--dump"],
    ] {
        assert_eq!(parse_status_options(&args(&invalid)), None, "{invalid:?}");
    }
}

#[test]
fn status_help_and_argument_errors_do_not_need_a_daemon() {
    assert_eq!(status(&["--help".into()]), 0);
    for invalid in [vec!["--json", "--json"], vec!["unexpected"]] {
        let args = invalid
            .iter()
            .map(|arg| arg.to_string())
            .collect::<Vec<_>>();
        assert_eq!(status(&args), 1, "{invalid:?}");
    }
}

/// The standalone `dump` subcommand is gone; its layout output is reached
/// through `status --windows`, and the help text must not offer `dump`.
#[test]
fn help_no_longer_lists_a_dump_subcommand() {
    assert!(
        !HELP
            .lines()
            .any(|line| line.trim_start().starts_with("dump")),
        "{HELP}"
    );
    assert!(HELP.contains("status [--windows] [--json]"), "{HELP}");
}

#[test]
fn help_lists_the_rule_recovery_commands_and_distinguishes_rescue() {
    assert!(HELP.contains("rules explain <window-id>"), "{HELP}");
    assert!(HELP.contains("rules undo <window-id>"), "{HELP}");
    assert!(
        HELP.contains("Does not\n                    return a window a rule moved"),
        "rescue must not claim rules-undo coverage: {HELP}"
    );
    assert!(HELP.contains("rescue [--standalone]"), "{HELP}");
    assert!(HELP.contains("[standalone]"), "{HELP}");
}

fn rescue_args(raw: &[&str]) -> Vec<String> {
    raw.iter().map(|arg| arg.to_string()).collect()
}

#[test]
fn rescue_options_parse_flags_and_reject_unknown_or_repeated_ones() {
    let run = |standalone| RescueCommand::Run { standalone };
    assert_eq!(parse_rescue_options(&rescue_args(&[])), Ok(run(false)));
    assert_eq!(
        parse_rescue_options(&rescue_args(&["--standalone"])),
        Ok(run(true))
    );
    for help in ["--help", "-h"] {
        assert_eq!(
            parse_rescue_options(&rescue_args(&[help])),
            Ok(RescueCommand::Help)
        );
        assert_eq!(
            parse_rescue_options(&rescue_args(&["--standalone", help])),
            Ok(RescueCommand::Help)
        );
    }
    assert_eq!(
        parse_rescue_options(&rescue_args(&["--standalone", "--standalone"])),
        Err(
            "Duplicate option for rescue: '--standalone'\n\nUsage: spool rescue [--standalone]"
                .into()
        )
    );
    assert_eq!(
        parse_rescue_options(&rescue_args(&["--unknown"])),
        Err("Unknown option for rescue: '--unknown'\n\nUsage: spool rescue [--standalone]".into())
    );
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
#[derive(Default)]
struct Calls {
    daemon: usize,
    standalone: usize,
}

fn run_rescue(
    args: &[&str],
    calls: &mut Calls,
    daemon: Result<RPCResponse, RpcCallError>,
) -> RescueOutput {
    execute_rescue(
        &rescue_args(args),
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
        &[],
        &mut calls,
        Ok(outcome_response(true, counts(4, 4, 4, 0), None)),
    );
    assert_eq!(complete.exit_code, 0);
    assert_eq!(
        complete.lines,
        ["✅ Rescued all offscreen parked windows to visible screen area. Moved 4 window(s)."]
    );

    let partial = run_rescue(
        &[],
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
        &[],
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
        &[],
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
    let denied = run_rescue(&[], &mut calls, Ok(denied));
    assert_eq!(denied.exit_code, 1);
    assert_eq!(
        denied.lines,
        ["❌ Failed: Accessibility permission is not granted"]
    );
    let no_error = run_rescue(&[], &mut calls, Ok(outcome_response(false, None, None)));
    assert_eq!(no_error.lines, ["❌ Failed: Unknown error"]);
    assert_eq!(no_error.exit_code, 1);
    for payload in [
        None,
        counts(4, 4, 4, 0).map(|mut value| {
            value.as_object_mut().expect("object").remove("moved");
            value
        }),
    ] {
        let missing = run_rescue(&[], &mut calls, Ok(outcome_response(true, payload, None)));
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
            &rescue_args(&[]),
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
            output.lines[0].starts_with("ℹ️ Spool daemon is not running"),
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
        &rescue_args(&[]),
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
            "ℹ️ Spool daemon is not running; running standalone rescue across all Spaces.",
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
        let output = run_rescue(&[], &mut calls, Err(error));
        assert_eq!((calls.daemon, calls.standalone), (1, 0));
        assert_eq!(output.exit_code, 1);
        assert!(output.lines[0].starts_with("❌ "), "{:?}", output.lines);
        assert!(
            output.lines[1].contains("spool rescue --standalone"),
            "{:?}",
            output.lines
        );
    }
}

#[test]
fn rescue_standalone_flag_skips_the_daemon_and_reports_read_errors() {
    let mut calls = Calls::default();
    let empty = run_rescue(
        &["--standalone"],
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
        &rescue_args(&["--standalone"]),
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
fn rescue_help_and_argument_errors_do_not_need_a_daemon() {
    for help in ["--help", "-h", "--standalone --help"] {
        let mut calls = Calls::default();
        let output = run_rescue(
            &help.split(' ').collect::<Vec<_>>(),
            &mut calls,
            Ok(outcome_response(true, None, None)),
        );
        assert_eq!(output.exit_code, 0, "{help}");
        assert_eq!(output.lines.len(), 1, "{help}");
        let help_text = &output.lines[0];
        assert!(
            help_text.starts_with("Usage: spool rescue [--standalone]"),
            "{help}"
        );
        assert!(help_text.contains("--standalone"), "{help}");
        assert!(help_text.contains("[standalone]"), "{help}");
        assert!(help_text.contains("rules undo <window-id>"), "{help}");
        assert_eq!((calls.daemon, calls.standalone), (0, 0), "{help}");
    }
    for invalid in ["--standalone --standalone", "--unknown"] {
        let mut calls = Calls::default();
        let output = run_rescue(
            &invalid.split(' ').collect::<Vec<_>>(),
            &mut calls,
            Ok(outcome_response(true, None, None)),
        );
        assert_eq!(output.exit_code, 1, "{invalid}");
        assert!(output.lines[0].starts_with("❌ "), "{invalid}");
        assert_eq!((calls.daemon, calls.standalone), (0, 0), "{invalid}");
    }
    for help in ["--help", "-h"] {
        assert_eq!(run_rescue_command(&[help.to_string()]), 0, "{help}");
    }
    assert_eq!(run_rescue_command(&["--unknown".into()]), 1);
}

#[test]
fn nested_space_and_display_help_do_not_require_a_daemon() {
    for help in ["--help", "-h", "help"] {
        assert_eq!(space(&[help.to_string()]), 0, "space {help}");
        assert_eq!(display(&[help.to_string()]), 0, "display {help}");
        assert_eq!(
            space(&["move".to_string(), help.to_string()]),
            0,
            "space move {help}"
        );
        assert_eq!(
            display(&["move".to_string(), help.to_string()]),
            0,
            "display move {help}"
        );
        assert_eq!(tree(&[help.to_string()]), 0, "tree {help}");
        assert_eq!(layout(&[help.to_string()]), 0, "layout {help}");
        assert_eq!(
            layout(&["swap".to_string(), help.to_string()]),
            0,
            "layout swap {help}"
        );
        assert_eq!(
            layout(&["profile".to_string(), "set".to_string(), help.to_string()]),
            0,
            "layout profile set {help}"
        );
        assert_eq!(floating(&[help.to_string()]), 0, "floating {help}");
        assert_eq!(
            floating(&["move".to_string(), help.to_string()]),
            0,
            "floating move {help}"
        );
    }
}

#[test]
fn floating_move_arguments_require_one_finite_dx_and_dy_pair() {
    assert_eq!(
        parse_floating_move_args(&[
            "move".into(),
            "--dx".into(),
            "-24.5".into(),
            "--dy".into(),
            "13".into(),
        ]),
        Some((-24.5, 13.0))
    );
    assert_eq!(
        parse_floating_move_args(&[
            "move".into(),
            "--dy".into(),
            "13".into(),
            "--dx".into(),
            "-24.5".into(),
        ]),
        Some((-24.5, 13.0))
    );
    for args in [
        vec!["move", "--dx", "1"],
        vec!["move", "--dy", "1"],
        vec!["move", "--dx", "NaN", "--dy", "1"],
        vec!["move", "--dx", "1", "--dy", "inf"],
        vec!["move", "--dx", "1", "--dx", "2"],
        vec!["move", "--dx", "1", "--dy", "2", "extra"],
        vec!["not-move", "--dx", "1", "--dy", "2"],
    ] {
        let args = args.into_iter().map(str::to_string).collect::<Vec<_>>();
        assert_eq!(parse_floating_move_args(&args), None, "{args:?}");
    }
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
