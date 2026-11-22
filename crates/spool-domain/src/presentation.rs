//! Product presentation values consumed by generic Apple window adapters.
//!
//! AppKit objects stay in `spool-platform`; visual choices such as material,
//! color, level, and proportions live here as explicit engine-owned specs.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentationMaterial {
    HudWindow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentationBlending {
    BehindWindow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentationState {
    Active,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentationColor {
    White,
    Label,
    Accent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresentationWindowLevel {
    Normal,
    Floating,
    BelowNormal(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresentationCollectionBehavior {
    pub transient: bool,
    pub ignores_cycle: bool,
    pub can_join_all_spaces: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StandInPresentationSpec {
    pub material: PresentationMaterial,
    pub blending: PresentationBlending,
    pub state: PresentationState,
    pub window_level: PresentationWindowLevel,
    pub has_shadow: bool,
    pub collection_behavior: PresentationCollectionBehavior,
    pub corner_radius: f64,
    pub icon_side_fraction: f64,
    pub icon_max_side: f64,
}

impl Default for StandInPresentationSpec {
    fn default() -> Self {
        Self {
            material: PresentationMaterial::HudWindow,
            blending: PresentationBlending::BehindWindow,
            state: PresentationState::Active,
            window_level: PresentationWindowLevel::Normal,
            has_shadow: true,
            collection_behavior: PresentationCollectionBehavior {
                transient: true,
                ignores_cycle: true,
                can_join_all_spaces: false,
            },
            corner_radius: 10.0,
            icon_side_fraction: 0.4,
            icon_max_side: 48.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FocusBackdropPresentationSpec {
    pub material: PresentationMaterial,
    pub blending: PresentationBlending,
    pub state: PresentationState,
    pub window_level: PresentationWindowLevel,
    pub border_color: PresentationColor,
    pub border_width: f64,
    pub collection_behavior: PresentationCollectionBehavior,
}

impl Default for FocusBackdropPresentationSpec {
    fn default() -> Self {
        Self {
            material: PresentationMaterial::HudWindow,
            blending: PresentationBlending::BehindWindow,
            state: PresentationState::Active,
            window_level: PresentationWindowLevel::BelowNormal(1),
            border_color: PresentationColor::White,
            border_width: 1.0,
            collection_behavior: PresentationCollectionBehavior {
                transient: true,
                ignores_cycle: true,
                can_join_all_spaces: false,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlotDragHandlePresentationSpec {
    pub width: f64,
    pub height: f64,
    pub top_inset: f64,
    pub corner_radius: f64,
    pub fill_color: PresentationColor,
    pub fill_alpha: f64,
    pub window_level: PresentationWindowLevel,
    pub collection_behavior: PresentationCollectionBehavior,
}

impl Default for SlotDragHandlePresentationSpec {
    fn default() -> Self {
        Self {
            width: 24.0,
            height: 18.0,
            top_inset: 6.0,
            corner_radius: 6.0,
            fill_color: PresentationColor::Accent,
            fill_alpha: 0.68,
            window_level: PresentationWindowLevel::Floating,
            collection_behavior: PresentationCollectionBehavior {
                transient: true,
                ignores_cycle: false,
                can_join_all_spaces: false,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlotDragSourcePresentationSpec {
    pub border_color: PresentationColor,
    pub border_width: f64,
    pub border_alpha: f64,
    pub corner_radius: f64,
    pub window_level: PresentationWindowLevel,
    pub collection_behavior: PresentationCollectionBehavior,
}

impl Default for SlotDragSourcePresentationSpec {
    fn default() -> Self {
        Self {
            border_color: PresentationColor::White,
            border_width: 3.0,
            border_alpha: 0.92,
            corner_radius: 8.0,
            window_level: PresentationWindowLevel::Floating,
            collection_behavior: PresentationCollectionBehavior {
                transient: true,
                ignores_cycle: true,
                can_join_all_spaces: false,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlotDragTargetPresentationSpec {
    pub border_color: PresentationColor,
    pub border_width: f64,
    pub border_alpha: f64,
    pub active_border_color: PresentationColor,
    pub active_border_width: f64,
    pub active_border_alpha: f64,
    pub corner_radius: f64,
    pub window_level: PresentationWindowLevel,
    pub collection_behavior: PresentationCollectionBehavior,
}

impl Default for SlotDragTargetPresentationSpec {
    fn default() -> Self {
        Self {
            border_color: PresentationColor::Accent,
            border_width: 2.0,
            border_alpha: 0.58,
            active_border_color: PresentationColor::White,
            active_border_width: 4.0,
            active_border_alpha: 1.0,
            corner_radius: 8.0,
            window_level: PresentationWindowLevel::Floating,
            collection_behavior: PresentationCollectionBehavior {
                transient: true,
                ignores_cycle: true,
                can_join_all_spaces: false,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InteractionPresentationSpec {
    pub window_level: PresentationWindowLevel,
    pub corner_radius: f64,
    pub border_width: f64,
    pub accent_color: PresentationColor,
    pub swap_drop_zone_width: f64,
    pub swap_drop_zone_height: f64,
    pub swap_drop_zone_corner_radius: f64,
    pub swap_drop_zone_fill_alpha: f64,
    pub swap_drop_zone_active_fill_alpha: f64,
    pub handle_window_level: PresentationWindowLevel,
    pub handle_corner_radius: f64,
    pub handle_thumb_thickness: f64,
    pub handle_thumb_max_length: f64,
    pub handle_thumb_fraction: f64,
    pub handle_thumb_alpha: f64,
    pub collection_behavior: PresentationCollectionBehavior,
    pub slot_drag_handle: SlotDragHandlePresentationSpec,
    pub slot_drag_source: SlotDragSourcePresentationSpec,
    pub slot_drag_target: SlotDragTargetPresentationSpec,
}

impl Default for InteractionPresentationSpec {
    fn default() -> Self {
        Self {
            window_level: PresentationWindowLevel::Floating,
            corner_radius: 12.0,
            border_width: 2.0,
            accent_color: PresentationColor::Accent,
            swap_drop_zone_width: 320.0,
            swap_drop_zone_height: 200.0,
            swap_drop_zone_corner_radius: 10.0,
            swap_drop_zone_fill_alpha: 0.12,
            swap_drop_zone_active_fill_alpha: 0.28,
            handle_window_level: PresentationWindowLevel::Floating,
            handle_corner_radius: 2.0,
            handle_thumb_thickness: 8.0,
            handle_thumb_max_length: 64.0,
            handle_thumb_fraction: 0.5,
            handle_thumb_alpha: 0.6,
            collection_behavior: PresentationCollectionBehavior {
                transient: true,
                ignores_cycle: false,
                can_join_all_spaces: false,
            },
            slot_drag_handle: SlotDragHandlePresentationSpec::default(),
            slot_drag_source: SlotDragSourcePresentationSpec::default(),
            slot_drag_target: SlotDragTargetPresentationSpec::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FocusBackdropPresentationSpec, InteractionPresentationSpec, PresentationColor,
        PresentationWindowLevel, StandInPresentationSpec,
    };

    #[test]
    fn product_presentation_choices_are_explicit_engine_values() {
        let standin = StandInPresentationSpec::default();
        assert_eq!(standin.window_level, PresentationWindowLevel::Normal);
        assert!(standin.collection_behavior.transient);
        assert!(!standin.collection_behavior.can_join_all_spaces);
        assert_eq!(standin.corner_radius, 10.0);
        assert_eq!(standin.icon_side_fraction, 0.4);
        assert_eq!(standin.icon_max_side, 48.0);

        let backdrop = FocusBackdropPresentationSpec::default();
        assert_eq!(
            backdrop.window_level,
            PresentationWindowLevel::BelowNormal(1)
        );
        assert_eq!(backdrop.border_color, PresentationColor::White);
        assert!(backdrop.collection_behavior.transient);
        assert!(!backdrop.collection_behavior.can_join_all_spaces);

        let interaction = InteractionPresentationSpec::default();
        assert_eq!(interaction.corner_radius, 12.0);
        assert_eq!(interaction.accent_color, PresentationColor::Accent);
        assert_eq!(interaction.swap_drop_zone_width, 320.0);
        assert_eq!(interaction.swap_drop_zone_height, 200.0);
        assert!(!interaction.collection_behavior.can_join_all_spaces);
        assert_eq!(interaction.slot_drag_handle.width, 24.0);
        assert_eq!(interaction.slot_drag_handle.height, 18.0);
        assert_eq!(interaction.slot_drag_handle.top_inset, 6.0);
        assert_eq!(
            interaction.slot_drag_handle.fill_color,
            PresentationColor::Accent
        );
        assert_eq!(interaction.slot_drag_target.border_width, 2.0);
        assert_eq!(interaction.slot_drag_target.border_alpha, 0.58);
        assert_eq!(
            interaction.slot_drag_target.border_color,
            PresentationColor::Accent
        );
        assert_eq!(interaction.slot_drag_target.active_border_width, 4.0);
        assert_eq!(interaction.slot_drag_target.active_border_alpha, 1.0);
        assert_eq!(
            interaction.slot_drag_target.active_border_color,
            PresentationColor::White
        );
        assert_eq!(interaction.slot_drag_source.border_width, 3.0);
        assert_eq!(interaction.slot_drag_source.border_alpha, 0.92);
        assert_eq!(
            interaction.slot_drag_source.border_color,
            PresentationColor::White
        );
        assert!(
            interaction
                .slot_drag_target
                .collection_behavior
                .ignores_cycle
        );
        assert!(
            !interaction
                .slot_drag_target
                .collection_behavior
                .can_join_all_spaces
        );
        assert!(
            !interaction
                .slot_drag_source
                .collection_behavior
                .can_join_all_spaces
        );
    }
}
