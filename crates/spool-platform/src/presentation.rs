//! Explicit translation from engine presentation values to AppKit objects.

use objc2_app_kit::{
    NSColor, NSFloatingWindowLevel, NSNormalWindowLevel, NSVisualEffectBlendingMode,
    NSVisualEffectMaterial, NSVisualEffectState, NSWindowCollectionBehavior, NSWindowLevel,
};
use spool_domain::{
    PresentationBlending, PresentationCollectionBehavior, PresentationColor, PresentationMaterial,
    PresentationState, PresentationWindowLevel,
};

pub(crate) const fn material(value: PresentationMaterial) -> NSVisualEffectMaterial {
    match value {
        PresentationMaterial::HudWindow => NSVisualEffectMaterial::HUDWindow,
    }
}

pub(crate) const fn blending(value: PresentationBlending) -> NSVisualEffectBlendingMode {
    match value {
        PresentationBlending::BehindWindow => NSVisualEffectBlendingMode::BehindWindow,
    }
}

pub(crate) const fn state(value: PresentationState) -> NSVisualEffectState {
    match value {
        PresentationState::Active => NSVisualEffectState::Active,
    }
}

pub(crate) fn color(value: PresentationColor) -> objc2::rc::Retained<NSColor> {
    match value {
        PresentationColor::White => NSColor::whiteColor(),
        PresentationColor::Label => NSColor::labelColor(),
        PresentationColor::Accent => NSColor::controlAccentColor(),
    }
}

pub(crate) const fn window_level(value: PresentationWindowLevel) -> NSWindowLevel {
    match value {
        PresentationWindowLevel::Normal => NSNormalWindowLevel,
        PresentationWindowLevel::Floating => NSFloatingWindowLevel,
        PresentationWindowLevel::BelowNormal(offset) => {
            NSNormalWindowLevel - offset as NSWindowLevel
        }
    }
}

pub(crate) const fn behavior(value: PresentationCollectionBehavior) -> NSWindowCollectionBehavior {
    let mut raw = NSWindowCollectionBehavior::empty();
    if value.transient {
        raw = raw.union(NSWindowCollectionBehavior::Transient);
    }
    if value.ignores_cycle {
        raw = raw.union(NSWindowCollectionBehavior::IgnoresCycle);
    }
    if value.can_join_all_spaces {
        raw = raw.union(NSWindowCollectionBehavior::CanJoinAllSpaces);
    }
    raw
}
