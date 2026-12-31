//! Zero-flash direct presentation on a non-active Space (ADR-0024 amendment).

use slat_platform_api::legacy::SpaceId;

/// The observable platform steps of the zero-flash creation sequence.
pub(super) trait ZeroFlashOps {
    fn create_at_offscreen(&mut self);
    fn set_alpha(&mut self, alpha: f64);
    fn apply_content_and_chrome(&mut self);
    fn order_front(&mut self);
    fn move_to_space(&mut self, target_space: SpaceId) -> bool;
    fn set_frame(&mut self);
    fn retire_created(&mut self);
}

/// Order: create off-screen at alpha 0 -> apply content/chrome -> order front
/// -> move to target Space with readback -> set final frame -> alpha 1.
/// A failed move retires the freshly created window immediately.
pub(super) fn present_zero_flash<O: ZeroFlashOps>(ops: &mut O, target_space: SpaceId) -> bool {
    ops.create_at_offscreen();
    ops.set_alpha(0.0);
    ops.apply_content_and_chrome();
    ops.order_front();
    if !ops.move_to_space(target_space) {
        ops.retire_created();
        return false;
    }
    ops.set_frame();
    ops.set_alpha(1.0);
    true
}

#[cfg(test)]
mod tests {
    use super::{ZeroFlashOps, present_zero_flash};
    use slat_platform_api::legacy::SpaceId;

    #[derive(Default)]
    struct Fake {
        log: Vec<String>,
        move_ok: bool,
    }

    impl ZeroFlashOps for Fake {
        fn create_at_offscreen(&mut self) {
            self.log.push("create-offscreen".into());
        }
        fn set_alpha(&mut self, alpha: f64) {
            self.log.push(format!("alpha:{alpha}"));
        }
        fn apply_content_and_chrome(&mut self) {
            self.log.push("content-chrome".into());
        }
        fn order_front(&mut self) {
            self.log.push("order-front".into());
        }
        fn move_to_space(&mut self, target_space: SpaceId) -> bool {
            self.log.push(format!("move:{}", target_space.0));
            self.move_ok
        }
        fn set_frame(&mut self) {
            self.log.push("set-frame".into());
        }
        fn retire_created(&mut self) {
            self.log.push("retire".into());
        }
    }

    #[test]
    fn zero_flash_sequence_orders_steps_and_restores_alpha() {
        let mut fake = Fake {
            log: Vec::new(),
            move_ok: true,
        };
        assert!(present_zero_flash(&mut fake, SpaceId(7)));
        assert_eq!(
            fake.log,
            [
                "create-offscreen",
                "alpha:0",
                "content-chrome",
                "order-front",
                "move:7",
                "set-frame",
                "alpha:1",
            ]
        );
    }

    #[test]
    fn zero_flash_sequence_retires_created_window_on_move_failure() {
        let mut fake = Fake {
            log: Vec::new(),
            move_ok: false,
        };
        assert!(!present_zero_flash(&mut fake, SpaceId(7)));
        assert_eq!(
            fake.log,
            [
                "create-offscreen",
                "alpha:0",
                "content-chrome",
                "order-front",
                "move:7",
                "retire",
            ]
        );
    }
}
