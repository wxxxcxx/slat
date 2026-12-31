/// The look of the source window's lifted stand-in while a Slot Drag follows
/// the pointer (`.scratch/window-drag-redesign/spec.md` §2.2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlotDragLiftSpec {
    /// The lifted cover's scale relative to the source Slot: `0.95`.
    pub scale: f64,
    /// The lifted cover's window alpha while it follows the pointer.
    pub alpha: f64,
    /// The flight to the landing Slot when the drag releases, in ms.
    pub landing_duration_ms: u64,
}

impl Default for SlotDragLiftSpec {
    fn default() -> Self {
        Self {
            scale: 0.95,
            alpha: 0.92,
            landing_duration_ms: 180,
        }
    }
}
