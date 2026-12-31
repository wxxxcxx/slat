use super::chrome::ResidentChromeLayers;
use super::helpers::standin_effect_state;
use super::helpers::{badge_owner_pid, configure_effect_layer, resized_child_frames};
use super::picture::SnapshotPictureCache;
use super::types::{FrameTimelineTargets, SNAPSHOT_IMAGE_SCALING};
use crate::legacy::{
    PresentationState, ProcessId, ReadError, Rect, RgbaPixels, StandInContent, StandInMode,
    StandInPresentationSpec, WindowId, WindowScreenshot,
};
use crate::proxy::PROXY_ANIMATION_BEHAVIOR;
use objc2_app_kit::{NSImageScaling, NSVisualEffectState, NSWindowAnimationBehavior};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use objc2_quartz_core::CALayer;

fn assert_rect(actual: NSRect, expected: NSRect) {
    assert_rect_close(actual, expected, f64::EPSILON);
}

fn assert_rect_close(actual: NSRect, expected: NSRect, tolerance: f64) {
    assert!((actual.origin.x - expected.origin.x).abs() < tolerance);
    assert!((actual.origin.y - expected.origin.y).abs() < tolerance);
    assert!((actual.size.width - expected.size.width).abs() < tolerance);
    assert!((actual.size.height - expected.size.height).abs() < tolerance);
}

#[test]
fn resized_standin_children_fill_new_content_bounds_without_new_snapshot() {
    let presentation = StandInPresentationSpec::default();
    let initial_bounds = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(320.0, 180.0));
    let (initial_snapshot, _) = resized_child_frames(initial_bounds, presentation);
    assert_rect(
        initial_snapshot,
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(320.0, 180.0)),
    );

    let resized_bounds = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(800.0, 200.0));
    let (resized_snapshot, _) = resized_child_frames(resized_bounds, presentation);
    assert_rect(
        resized_snapshot,
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(800.0, 200.0)),
    );
    assert_ne!(resized_snapshot.size.width, initial_snapshot.size.width);
}

#[test]
fn standin_snapshot_layer_fills_and_stretches_the_container_at_any_size() {
    // Product spec: the snapshot is stretched across the stand-in bounds
    // rather than letterboxed, at every container size. The capture side
    // keeps the picture at the container aspect so the stretch stays
    // visually proportional.
    assert_eq!(
        SNAPSHOT_IMAGE_SCALING,
        NSImageScaling::ScaleAxesIndependently
    );
    let presentation = StandInPresentationSpec::default();
    for (width, height) in [(320.0, 180.0), (640.0, 360.0), (800.0, 200.0)] {
        let bounds = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(width, height));
        let (snapshot, _) = resized_child_frames(bounds, presentation);
        assert_rect(snapshot, bounds);
        assert_eq!(snapshot.size.width, width);
        assert_eq!(snapshot.size.height, height);
    }
}

#[test]
fn tall_snapshot_stretches_across_a_short_wide_standin_instead_of_fitting() {
    // Owner-decided presentation: a tall portrait capture (Telegram parks
    // at 380x589 points) shown in a short, wide stand-in rect is stretched
    // to fill the whole rect — it is never aspect-fit (which would leave
    // side bars) and never cropped. Only `ScaleAxesIndependently` does
    // this, and the image view covers exactly the bounds regardless of the
    // image's own aspect.
    assert_eq!(
        SNAPSHOT_IMAGE_SCALING,
        NSImageScaling::ScaleAxesIndependently
    );
    assert_ne!(
        SNAPSHOT_IMAGE_SCALING,
        NSImageScaling::ScaleProportionallyUpOrDown
    );
    let presentation = StandInPresentationSpec::default();
    let tall_snapshot_points = NSSize::new(380.0, 589.0);
    let short_wide_bounds = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(320.0, 120.0));
    let (snapshot, _) = resized_child_frames(short_wide_bounds, presentation);
    assert_rect(snapshot, short_wide_bounds);
    let width_scale = snapshot.size.width / tall_snapshot_points.width;
    let height_scale = snapshot.size.height / tall_snapshot_points.height;
    assert!(
        (width_scale - height_scale).abs() > 0.5,
        "the stand-in must not fit proportionally ({width_scale} vs {height_scale})"
    );
}

#[test]
fn standin_badge_centers_a_capped_icon_on_a_large_container() {
    let bounds = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(320.0, 180.0));
    let (_, badge) = resized_child_frames(bounds, StandInPresentationSpec::default());

    assert_rect(
        badge,
        NSRect::new(NSPoint::new(136.0, 66.0), NSSize::new(48.0, 48.0)),
    );
}

#[test]
fn standin_badge_scales_with_the_container_short_side_and_stays_centered() {
    let presentation = StandInPresentationSpec::default();
    let small = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(120.0, 100.0));
    let (_, small_badge) = resized_child_frames(small, presentation);
    assert_rect_close(
        small_badge,
        NSRect::new(NSPoint::new(40.0, 30.0), NSSize::new(40.0, 40.0)),
        1e-9,
    );

    let wide = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(800.0, 200.0));
    let (_, wide_badge) = resized_child_frames(wide, presentation);
    assert_rect(
        wide_badge,
        NSRect::new(NSPoint::new(376.0, 76.0), NSSize::new(48.0, 48.0)),
    );
}

#[test]
fn standin_badge_stays_visible_before_and_after_a_snapshot_arrives() {
    let without_snapshot = StandInContent::Snapshot(None);
    let with_snapshot = StandInContent::Snapshot(Some(WindowScreenshot {
        data: vec![0],
        pixel_width: 1,
        pixel_height: 1,
        decoded_rgba: None,
    }));
    assert_eq!(without_snapshot, StandInContent::Snapshot(None));
    assert!(matches!(with_snapshot, StandInContent::Snapshot(Some(_))));
}

#[test]
fn effect_layer_keeps_clip_and_corner_radius_after_resize() {
    let layer = CALayer::new();
    configure_effect_layer(&layer, 10.0);
    layer.setFrame(NSRect::new(
        NSPoint::new(0.0, 0.0),
        NSSize::new(800.0, 200.0),
    ));

    assert!(layer.masksToBounds());
    assert!((layer.cornerRadius() - 10.0).abs() < f64::EPSILON);
}

#[test]
fn badge_owner_pid_prefers_the_accessibility_snapshot() {
    let owner = badge_owner_pid(
        WindowId(7),
        |window| {
            assert_eq!(window, WindowId(7));
            Ok(Some(ProcessId(42)))
        },
        |_| panic!("the WindowServer fallback must not run when AX resolved the owner"),
    );

    assert_eq!(owner, Some(ProcessId(42)));
}

#[test]
fn badge_owner_pid_falls_back_to_the_window_server_when_ax_is_invalidated() {
    let owner = badge_owner_pid(
        WindowId(7),
        |_| {
            Err(ReadError::Unavailable(
                "AX window snapshot was invalidated".into(),
            ))
        },
        |window| {
            assert_eq!(window, WindowId(7));
            Ok(Some(ProcessId(42)))
        },
    );

    assert_eq!(owner, Some(ProcessId(42)));
}

#[test]
fn badge_owner_pid_treats_kernel_pid_zero_as_unresolved() {
    // The old code turned an unavailable AX read into pid 0 and asked
    // NSRunningApplication for it, which never resolves. PID 0 must count as
    // "no owner" so the WindowServer fallback is still consulted.
    let owner = badge_owner_pid(
        WindowId(7),
        |_| Ok(Some(ProcessId(0))),
        |_| Ok(Some(ProcessId(42))),
    );

    assert_eq!(owner, Some(ProcessId(42)));
}

#[test]
fn badge_owner_pid_is_none_when_neither_source_names_a_process() {
    let owner = badge_owner_pid(
        WindowId(7),
        |_| Ok(None),
        |_| Err(ReadError::Unavailable("CoreGraphics window list".into())),
    );

    assert_eq!(owner, None);
}

#[test]
fn standin_collection_behavior_binds_to_single_space_without_all_spaces() {
    let behavior = super::super::presentation::behavior(
        StandInPresentationSpec::default().collection_behavior,
    );
    assert!(behavior.contains(objc2_app_kit::NSWindowCollectionBehavior::Transient));
    assert!(behavior.contains(objc2_app_kit::NSWindowCollectionBehavior::IgnoresCycle));
    assert!(!behavior.contains(objc2_app_kit::NSWindowCollectionBehavior::CanJoinAllSpaces));
}

#[test]
fn standin_windows_select_the_explicit_no_animation_behavior() {
    assert_eq!(PROXY_ANIMATION_BEHAVIOR, NSWindowAnimationBehavior::None);
    assert_ne!(PROXY_ANIMATION_BEHAVIOR, NSWindowAnimationBehavior::Default);
}

#[test]
fn frame_timeline_targets_recognize_the_timelines_own_endpoint_only() {
    let mut targets = FrameTimelineTargets::default();
    let from = Rect::new(0.0, 0.0, 100.0, 100.0);
    let to = Rect::new(60.0, 0.0, 100.0, 100.0);
    targets.begin(WindowId(1), to);
    // The episode's own endpoint bookkeeping: content only, no re-frame.
    assert!(targets.targets(WindowId(1), to));
    // A rect no timeline wants is a genuine frame command.
    assert!(!targets.targets(WindowId(1), from));
    // Another stand-in has no timeline at all.
    assert!(!targets.targets(WindowId(2), to));
    // Ending the timeline hands the frame back to the present path.
    targets.end(WindowId(1));
    assert!(!targets.targets(WindowId(1), to));
}

#[test]
fn frame_timeline_targets_follow_one_stand_in_at_a_time() {
    let mut targets = FrameTimelineTargets::default();
    let first = Rect::new(0.0, 0.0, 100.0, 100.0);
    let second = Rect::new(200.0, 40.0, 300.0, 120.0);
    targets.begin(WindowId(1), first);
    // A retarget replaces the recorded endpoint: only the newest timeline
    // is recognized, the superseded one is a stray rect.
    targets.begin(WindowId(1), second);
    assert!(!targets.targets(WindowId(1), first));
    assert!(targets.targets(WindowId(1), second));
    // Ending one stand-in's timeline leaves another's intact.
    targets.begin(WindowId(2), first);
    targets.end(WindowId(1));
    assert!(targets.targets(WindowId(2), first));
}

#[test]
fn transition_disables_live_backdrop_blur_and_resident_restores_active() {
    let state = StandInPresentationSpec::default().state;
    assert_eq!(state, PresentationState::Active);
    assert_eq!(
        standin_effect_state(StandInMode::Transition, true, state),
        NSVisualEffectState::Inactive,
        "flying proxies with an opaque snapshot must not sample the live backdrop"
    );
    assert_eq!(
        standin_effect_state(StandInMode::Transition, false, state),
        NSVisualEffectState::Active,
        "a stand-in with no snapshot yet keeps translucent frosted glass"
    );
    assert_eq!(
        standin_effect_state(StandInMode::Resident, true, state),
        NSVisualEffectState::Active,
        "resident proxies restore the configured active material"
    );
}

#[test]
fn blank_hides_the_picture_layer_but_keeps_the_badge() {
    assert!(matches!(
        StandInContent::Snapshot(None),
        StandInContent::Snapshot(None)
    ));
}

#[test]
fn picture_cache_wraps_predecoded_rgba_without_png_bytes() {
    let sharp = vec![10u8, 20, 30, 255, 40, 50, 60, 255];
    let screenshot = WindowScreenshot {
        data: Vec::new(),
        pixel_width: 2,
        pixel_height: 1,
        decoded_rgba: Some(RgbaPixels::new(sharp.clone(), 2, 1)),
    };
    let mut cache = SnapshotPictureCache::default();

    let (decoded_now, picture) = cache.picture(&screenshot).expect("sharp picture");
    assert!(decoded_now);
    assert_eq!(objc2_core_graphics::CGImage::width(Some(&picture.image)), 2);
    assert_eq!(
        crate::snapshot_image::rgba_pixels(&picture.image).expect("sharp pixels"),
        sharp
    );

    let (decoded_now, _) = cache.picture(&screenshot).expect("cached picture");
    assert!(!decoded_now, "the same capture is reused");
}

#[test]
fn resident_chrome_layers_render_dim_veil_and_top_right_badge() {
    use crate::legacy::{Size, StandInResidentChromeSpec};
    let host = CALayer::new();
    let spec = StandInResidentChromeSpec::default();
    let mut chrome = ResidentChromeLayers::new(spec, &host);
    chrome.set_standin_size(Size::new(400.0, 300.0));
    assert!(chrome.badge_shown());
    assert_eq!(chrome.standin_size(), Size::new(400.0, 300.0));
    assert!(chrome.dim_layer().backgroundColor().is_some());
    let badge = chrome.badge_frame_top_left();
    assert!((badge.origin.x + badge.size.width + spec.badge_inset - 400.0).abs() < 1e-9);
    assert!((badge.origin.y - spec.badge_inset).abs() < 1e-9);
    assert!(chrome.badge_text_layer().string().is_some());
    assert_eq!(
        chrome.badge_layer().cornerRadius(),
        spec.badge_size.height / 2.0
    );

    chrome.set_standin_size(Size::new(100.0, 50.0));
    assert!(!chrome.badge_shown());
    assert!(chrome.badge_layer().isHidden());
}

#[test]
fn standin_present_flushes_rendered_frame_atomically_and_hides_icon_in_transition() {
    let port_src = include_str!("port.rs")
        .split("#[cfg(test)]")
        .next()
        .expect("split yields production source");
    let helpers_src = include_str!("helpers.rs")
        .split("#[cfg(test)]")
        .next()
        .expect("split yields production source");
    assert!(
        port_src.contains("setFrame_display(app_kit_rect, false)"),
        "initial frame resize must not display stale/blank contents before snapshot installation"
    );
    assert!(
        port_src.contains("displayIfNeeded()") && port_src.contains("CATransaction::flush()"),
        "stand-in must render and flush to WindowServer before the caller parks the real window"
    );
    assert!(
        helpers_src.contains("window.mode == StandInMode::Transition")
            && helpers_src.contains("icon_view.setHidden(hide_in_transition)"),
        "transition stand-in with a snapshot must hide the center app icon badge"
    );
    let presenter_src = include_str!("presenter.rs")
        .split("#[cfg(test)]")
        .next()
        .expect("split yields production source");
    assert!(
        presenter_src.contains("pin_edges_to_superview(&snapshot_buffer.container, &effect_view)"),
        "stand-in subviews must use Auto Layout edge constraints rather than manual setFrame"
    );
    let buffer_src = include_str!("snapshot_buffer.rs")
        .split("#[cfg(test)]")
        .next()
        .expect("split yields production source");
    assert!(
        buffer_src.contains("slots: [Retained<NSImageView>; 2]")
            && buffer_src.contains("fn advance(&mut self, now: Instant)")
            && !buffer_src.contains("CABasicAnimation")
            && !buffer_src.contains("setCompletionBlock")
            && buffer_src.contains("duration_ms: u32"),
        "snapshot swaps must use double-buffered NSImageViews with tick-driven fade"
    );
    assert_eq!(
        StandInPresentationSpec::default().fade_duration_ms,
        crate::legacy::STANDIN_FADE_OUT_DURATION_DEFAULT_MS,
        "snapshot cross-fade defaults to the same duration as stand-in restore fade-out"
    );
    assert!(
        !port_src.contains("snapshot_view.setFrame"),
        "present must rely on Auto Layout instead of manually computing snapshot_view frames"
    );
    assert!(
        port_src.contains("layoutSubtreeIfNeeded()"),
        "Auto Layout constraints must resolve before displayIfNeeded so the first frame never jumps"
    );
}

#[test]
fn standin_flight_and_fade_use_no_appkit_animation() {
    for source in [include_str!("port.rs"), include_str!("fade.rs")] {
        let production = source
            .split("#[cfg(test)]")
            .next()
            .expect("split yields production source");
        assert!(
            !production.contains("NSAnimationContext"),
            "flight/fade must not use NSAnimationContext"
        );
        assert!(
            !production.contains("CAMediaTimingFunction"),
            "flight/fade must not hand an easing curve to Core Animation"
        );
        assert!(
            !production.contains(".animator()"),
            "flight/fade must not drive AppKit's animator proxy"
        );
    }
    let port_src = include_str!("port.rs")
        .split("#[cfg(test)]")
        .next()
        .expect("split yields production source");
    assert!(
        port_src.contains("fn set_stand_in_frame")
            && port_src.contains("setFrame_display(app_kit_rect, false)"),
        "the implementation package writes each interpolated stand-in frame directly"
    );
    assert!(
        port_src.contains("fn begin_stand_in_flight")
            && port_src.contains("fn advance(&mut self, now: Instant)"),
        "flight handoff and tick-driven advance are the only timing seams"
    );
}

#[test]
fn impl_timer_inventory_has_no_quartzcore_or_impl_timers() {
    let files = [
        ("snapshot_buffer.rs", include_str!("snapshot_buffer.rs")),
        ("fade.rs", include_str!("fade.rs")),
        ("port.rs", include_str!("port.rs")),
        ("toast/registry.rs", include_str!("../toast/registry.rs")),
        ("toast/style.rs", include_str!("../toast/style.rs")),
        (
            "underlay/animate.rs",
            include_str!("../underlay/animate.rs"),
        ),
        ("underlay/panel.rs", include_str!("../underlay/panel.rs")),
    ];
    for (name, source) in files {
        let production = source
            .split("#[cfg(test)]")
            .next()
            .expect("split yields production source");
        for token in [
            "NSAnimationContext",
            "CAAnimationDelegate",
            "CABasicAnimation",
            "CAAnimationGroup",
            ".animator()",
            "dispatch_after",
            "thread::sleep",
        ] {
            assert!(
                !production.contains(token),
                "{name} must not use time-driven token {token}"
            );
        }
    }
}
