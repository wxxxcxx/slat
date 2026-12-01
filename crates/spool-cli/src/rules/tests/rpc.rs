use super::super::commands::run_with_socket;
use super::support::{report, temp_socket, undo};
use spool_ipc::{AfterResponse, DumpRule, RPCResponse, RpcServer, RuleDecisionReport};

#[test]
fn rules_commands_reject_bad_arguments_without_a_daemon() {
    let socket = temp_socket("args");
    for args in [
        vec!["explain"],
        vec!["undo"],
        vec!["explain", "not-a-number"],
        vec!["undo", "0x10"],
        vec!["explain", "7", "extra"],
        vec!["unknown", "7"],
    ] {
        let args = args.into_iter().map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(run_with_socket(&args, socket.clone()), 1, "{args:?}");
    }
    assert_eq!(run_with_socket(&["--help".to_owned()], socket), 0);
}

#[test]
fn explain_and_undo_report_daemon_unavailable() {
    // No listener exists on this path; the command must say so and not
    // panic or claim the work happened.
    let socket = temp_socket("missing");
    let _ = std::fs::remove_file(&socket);
    assert_eq!(
        run_with_socket(&["explain".to_owned(), "7".to_owned()], socket.clone()),
        1
    );
    assert_eq!(
        run_with_socket(&["undo".to_owned(), "7".to_owned()], socket),
        1
    );
}

#[test]
fn explain_reads_the_reports_the_daemon_sends() {
    let socket = temp_socket("explain");
    let server = RpcServer::bind(&socket).unwrap();
    let expected = report(Some(RuleDecisionReport {
        rule: Some(DumpRule {
            index: 3,
            name: Some("editor-first".into()),
            action: "slot".into(),
        }),
        application: Some("applied".into()),
        detail: None,
    }));
    let handler = expected.clone();
    let handle = std::thread::spawn(move || {
        server
            .serve_next(|request| {
                assert_eq!(request.method, "rulesExplain");
                assert_eq!(
                    request
                        .params
                        .as_ref()
                        .and_then(|params| params.get("windowId")),
                    Some(&"2".to_owned())
                );
                (
                    RPCResponse::success(request.id, serde_json::to_value(&handler).unwrap()),
                    AfterResponse::Continue,
                )
            })
            .unwrap();
    });
    let code = run_with_socket(&["explain".to_owned(), "2".to_owned()], socket.clone());
    handle.join().unwrap();
    let _ = std::fs::remove_file(&socket);
    assert_eq!(code, 0);
}

#[test]
fn undo_returns_nonzero_when_the_daemon_could_not_move_the_window() {
    let socket = temp_socket("undo");
    let server = RpcServer::bind(&socket).unwrap();
    let report = undo("notFound");
    let handle = std::thread::spawn(move || {
        server
            .serve_next(|request| {
                assert_eq!(request.method, "rulesUndo");
                (
                    RPCResponse::success(request.id, serde_json::to_value(&report).unwrap()),
                    AfterResponse::Continue,
                )
            })
            .unwrap();
    });
    let code = run_with_socket(&["undo".to_owned(), "7".to_owned()], socket.clone());
    handle.join().unwrap();
    let _ = std::fs::remove_file(&socket);
    assert_eq!(code, 1);
}

#[test]
fn explain_returns_nonzero_when_the_window_facts_are_unreadable() {
    let socket = temp_socket("explain-unreadable");
    let server = RpcServer::bind(&socket).unwrap();
    let mut unreadable = report(None);
    unreadable.exists = None;
    unreadable.facts = None;
    unreadable.notes = vec!["window facts are unreadable: timeout".into()];
    let handle = std::thread::spawn(move || {
        server
            .serve_next(|request| {
                (
                    RPCResponse::success(request.id, serde_json::to_value(&unreadable).unwrap()),
                    AfterResponse::Continue,
                )
            })
            .unwrap();
    });
    let code = run_with_socket(&["explain".to_owned(), "7".to_owned()], socket.clone());
    handle.join().unwrap();
    let _ = std::fs::remove_file(&socket);
    assert_eq!(code, 1);
}

#[test]
fn undo_partial_returns_nonzero_and_prints_the_detail() {
    let socket = temp_socket("undo-partial");
    let server = RpcServer::bind(&socket).unwrap();
    let mut report = undo("partial");
    report.detail = Some(
        "the window moved back, but the engine membership will be corrected by the next reconcile"
            .into(),
    );
    let handle = std::thread::spawn(move || {
        server
            .serve_next(|request| {
                (
                    RPCResponse::success(request.id, serde_json::to_value(&report).unwrap()),
                    AfterResponse::Continue,
                )
            })
            .unwrap();
    });
    let code = run_with_socket(&["undo".to_owned(), "7".to_owned()], socket.clone());
    handle.join().unwrap();
    let _ = std::fs::remove_file(&socket);
    assert_eq!(code, 1);
}
