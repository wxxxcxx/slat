//! The one read seam the Overlay Reveal module needs: the window-stack
//! hit-test order and the pointer location.
//!
//! `EngineDesktop` supplies both; test fakes supply their own, so the module
//! never depends on the full desktop port.

use slat_platform_api::legacy::{Point, PointerReading, ReadError, Window, WindowReading};

pub(crate) trait HandleFrameReading {
    fn handle_hit_test_order(&self) -> Result<Vec<Window>, ReadError>;
    fn handle_pointer_location(&self) -> Result<Point, ReadError>;
}

impl<T> HandleFrameReading for T
where
    T: WindowReading + PointerReading,
{
    fn handle_hit_test_order(&self) -> Result<Vec<Window>, ReadError> {
        WindowReading::window_hit_test_order(self)
    }

    fn handle_pointer_location(&self) -> Result<Point, ReadError> {
        PointerReading::pointer_location(self)
    }
}
