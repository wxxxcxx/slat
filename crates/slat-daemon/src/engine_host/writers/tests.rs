use super::super::standins::ControlGrace;
use super::WriterChain;
use slat_platform_api::legacy::{
    Rect, WindowId, WindowWriteError, WindowWriting, WriteAxes, WriteIntent, WriteKind,
};
use std::cell::RefCell;

#[derive(Default)]
struct RecordingWriter {
    intents: RefCell<Vec<WriteIntent>>,
}

impl WindowWriting for RecordingWriter {
    fn write(&self, _window_id: WindowId, intent: WriteIntent) -> Result<(), WindowWriteError> {
        self.intents.borrow_mut().push(intent);
        Ok(())
    }

    fn raise(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Ok(())
    }

    fn activate(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Ok(())
    }

    fn minimize(&self, _window_id: WindowId) -> Result<(), WindowWriteError> {
        Ok(())
    }
}

fn frame() -> Rect {
    Rect::new(10.0, 20.0, 300.0, 200.0)
}

#[test]
fn the_interactive_wrapper_keeps_the_narrowed_axes() {
    let inner = RecordingWriter::default();
    let writer = WriterChain::for_interactive_test(&inner, ControlGrace::empty());

    for axes in [
        WriteAxes::PositionOnly,
        WriteAxes::SizeOnly,
        WriteAxes::Full,
    ] {
        assert!(
            writer
                .write(
                    WindowId(1),
                    WriteIntent::place(frame(), false).with_axes(axes),
                )
                .is_ok()
        );
    }

    let intents = inner.intents.borrow();
    let recorded: Vec<WriteAxes> = intents.iter().map(WriteIntent::axes).collect();
    assert_eq!(
        recorded,
        vec![
            WriteAxes::PositionOnly,
            WriteAxes::SizeOnly,
            WriteAxes::Full
        ],
        "the assembly point only rewrites `interactive`, never the axes"
    );
    assert!(
        intents.iter().all(|intent| matches!(
            intent.kind,
            WriteKind::Place {
                interactive: true,
                ..
            }
        )),
        "the assembly point still forces the interactive path"
    );
}
