use super::{ReadError, WindowReading};
use crate::window::{LiveWindow, Window, WindowFilterOptions, WindowLimits};
use slat_core::{Point, ProcessId, Rect, WindowId};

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
    use super::super::super::{
        Phase, PlaceKind, PlaceRequest, Reach, Rect, WriteAxes, WriteIntent, WriteKind,
    };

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

    #[test]
    fn place_request_round_trips_into_the_equivalent_write_intent() {
        let request = PlaceRequest {
            frame: frame(),
            axes: WriteAxes::PositionOnly,
            reach: Reach::OffSpace,
            constrain: true,
            interactive: true,
            phase: Phase::Arrived,
            pid: Some(slat_core::ProcessId(77)),
            kind: PlaceKind::Place,
        };
        let intent = WriteIntent::from_place_request(&request);
        assert_eq!(intent.frame, frame());
        assert_eq!(
            intent.kind,
            WriteKind::Place {
                reach: Reach::OffSpace,
                clamping: true,
                pid: Some(slat_core::ProcessId(77)),
                interactive: true,
                axes: WriteAxes::PositionOnly,
            },
            "an ordinary placement keeps every field the legacy writer reads"
        );

        let park = WriteIntent::from_place_request(&PlaceRequest {
            kind: PlaceKind::Park,
            ..request
        });
        assert_eq!(park.kind, WriteKind::Park { interactive: true });
        assert_eq!(park.frame, frame());

        let unpark = WriteIntent::from_place_request(&PlaceRequest {
            kind: PlaceKind::Unpark,
            interactive: false,
            ..request
        });
        assert_eq!(unpark.kind, WriteKind::Unpark { interactive: false });
    }
}

/// Answers `window_server_frame` from a fixed table; every other read is
/// the trait default or an explicit "cannot answer".
struct FrameTableDesktop {
    frames: Vec<(WindowId, Rect)>,
}

impl WindowReading for FrameTableDesktop {
    fn windows(
        &self,
        _filter: WindowFilterOptions,
        _display: Option<&crate::DisplayId>,
    ) -> Result<Vec<Window>, ReadError> {
        Ok(Vec::new())
    }

    fn live_window(&self, _window_id: WindowId) -> Result<Option<LiveWindow>, ReadError> {
        Ok(None)
    }

    fn window_server_frame(&self, window_id: WindowId) -> Option<Rect> {
        self.frames
            .iter()
            .find(|(id, _)| *id == window_id)
            .map(|(_, frame)| *frame)
    }

    fn size_limits(&self, _window_id: WindowId) -> Result<WindowLimits, ReadError> {
        Err(ReadError::Unavailable("size limits".into()))
    }

    fn focused_window(&self) -> Result<Option<LiveWindow>, ReadError> {
        Ok(None)
    }

    fn window_ids_at(&self, _point: Point) -> Result<Vec<WindowId>, ReadError> {
        Ok(Vec::new())
    }
}

#[test]
fn window_server_windows_default_keeps_framed_windows_and_drops_the_rest() {
    let desktop = FrameTableDesktop {
        frames: vec![
            (WindowId(7), Rect::new(10.0, 20.0, 300.0, 200.0)),
            (WindowId(9), Rect::new(1.0, 2.0, 3.0, 4.0)),
        ],
    };
    let windows = desktop
        .window_server_windows(&[WindowId(7), WindowId(8), WindowId(9)])
        .unwrap();
    assert_eq!(windows.len(), 2, "a window without a frame is omitted");
    assert_eq!(
        windows[0],
        framed_window(WindowId(7), Rect::new(10.0, 20.0, 300.0, 200.0))
    );
    assert_eq!(
        windows[1],
        framed_window(WindowId(9), Rect::new(1.0, 2.0, 3.0, 4.0))
    );
}

#[test]
fn refresh_rate_default_reports_unreadable() {
    let desktop = FrameTableDesktop { frames: Vec::new() };
    assert_eq!(
        desktop.display_refresh_rate_hz(&crate::DisplayId("Main".into())),
        None,
        "the trait default must never invent a refresh rate"
    );
}

#[test]
fn window_server_windows_default_returns_empty_for_empty_input() {
    let desktop = FrameTableDesktop {
        frames: vec![(WindowId(7), Rect::new(10.0, 20.0, 300.0, 200.0))],
    };
    let windows = desktop.window_server_windows(&[]).unwrap();
    assert!(windows.is_empty());
}

/// The shape the default builds from a frame: identity and CoreGraphics
/// bounds are the only facts. The remaining fields pin the placeholders the
/// trait documents (`pid` 0, `layer` Normal, `is_on_screen` true), so a change
/// to those sentinels must also change the trait's doc comment.
fn framed_window(id: WindowId, cg_bounds: Rect) -> Window {
    Window {
        id,
        pid: ProcessId(0),
        app_name: None,
        layer: crate::WindowLayer::Normal,
        is_on_screen: true,
        snapshot: None,
        cg_bounds: Some(cg_bounds),
    }
}
