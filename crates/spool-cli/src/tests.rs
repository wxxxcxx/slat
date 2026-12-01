use super::commands::{
    HELP, StatusOptions, display, floating, layout, parse_floating_move_args, parse_profile_ratio,
    parse_status_options, quit_exit_code, quit_message, space, status, tree,
};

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
        HELP.contains("does not\n                    return a window a rule moved"),
        "rescue must not claim rules-undo coverage: {HELP}"
    );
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
