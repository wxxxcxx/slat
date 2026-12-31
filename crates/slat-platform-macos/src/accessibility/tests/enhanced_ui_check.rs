use crate::accessibility::enhanced_ui_guard::{
    Capability, EnhancedUiIo, Hold, restore, suppress, with_write_suppression_with,
};
use crate::accessibility::enhanced_ui_report::{
    ENHANCED_UI_RESTORE_FAILED_MESSAGE, ENHANCED_UI_UNWRITABLE_MESSAGE, EnhancedUiReporter,
};
use crate::accessibility::tests::support::RecordedSink;
use slat_platform_api::legacy::{ProcessId, WindowWriteError};
use std::cell::RefCell;

/// A scripted application: the value it serves, which writes it ignores,
/// and every call it saw. Its writes always answer `-25208`, landed or
/// not, exactly like the host.
struct Script {
    value: RefCell<bool>,
    ignored: Vec<bool>,
    calls: RefCell<Vec<String>>,
}

impl Script {
    fn new(value: bool, ignored: &[bool]) -> Self {
        Self {
            value: RefCell::new(value),
            ignored: ignored.to_vec(),
            calls: RefCell::new(Vec::new()),
        }
    }

    fn writes(&self) -> Vec<bool> {
        self.calls
            .borrow()
            .iter()
            .filter_map(|call| match call.as_str() {
                "write:false" => Some(false),
                "write:true" => Some(true),
                _ => None,
            })
            .collect()
    }

    fn reads(&self) -> usize {
        self.calls
            .borrow()
            .iter()
            .filter(|call| call == &"read")
            .count()
    }
}

impl EnhancedUiIo for Script {
    fn read(&self) -> Option<bool> {
        self.calls.borrow_mut().push("read".into());
        Some(*self.value.borrow())
    }

    fn write(&self, value: bool) -> Result<(), WindowWriteError> {
        self.calls.borrow_mut().push(format!("write:{value}"));
        if !self.ignored.contains(&value) {
            *self.value.borrow_mut() = value;
        }
        Err(WindowWriteError::Platform("-25208".into()))
    }
}

fn reporter() -> (EnhancedUiReporter, std::sync::Arc<RecordedSink>) {
    let sink = RecordedSink::sink();
    (EnhancedUiReporter::new(Some(sink.handle())), sink)
}

/// `-25208` must never decide anything: the readback says false, so the
/// suppression is real, restoration follows the scope, and nothing is
/// reported.
#[test]
fn a_landed_write_despite_25208_is_a_suppression() {
    let (reporter, sink) = reporter();
    let script = Script::new(true, &[]);
    let mut hold = Hold::default();

    suppress(ProcessId(92_001), &mut hold, Some(&reporter), &script);

    assert_eq!(script.writes(), vec![false]);
    assert!(!*script.value.borrow(), "the write landed");
    assert_eq!(hold.capability, Capability::Suppressible);
    assert!(hold.active, "the restore is owed");
    assert!(sink.events().is_empty(), "a landed write is not a failure");

    restore(ProcessId(92_001), &mut hold, Some(&reporter), &script);
    assert_eq!(script.writes(), vec![false, true]);
    assert!(*script.value.borrow());
    assert!(!hold.active, "the restore was paid");
}

/// An application whose readback stays `true` is learned once: one write,
/// one bounded Notice, and no Accessibility call at all afterwards.
#[test]
fn an_unwritable_application_is_reported_and_then_never_tried_again() {
    let (reporter, sink) = reporter();
    let script = Script::new(true, &[false]);
    let mut hold = Hold::default();

    suppress(ProcessId(92_002), &mut hold, Some(&reporter), &script);
    assert_eq!(hold.capability, Capability::Unwritable);
    assert!(!hold.active, "nothing was turned off, so nothing is owed");
    assert_eq!(
        sink.lines(ENHANCED_UI_UNWRITABLE_MESSAGE),
        vec![(
            slat_platform_api::legacy::DiagnosticLevel::Notice,
            "92002".into()
        )]
    );

    let calls_before = script.calls.borrow().len();
    suppress(ProcessId(92_002), &mut hold, Some(&reporter), &script);
    assert_eq!(
        script.calls.borrow().len(),
        calls_before,
        "an unwritable application is not probed again"
    );
}

/// An application already serving `false` is left alone: nothing was turned
/// off, so nothing may be turned on at the end.
#[test]
fn an_application_already_serving_false_is_not_restored_to_true() {
    let (reporter, sink) = reporter();
    let script = Script::new(false, &[]);
    let mut hold = Hold::default();

    suppress(ProcessId(92_003), &mut hold, Some(&reporter), &script);

    assert!(script.writes().is_empty(), "no write was needed");
    assert!(!hold.active);
    assert!(sink.events().is_empty());
}

/// A restore the application ignores is one Error, and the probe does not
/// pretend it landed just because the write answered.
#[test]
fn a_refused_restore_is_one_error_per_application() {
    let (reporter, sink) = reporter();
    let script = Script::new(true, &[true]);
    let mut hold = Hold::default();
    suppress(ProcessId(92_004), &mut hold, Some(&reporter), &script);
    restore(ProcessId(92_004), &mut hold, Some(&reporter), &script);
    restore(ProcessId(92_004), &mut hold, Some(&reporter), &script);

    assert_eq!(
        sink.lines(ENHANCED_UI_RESTORE_FAILED_MESSAGE),
        vec![(
            slat_platform_api::legacy::DiagnosticLevel::Error,
            "92004".into()
        )]
    );
    assert!(
        !*script.value.borrow(),
        "the refused restore left the application's animation off"
    );
}

/// Historical name kept for test identity; concurrent park/unpark scopes share one hold:
/// inner scope costs no Accessibility call, and the attribute comes back only
/// when the last scope closes.
#[test]
fn two_timelines_share_one_suppression_and_restore_on_the_last_end() {
    let (reporter, sink) = reporter();
    let script = Script::new(true, &[]);
    let pid = ProcessId(92_005);

    with_write_suppression_with(pid, &script, Some(&reporter), || {
        let after_first = script.calls.borrow().len();
        with_write_suppression_with(pid, &script, Some(&reporter), || {
            assert_eq!(
                script.calls.borrow().len(),
                after_first,
                "an open hold costs no further Accessibility calls"
            );
            assert!(
                !*script.value.borrow(),
                "the enclosed write runs with the application's animation off"
            );
        });
        assert_eq!(
            script.calls.borrow().len(),
            after_first,
            "closing an inner scope keeps the outer hold open"
        );
        assert!(!*script.value.borrow(), "the outer scope still holds it");
    });
    assert_eq!(script.writes(), vec![false, true]);
    assert!(
        *script.value.borrow(),
        "the last close restores the application"
    );
    assert!(sink.events().is_empty());
}

/// Historical name kept for test identity; a wrapped write inside an open
/// park/unpark scope rides the hold: it neither turns the attribute off again
/// nor restores it when it closes.
#[test]
fn a_one_off_write_inside_a_timeline_costs_no_extra_accessibility_call() {
    let (reporter, _sink) = reporter();
    let script = Script::new(true, &[]);
    let pid = ProcessId(92_006);

    with_write_suppression_with(pid, &script, Some(&reporter), || {
        let calls_before = script.calls.borrow().len();
        with_write_suppression_with(pid, &script, Some(&reporter), || {
            assert!(
                !*script.value.borrow(),
                "the enclosed write runs with the application's animation off"
            );
        });
        assert_eq!(
            script.calls.borrow().len(),
            calls_before,
            "the inner scope costs no Accessibility call"
        );
        assert!(!*script.value.borrow(), "the outer scope still holds it");
    });
    assert_eq!(script.writes(), vec![false, true]);
}

/// A one-off write alone opens and closes its own scope, including when the
/// enclosed frame write fails: the restore runs either way.
#[test]
fn a_one_off_write_restores_after_a_failed_frame_write() {
    let (reporter, sink) = reporter();
    let script = Script::new(true, &[]);
    let outcome: Result<(), WindowWriteError> =
        with_write_suppression_with(ProcessId(92_007), &script, Some(&reporter), || {
            Err(WindowWriteError::AccessibilityDenied)
        });

    assert!(outcome.is_err(), "the frame write's error is unchanged");
    assert_eq!(script.writes(), vec![false, true]);
    assert!(*script.value.borrow());
    assert!(sink.events().is_empty());
}

/// Without a sink the capability fact is still learned and the attribute
/// is still restored: diagnostics are optional, the state machine is not.
#[test]
fn without_a_reporter_the_suppression_still_wraps_the_write() {
    let script = Script::new(true, &[false]);

    with_write_suppression_with(ProcessId(92_008), &script, None, || {
        assert!(*script.value.borrow(), "the script refused the write");
    });

    assert_eq!(
        script.writes(),
        vec![false],
        "no restore for a refused write"
    );
    assert_eq!(script.reads(), 2, "read, then read back after the write");
    assert!(*script.value.borrow(), "the script refused the write");
}

/// A refused disable is the only case that leaves the attribute alone:
/// the readback stayed `true`, so there is nothing to restore and the fact is
/// a bounded `Notice`, not an error that would fail the write.
#[test]
fn a_refused_disable_is_a_notice_and_the_restore_is_never_attempted() {
    let (reporter, sink) = reporter();
    let script = Script::new(true, &[false]);
    let mut hold = Hold::default();

    suppress(ProcessId(91_101), &mut hold, Some(&reporter), &script);

    assert_eq!(script.writes(), vec![false], "one write, no restore");
    assert!(!hold.active, "a disable that never took owes no restore");
    assert_eq!(
        sink.lines(ENHANCED_UI_UNWRITABLE_MESSAGE),
        vec![(
            slat_platform_api::legacy::DiagnosticLevel::Notice,
            "91101".into()
        )],
        "one bounded Notice naming the application"
    );
}

/// The attribute is turned off and restored around the write. The name predates
/// Item #166, when the probe judged the AXError; the judgement is the readback
/// now, because `-25208` describes the write path and not the value (the
/// migration ledger forbids renaming a test without replacement evidence).
#[test]
fn a_writable_attribute_is_turned_off_and_restored_by_the_write_result() {
    let (reporter, sink) = reporter();
    let script = Script::new(true, &[]);
    let mut hold = Hold::default();

    suppress(ProcessId(91_102), &mut hold, Some(&reporter), &script);
    restore(ProcessId(91_102), &mut hold, Some(&reporter), &script);

    assert_eq!(script.writes(), vec![false, true]);
    assert_eq!(
        script.reads(),
        3,
        "read, readback, then the restore readback"
    );
    assert!(sink.events().is_empty(), "a landed pair is not a failure");
}

/// A restore the application ignores is one `Error` per application.
#[test]
fn a_refused_restore_is_an_error_naming_the_application() {
    let (reporter, sink) = reporter();
    let script = Script::new(true, &[true]);
    let mut hold = Hold::default();
    suppress(ProcessId(91_103), &mut hold, Some(&reporter), &script);
    restore(ProcessId(91_103), &mut hold, Some(&reporter), &script);

    assert_eq!(
        sink.lines(ENHANCED_UI_RESTORE_FAILED_MESSAGE),
        vec![(
            slat_platform_api::legacy::DiagnosticLevel::Error,
            "91103".into()
        )]
    );
}

/// An absent attribute or one already serving `false` is left alone: nothing
/// was turned off, so nothing may be turned on afterwards.
#[test]
fn an_absent_or_already_off_attribute_is_left_alone() {
    let (reporter, sink) = reporter();
    for (pid, script) in [
        (91_104, Script::new(false, &[])),
        (91_105, Script::new(false, &[])),
    ] {
        let mut hold = Hold::default();
        suppress(ProcessId(pid), &mut hold, Some(&reporter), &script);
        assert!(script.writes().is_empty(), "nothing to turn off");
        assert!(!hold.active, "nothing is owed");
    }
    assert!(sink.events().is_empty());
}

/// Without a sink there is no log for the capability fact, but the suppression
/// still wraps the write: diagnostics are optional, the state machine is not.
#[test]
fn an_unhosted_probe_writes_nothing() {
    let refused = Script::new(true, &[false]);
    let mut hold = Hold::default();
    suppress(ProcessId(91_106), &mut hold, None, &refused);
    assert_eq!(refused.writes(), vec![false], "one attempt, no restore");
    assert!(!hold.active);

    let landed = Script::new(true, &[]);
    let mut hold = Hold::default();
    suppress(ProcessId(91_107), &mut hold, None, &landed);
    restore(ProcessId(91_107), &mut hold, None, &landed);
    assert_eq!(landed.writes(), vec![false, true], "the pair still runs");
}
