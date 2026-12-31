use super::*;
use crate::identity::WindowIdentityRegistry;

pub(crate) trait EngineDesktop:
    WindowReading
    + DisplayAndSpaceReading
    + PointerReading
    + PointerWriting
    + SpaceSwitching
    + WindowSpaceMoving
{
}

/// The shutdown restore pass, injected by the composition root.
///
/// Production supplies a runner that groups candidates by application and
/// restores different applications concurrently; unit tests keep the
/// single-threaded `RestoreService` because their ports are `Rc` fakes. The
/// host itself only knows this seam, so the shutdown lifecycle is identical in
/// both cases.
pub(crate) trait GracefulRestoreRunner {
    /// Give the runner the identity snapshot the shutdown pass translates
    /// through. Runners that read no ports keep the default no-op.
    fn bind_identity(&mut self, _identity: WindowIdentityRegistry) {}
    fn restore(&self, managed: &[LogicalWindowId], parked: &[LogicalWindowId]) -> usize;
}

/// The plain registry writer: logical domain ids translated to platform
/// surfaces by the identity registry.
pub(super) fn registry_writer<'a, W: WindowWriting>(
    writer: &'a W,
    identity: &'a WindowIdentityRegistry,
) -> registry_ports::RegistryWriter<'a, W> {
    registry_ports::RegistryWriter::new(writer, identity)
}

/// The settled/interactive writer chain without the interactive-path flag:
/// registry translation followed by the control grace seam.
pub(super) fn control_grace_writer<'a, W: WindowWriting>(
    writer: &'a W,
    identity: &'a WindowIdentityRegistry,
    grace: ControlGrace,
) -> standins::ControlGraceWriter<registry_ports::RegistryWriter<'a, W>> {
    standins::ControlGraceWriter::new(registry_writer(writer, identity), grace)
}

/// The interactive pass's full writer chain: registry translation, the
/// interactive-path flag rewrite, then the control grace seam.
pub(super) fn interactive_control_grace_writer<'a, W: WindowWriting>(
    writer: &'a W,
    identity: &'a WindowIdentityRegistry,
    grace: ControlGrace,
) -> standins::ControlGraceWriter<registry_ports::RegistryWriter<'a, W>> {
    standins::ControlGraceWriter::new_interactive(registry_writer(writer, identity), grace)
}

impl<T> EngineDesktop for T where
    T: WindowReading
        + DisplayAndSpaceReading
        + PointerReading
        + PointerWriting
        + SpaceSwitching
        + WindowSpaceMoving
{
}

#[cfg(test)]
mod tests {
    use super::super::standins::ControlGrace;
    use super::standins::ControlGraceWriter;
    use slat_platform_api::legacy::{
        Rect, WindowId, WindowWriteError, WindowWriting, WriteAxes, WriteIntent, WriteKind,
    };
    use std::cell::RefCell;

    /// Records every intent it is handed, so the wrapper's effect on the
    /// intent is the only thing under test.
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
        let writer = ControlGraceWriter::new_interactive(&inner, ControlGrace::empty());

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
}
