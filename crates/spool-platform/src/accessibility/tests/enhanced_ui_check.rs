use super::support::RecordedSink;
use crate::accessibility::element::check_enhanced_ui;
use crate::accessibility::enhanced_ui_report::{
    ENHANCED_UI_RESTORE_FAILED_MESSAGE, ENHANCED_UI_UNWRITABLE_MESSAGE, EnhancedUiReporter,
};
use spool_domain::{DiagnosticLevel, ProcessId, WindowWriteError};
use std::cell::RefCell;

/// A scripted application element: what the attribute reads and which writes
/// it refuses. `-25208 kAXErrorNotImplemented` is what every probed
/// application returns for this attribute on macOS 27.
struct Script {
    pid: ProcessId,
    read: Option<bool>,
    refuse: Vec<bool>,
    reads: RefCell<usize>,
    writes: RefCell<Vec<bool>>,
}

impl Script {
    fn new(pid: i32, read: Option<bool>, refuse: &[bool]) -> Self {
        Self {
            pid: ProcessId(pid),
            read,
            refuse: refuse.to_vec(),
            reads: RefCell::new(0),
            writes: RefCell::new(Vec::new()),
        }
    }

    fn run(&self, reporter: Option<&EnhancedUiReporter>) {
        check_enhanced_ui(
            reporter,
            self.pid,
            || {
                *self.reads.borrow_mut() += 1;
                self.read
            },
            |value| {
                self.writes.borrow_mut().push(value);
                if self.refuse.contains(&value) {
                    Err(WindowWriteError::Platform("-25208".into()))
                } else {
                    Ok(())
                }
            },
        );
    }
}

/// The frame write does not depend on this attribute, so a refused disable is
/// a bounded `Notice` naming the application, not an error that would fail the
/// write. Turning the attribute off and back on would be pointless here: it
/// never turned off.
#[test]
fn a_refused_disable_is_a_notice_and_the_restore_is_never_attempted() {
    let diagnostics = RecordedSink::sink();
    let reporter = EnhancedUiReporter::new(Some(diagnostics.handle()));
    let script = Script::new(91_101, Some(true), &[false]);
    script.run(Some(&reporter));
    assert_eq!(
        *script.writes.borrow(),
        vec![false],
        "no restore after a disable that never took"
    );
    assert_eq!(*script.reads.borrow(), 1);
    assert_eq!(
        diagnostics.lines(ENHANCED_UI_UNWRITABLE_MESSAGE),
        vec![(DiagnosticLevel::Notice, "91101".into())],
        "one bounded Notice naming the application"
    );
}

/// This host reads the attribute back as `true` after a refused restore, which
/// once turned that into a confirmed success. The write's own answer decides.
#[test]
fn a_writable_attribute_is_turned_off_and_restored_by_the_write_result() {
    let diagnostics = RecordedSink::sink();
    let reporter = EnhancedUiReporter::new(Some(diagnostics.handle()));
    let script = Script::new(91_102, Some(true), &[]);
    script.run(Some(&reporter));
    assert_eq!(*script.writes.borrow(), vec![false, true]);
    assert_eq!(
        *script.reads.borrow(),
        1,
        "no readback confirms the restore"
    );
    assert!(diagnostics.events().is_empty());
}

#[test]
fn a_refused_restore_is_an_error_naming_the_application() {
    let diagnostics = RecordedSink::sink();
    let reporter = EnhancedUiReporter::new(Some(diagnostics.handle()));
    let script = Script::new(91_103, Some(true), &[true]);
    script.run(Some(&reporter));
    assert_eq!(
        diagnostics.lines(ENHANCED_UI_RESTORE_FAILED_MESSAGE),
        vec![(DiagnosticLevel::Error, "91103".into())]
    );
}

#[test]
fn an_absent_or_already_off_attribute_is_left_alone() {
    let diagnostics = RecordedSink::sink();
    let reporter = EnhancedUiReporter::new(Some(diagnostics.handle()));
    for (pid, read) in [(91_104, None), (91_105, Some(false))] {
        let script = Script::new(pid, read, &[false, true]);
        script.run(Some(&reporter));
        assert!(script.writes.borrow().is_empty(), "nothing to turn off");
    }
    assert!(diagnostics.events().is_empty());
}

/// A host with no installed sink reports nothing, and the probe leaves the
/// application alone instead of toggling an attribute nobody will learn about.
#[test]
fn an_unhosted_probe_writes_nothing() {
    let script = Script::new(91_106, Some(true), &[false, true]);
    script.run(None);
    assert_eq!(*script.reads.borrow(), 1);
    assert!(script.writes.borrow().is_empty());
}
