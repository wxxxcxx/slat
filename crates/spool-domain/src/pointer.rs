//! Event-time pointer values observed by Spool.
//!
//! Spool only observes native mouse events; it never consumes, rewrites, or
//! replays them. Slot Drag and Split Handle gestures are derived from these
//! values by `EngineHost`, never from live global pointer reads.

use crate::{KeyModifiers, Point};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerOrigin {
    Global,
    Local,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PointerEvent {
    MouseDown {
        modifiers: KeyModifiers,
        origin: PointerOrigin,
        point: Point,
    },
    MouseDragged {
        origin: PointerOrigin,
        point: Point,
    },
    MouseMoved {
        origin: PointerOrigin,
        point: Point,
    },
    MouseUp {
        origin: PointerOrigin,
        point: Point,
    },
}
