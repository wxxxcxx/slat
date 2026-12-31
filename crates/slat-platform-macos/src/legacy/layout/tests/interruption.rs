/// Ticket 06: the interrupt hand-back contract.
#[cfg(test)]
mod interruption_tests {
    use crate::legacy::layout::InterruptibleLayoutPresentation;
    use crate::legacy::{InstantPresentation, LayoutPresentation, LogicalWindowId};

    /// The stateless strategy has no interrupted animation to hand back and
    /// holds no timeline: the default keeps the closed-switch path structurally
    /// free of interruption knowledge.
    #[test]
    fn the_instant_presentation_has_no_interrupted_animation() {
        let mut instant = InstantPresentation;
        assert_eq!(instant.interrupt(LogicalWindowId(1)), None);
        assert!(instant.is_idle());
    }
}
