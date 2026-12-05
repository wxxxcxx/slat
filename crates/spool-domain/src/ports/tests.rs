use super::ReadError;

#[test]
fn read_failures_have_distinguishable_messages() {
    assert_eq!(
        ReadError::AccessibilityDenied.to_string(),
        "Accessibility permission is not granted"
    );
    assert_eq!(
        ReadError::Timeout("window read".into()).to_string(),
        "window read timed out"
    );
    assert_eq!(
        ReadError::Unavailable("window constraints".into()).to_string(),
        "window constraints is unavailable"
    );
}

mod write_axes {
    use super::super::super::{Rect, WriteAxes, WriteIntent, WriteKind};

    fn frame() -> Rect {
        Rect::new(10.0, 20.0, 300.0, 200.0)
    }

    #[test]
    fn place_defaults_to_the_full_protocol() {
        let intent = WriteIntent::place(frame(), false);
        assert_eq!(intent.axes(), WriteAxes::Full);
        assert_eq!(WriteAxes::default(), WriteAxes::Full);
    }

    #[test]
    fn with_axes_narrows_a_placement() {
        let intent = WriteIntent::place(frame(), false).with_axes(WriteAxes::PositionOnly);
        assert_eq!(intent.axes(), WriteAxes::PositionOnly);
        assert_eq!(intent.frame, frame(), "narrowing keeps the frame");
        assert!(
            matches!(
                intent.kind,
                WriteKind::Place {
                    axes: WriteAxes::PositionOnly,
                    ..
                }
            ),
            "the narrowed axes live on the placement kind"
        );
    }

    #[test]
    fn with_axes_leaves_a_park_full() {
        let intent = WriteIntent::park(frame()).with_axes(WriteAxes::SizeOnly);
        assert_eq!(
            intent.axes(),
            WriteAxes::Full,
            "parking geometry is always one whole frame"
        );
    }
}
