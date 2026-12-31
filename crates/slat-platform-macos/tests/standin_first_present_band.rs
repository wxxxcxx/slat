#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::print_stdout,
        clippy::print_stderr
    )
)]
//! First-present smoke test for the stand-in hover band and resident chrome.
//!
//! The band is built from the stand-in's snapshot and hosted by a dedicated
//! overlay view above the picture. Both facts were silently lost before
//! ef1f60e9: a raw sublayer of the snapshot image view is re-covered by
//! AppKit's own picture layer, so the band never reached a pixel while the
//! CALayer model still looked correct. Only the real presenter can prove the
//! first presentation order, and creating `NSWindow`/`NSVisualEffectView`
//! needs the AppKit main thread, which the libtest harness does not provide.
//! This target therefore runs with `harness = false`, so `main` owns the main
//! thread.
//!
//! The daemon's first present is `StandInContent::Snapshot(None)` (cover
//! first, then park), and the first captured frame arrives later. This test
//! replays that order and asserts the band's observable state after each step.

use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
use objc2_core_foundation::{CFMutableData, CFString};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGBitmapContextGetData, CGColorSpace,
    CGImageAlphaInfo,
};
use objc2_image_io::CGImageDestination;
use slat_platform_api::legacy::{
    LogicalWindowId, Rect, RgbaPixels, StandInContent, StandInControl, StandInControlState,
    StandInControlsPresentation, StandInMode, StandInPresenter, WindowId, WindowScreenshot,
};
use slat_platform_macos::{StandInControlsPresentationSpec, StandInPresentationSpec};
use slat_platform_macos::{StandInWindowAttributes, SystemDesktop, SystemStandInPresenter};
use std::time::Instant;

fn screenshot(width: usize, height: usize) -> WindowScreenshot {
    let space = CGColorSpace::new_device_rgb().expect("device RGB");
    let context = unsafe {
        CGBitmapContextCreate(
            std::ptr::null_mut(),
            width,
            height,
            8,
            width * 4,
            Some(&space),
            CGImageAlphaInfo::PremultipliedLast.0,
        )
    }
    .expect("bitmap context");
    let data = CGBitmapContextGetData(Some(&context)).cast::<u8>();
    assert!(!data.is_null(), "bitmap context has pixels");
    for offset in (0..width * height * 4).step_by(4) {
        // A bright frame so a veiled band is unmistakable in any future visual
        // probe that reuses this fixture.
        unsafe {
            *data.add(offset) = 240;
            *data.add(offset + 1) = 240;
            *data.add(offset + 2) = 240;
            *data.add(offset + 3) = 255;
        }
    }
    let image = CGBitmapContextCreateImage(Some(&context)).expect("image");
    let png = CFMutableData::new(None, 0).expect("png buffer");
    let destination = unsafe {
        CGImageDestination::with_data(&png, &CFString::from_static_str("public.png"), 1, None)
    }
    .expect("png destination");
    unsafe { destination.add_image(&image, None) };
    assert!(unsafe { destination.finalize() }, "png finalized");
    WindowScreenshot {
        data: png.to_vec(),
        pixel_width: width as u32,
        pixel_height: height as u32,
        decoded_rgba: None,
    }
}

fn assert_rect_close(actual: Rect, expected: Rect) {
    let tolerance = 1e-6;
    assert!(
        (actual.origin.x - expected.origin.x).abs() < tolerance
            && (actual.origin.y - expected.origin.y).abs() < tolerance
            && (actual.size.width - expected.size.width).abs() < tolerance
            && (actual.size.height - expected.size.height).abs() < tolerance,
        "expected {expected:?}, got {actual:?}"
    );
}

fn attributes(
    presenter: &SystemStandInPresenter,
    stand_in: WindowId,
    stage: &str,
) -> StandInWindowAttributes {
    presenter
        .window_attributes(stand_in)
        .unwrap_or_else(|| panic!("{stage}: stand-in window was not created"))
}

fn close_frame(attributes: &StandInWindowAttributes, stage: &str) -> Rect {
    attributes
        .button_frames
        .iter()
        .find(|(control, _)| *control == StandInControl::Close)
        .unwrap_or_else(|| panic!("close button missing {stage}"))
        .1
}

fn main() {
    let marker = MainThreadMarker::new()
        .expect("the first-present band smoke test must run on the AppKit main thread");
    let application = NSApplication::sharedApplication(marker);
    let _ = application.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    application.finishLaunching();

    let surface = WindowId(987_654);
    let stand_in = LogicalWindowId(987_654);
    let rect = Rect::new(80.0, 80.0, 400.0, 300.0);
    let mut presenter = SystemStandInPresenter::new(
        SystemDesktop::new(),
        StandInPresentationSpec::default(),
        StandInControlsPresentationSpec::default(),
        slat_platform_macos::StandInResidentChromeSpec::default(),
    )
    .expect("stand-in presenter");

    // The daemon covers the container before the real window is parked: the
    // first present carries no snapshot.
    presenter.present(stand_in, rect, StandInContent::Snapshot(None));
    assert_eq!(
        presenter.snapshot_view_hidden(surface),
        Some(true),
        "a stand-in without a picture keeps its snapshot view hidden"
    );
    let before = attributes(&presenter, surface, "first present");
    assert!(before.band.enabled, "the band layers exist from creation");
    assert!(
        before.band.hidden,
        "the blurred band waits for a captured frame: {before:?}"
    );
    assert!(
        !before.band.has_contents,
        "a band without a snapshot has no contents: {before:?}"
    );

    // The first captured frame arrives through the same present call.
    presenter.present(
        stand_in,
        rect,
        StandInContent::Snapshot(Some(screenshot(800, 600))),
    );
    assert_eq!(
        presenter.snapshot_view_hidden(surface),
        Some(false),
        "the first installed picture must unhide the snapshot view"
    );
    let after = attributes(&presenter, surface, "first snapshot");
    assert!(after.band.enabled, "the band stays enabled: {after:?}");
    assert!(
        after.band.hidden,
        "the resting stand-in shows its own snapshot lights, not the band: {after:?}"
    );
    assert!(
        after.band.has_contents,
        "the first snapshot must build the band contents: {after:?}"
    );

    // Ticket 02: Transition shows the sharp capture with the controls, title
    // band and resident chrome forced hidden, even when hover asks for them.
    // Switching back to Resident restores them in place, keeping the same
    // proxy window number and resident count.
    let window_number_before_mode = after.window_id;
    assert!(
        after.resident_chrome_visible,
        "Resident shows the dim/dashed/badge chrome: {after:?}"
    );
    assert!(
        after.resident_chrome_badge_visible,
        "a full-size stand-in shows the Preview badge: {after:?}"
    );
    presenter.set_mode(stand_in, StandInMode::Transition);
    presenter.set_controls_visible(stand_in, true);
    let transition = attributes(&presenter, surface, "transition mode");
    assert_eq!(transition.mode, StandInMode::Transition);
    assert!(
        !transition.resident_chrome_visible,
        "Transition hides the resident chrome: {transition:?}"
    );
    assert!(
        !transition.resident_chrome_badge_visible,
        "Transition hides the Preview badge: {transition:?}"
    );
    assert!(
        transition.band.hidden,
        "Transition hides the title band even when hovered: {transition:?}"
    );
    assert!(
        !transition.controls_visible,
        "Transition hides the traffic lights even when hovered: {transition:?}"
    );
    assert_eq!(transition.window_id, window_number_before_mode);
    presenter.set_mode(stand_in, StandInMode::Resident);
    let resumed = attributes(&presenter, surface, "resident mode again");
    assert_eq!(resumed.mode, StandInMode::Resident);
    assert!(
        resumed.resident_chrome_visible,
        "Resident restores the resident chrome: {resumed:?}"
    );
    assert_eq!(resumed.window_id, window_number_before_mode);
    assert_eq!(presenter.resident_count(), 1);
    assert_eq!(presenter.presented_count(), 1);

    // Hovering (or focusing) the stand-in is what reveals the cluster and its
    // title band; the resting state above is fully hidden.
    presenter.set_controls_visible(stand_in, true);
    let revealed = attributes(&presenter, surface, "revealed band");
    assert!(
        !revealed.band.hidden,
        "revealing the controls unhides the band: {revealed:?}"
    );
    assert!(
        revealed.band.above_snapshot,
        "the band must be hosted by the overlay above the picture, not by the \
         snapshot view's own layer: {revealed:?}"
    );
    assert_rect_close(revealed.band.frame, Rect::new(0.0, 0.0, 120.0, 44.0));
    // Item #162: the same capture applied again is answered from the decoded
    // picture cache. This PNG-only fixture exercises the decode fallback; the
    // worker pre-decoded path is covered by the unit tests in
    // picture.rs/system_capture.rs. Either way the engine loop must not redo
    // that work for a repeated present.
    let installed = presenter
        .snapshot_picture_installed(surface)
        .expect("a presented stand-in");
    let repeated_started = Instant::now();
    presenter.present(
        stand_in,
        rect,
        StandInContent::Snapshot(Some(screenshot(800, 600))),
    );
    let repeated = repeated_started.elapsed();
    assert_eq!(
        presenter.snapshot_picture_installed(surface),
        Some(installed),
        "a repeated present of one capture must reuse the decoded picture"
    );
    assert_eq!(
        presenter.snapshot_view_hidden(surface),
        Some(false),
        "a cached picture hit must keep the snapshot view visible"
    );
    presenter.present(stand_in, rect, StandInContent::Snapshot(None));
    assert_eq!(
        presenter.snapshot_view_hidden(surface),
        Some(false),
        "a snapshot-less refresh must keep the last picture visible"
    );
    presenter.present(
        stand_in,
        rect,
        StandInContent::Snapshot(Some(screenshot(800, 600))),
    );
    println!("item162 repeated present (same 800x600 capture, debug): {repeated:?}");
    // Another capture is another picture: it decodes once, and the cache
    // count says so.
    presenter.present(
        stand_in,
        rect,
        StandInContent::Snapshot(Some(screenshot(801, 600))),
    );
    assert_eq!(
        presenter.snapshot_picture_installed(surface),
        Some(installed + 1),
        "a new capture must decode once"
    );

    // Item #162, the size that actually stalled the daemon: the owner's
    // 1143x1025pt window at 2x is 2286x2050 pixels. A new capture costs one
    // decode here; the repeat costs nothing. Both numbers are the engine
    // loop's occupancy for a present, which the incident measured at 2s of
    // blur.
    let large_started = Instant::now();
    presenter.present(
        stand_in,
        rect,
        StandInContent::Snapshot(Some(screenshot(2286, 2050))),
    );
    let large_first = large_started.elapsed();
    let large_installed = presenter
        .snapshot_picture_installed(surface)
        .expect("a presented stand-in");
    let large_repeat_started = Instant::now();
    presenter.present(
        stand_in,
        rect,
        StandInContent::Snapshot(Some(screenshot(2286, 2050))),
    );
    let large_repeat = large_repeat_started.elapsed();
    assert_eq!(
        presenter.snapshot_picture_installed(surface),
        Some(large_installed),
        "the repeat of a 2286x2050 capture must reuse the decoded picture"
    );
    println!(
        "item162 present 2286x2050 (debug): first {large_first:?} (one decode), \
         repeat {large_repeat:?} (no decode)"
    );
    // The repeat still writes the frame and lets AppKit draw the scaled picture
    // (a 2286x2050 image into a 400x300 view cost ~66ms in a debug AppKit build
    // on this machine, measured 2026-12-07). What it must not do is toggle
    // being part of the 2s stall: no blur, no decode.
    assert!(
        large_repeat < std::time::Duration::from_millis(150),
        "a repeated present of one capture must not redo engine-loop picture work: {large_repeat:?}"
    );

    // Item 202 regression: changing the stand-in height through
    // `set_stand_in_frame` must keep the traffic-light band pinned to the top
    // edge, not leave it at the old height's bottom-left y in the middle.
    presenter.present(
        stand_in,
        rect,
        StandInContent::Snapshot(Some(screenshot(800, 600))),
    );
    presenter.set_controls_visible(stand_in, true);
    presenter.present_controls(
        stand_in,
        StandInControlsPresentation {
            controls: StandInControl::ALL
                .iter()
                .map(|control| StandInControlState {
                    control: *control,
                    enabled: true,
                })
                .collect(),
            hovered: Some(StandInControl::Close),
            pressed: None,
            focused: true,
        },
    );
    let before_resize = attributes(&presenter, surface, "before height resize");
    assert_eq!(before_resize.band.frame.origin.y, 0.0);
    let resized_rect = Rect::new(80.0, 80.0, 400.0, 520.0);
    assert!(presenter.set_stand_in_frame(stand_in, resized_rect));
    let after_resize = attributes(&presenter, surface, "after height resize");
    assert_eq!(
        after_resize.band.frame.origin.y, 0.0,
        "the band stays pinned to the top edge after set_stand_in_frame changes height"
    );
    let close_before = close_frame(&before_resize, "before resize");
    let close_after = close_frame(&after_resize, "after resize");
    let top_y = |frame: Rect, height: f64| height - frame.origin.y - frame.size.height;
    assert_eq!(
        top_y(close_after, resized_rect.size.height),
        top_y(close_before, rect.size.height),
        "the traffic light keeps its top-left y after set_stand_in_frame changes height"
    );
    presenter.present(stand_in, rect, StandInContent::Snapshot(None));

    // Item #170: dismissal is a hide. The resident proxy keeps its window
    // number and the picture it decoded, so a cover that comes back before a
    // fresh capture arrives shows the last image instead of blank glass.
    let window_number = attributes(&presenter, surface, "before dismiss").window_id;
    let installed_before_dismiss = presenter
        .snapshot_picture_installed(surface)
        .expect("a presented stand-in");
    presenter.dismiss(stand_in);
    assert!(
        presenter.window_attributes(surface).is_none(),
        "dismiss stops reporting the stand-in window"
    );
    assert_eq!(presenter.presented_count(), 0);
    assert_eq!(
        presenter.resident_count(),
        1,
        "dismiss hides the resident proxy; only retire drops the window (ADR-0038 §5)"
    );

    // Re-presenting without a capture reuses the same NSWindow and the decoded
    // picture of the last capture.
    presenter.present(stand_in, rect, StandInContent::Snapshot(None));
    let restored = attributes(&presenter, surface, "re-presented without a capture");
    assert_eq!(
        restored.window_id, window_number,
        "dismiss must keep the proxy window number (Item #170)"
    );
    assert_eq!(
        presenter.snapshot_picture_installed(surface),
        Some(installed_before_dismiss),
        "the dismissed cover keeps its decoded picture"
    );
    assert!(
        restored.band.has_contents,
        "a snapshot-less present reuses the retained picture: {restored:?}"
    );

    // Only an explicit retire (wrong-Space rebuild, shutdown) drops the proxy.
    presenter.retire(stand_in);
    assert_eq!(presenter.presented_count(), 0);
    assert_eq!(presenter.resident_count(), 0, "retire drops the proxy");
    assert!(
        presenter.window_attributes(surface).is_none(),
        "a retired proxy is gone"
    );

    // A later presentation still works: it builds a fresh window.
    presenter.present(
        stand_in,
        rect,
        StandInContent::Snapshot(Some(screenshot(800, 600))),
    );
    assert_eq!(presenter.presented_count(), 1);
    assert_eq!(presenter.resident_count(), 1);

    // A malformed or undecodable capture keeps the last installed picture:
    // the presenter has no clear path, so the old band and view stay intact.
    let installed_before_malformed = presenter
        .snapshot_picture_installed(surface)
        .expect("a presented stand-in");
    presenter.present(
        stand_in,
        rect,
        StandInContent::Snapshot(Some(WindowScreenshot {
            data: Vec::new(),
            pixel_width: 800,
            pixel_height: 600,
            decoded_rgba: Some(RgbaPixels::new(vec![0u8; 7], 2, 1)),
        })),
    );
    let kept = attributes(&presenter, surface, "malformed capture");
    assert!(
        kept.band.has_contents,
        "a failed decode must keep the previous picture: {kept:?}"
    );
    assert_eq!(
        presenter.snapshot_picture_installed(surface),
        Some(installed_before_malformed),
        "the retained picture is untouched"
    );
    presenter.present(
        stand_in,
        rect,
        StandInContent::Snapshot(Some(WindowScreenshot {
            data: vec![0xFF],
            pixel_width: 800,
            pixel_height: 600,
            decoded_rgba: None,
        })),
    );
    assert!(
        attributes(&presenter, surface, "undecodable PNG")
            .band
            .has_contents,
        "an undecodable encoded capture also keeps the previous picture"
    );
    assert_eq!(
        presenter.snapshot_picture_installed(surface),
        Some(installed_before_malformed)
    );

    // Item #168: restoring a real window fades a shown stand-in out. The
    // logical state goes Hidden at once (facts say absent) and the window
    // ignores pointer events while the fade runs.
    presenter.present(stand_in, rect, StandInContent::Snapshot(None));
    assert_eq!(presenter.presented_count(), 1);
    presenter.dismiss_with_fade(stand_in, 500);
    assert!(
        presenter.window_attributes(surface).is_none(),
        "a fading stand-in is logically hidden"
    );
    assert_eq!(presenter.presented_count(), 0);
    assert_eq!(
        presenter.stand_in_window_ignores_mouse_events(surface),
        Some(true),
        "a fading stand-in passes pointer events through"
    );
    let fade_start = Instant::now();
    presenter.advance(fade_start);
    assert_eq!(
        presenter.stand_in_window_alpha(surface),
        Some(1.0),
        "the first tick anchors the fade at full opacity"
    );
    presenter.advance(fade_start + std::time::Duration::from_millis(250));
    let mid_alpha = presenter
        .stand_in_window_alpha(surface)
        .expect("fading proxy");
    assert!(
        mid_alpha > 0.0 && mid_alpha < 1.0,
        "the tick-driven fade moves opacity directly, got {mid_alpha}"
    );
    presenter.advance(fade_start + std::time::Duration::from_millis(600));
    assert_eq!(
        presenter.stand_in_window_alpha(surface),
        Some(1.0),
        "the finished fade restores the reusable proxy's opacity"
    );

    // Interrupting mid-fade with a new present restores full opacity and
    // pointer handling at once and keeps the reused window on screen.
    presenter.present(stand_in, rect, StandInContent::Snapshot(None));
    assert_eq!(
        presenter.stand_in_window_alpha(surface),
        Some(1.0),
        "a present cancels the fade and restores full opacity"
    );
    assert_eq!(
        presenter.stand_in_window_ignores_mouse_events(surface),
        Some(false)
    );
    assert_eq!(presenter.presented_count(), 1);

    // A short fade interrupted by a new present must not hide the reused
    // window: cancelling the fade drops its generation.
    presenter.dismiss_with_fade(stand_in, 20);
    presenter.present(stand_in, rect, StandInContent::Snapshot(None));
    presenter.advance(Instant::now() + std::time::Duration::from_millis(100));
    assert_eq!(
        presenter.presented_count(),
        1,
        "the cancelled fade must not hide the reused window"
    );
    assert_eq!(presenter.stand_in_window_alpha(surface), Some(1.0));
    assert_eq!(
        presenter.stand_in_window_ignores_mouse_events(surface),
        Some(false)
    );
    assert!(presenter.window_attributes(surface).is_some());

    presenter.retire_all();
    assert_eq!(presenter.presented_count(), 0);
    assert_eq!(presenter.resident_count(), 0, "retire_all drops the proxy");
    assert!(
        presenter.window_attributes(surface).is_none(),
        "a retired proxy is gone"
    );

    println!("standin first-present band smoke test: PASS");
}
