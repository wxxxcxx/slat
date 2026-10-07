//! Ticket 16: `NSScreen` ⇄ `CGDirectDisplayID` has one mapping.
//!
//! Reading the screen's device-description screen-number key and converting it
//! to `u32` used to be copied in four places (`util::read_screen_property`, the
//! Bar's `screens_by_id`, the overlay's `screen_frames` and inspection's
//! display inventory). It now lives only in `util::screen_display_id`, and all
//! four call it.
//!
//! A behavioural test would need a real `NSScreen`, whose every accessor needs
//! a `MainThreadMarker` the off-main-thread test harness cannot obtain, so the
//! lock is structural: it fails if a later change reads the key anywhere but
//! `util.rs`, or drops a call site back to its own copy.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

const UTIL: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/util.rs"));
const BAR_APPKIT: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/bar/appkit.rs"));
const OVERLAY: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/overlay.rs"));
const TOPOLOGY: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/src/platform/inspection/topology.rs"
));

/// The device-description key, split so this test's own source does not contain
/// it contiguously and therefore cannot match its own scan.
fn screen_number_key() -> String {
    concat!("NSScreen", "Number").to_owned()
}

fn rust_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            if path.file_name() != Some(OsStr::new("tests")) {
                rust_sources(&path, out);
            }
        } else if path.extension() == Some(OsStr::new("rs")) {
            out.push(path);
        }
    }
}

#[test]
fn the_screen_number_key_is_read_only_in_util() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_sources(&root, &mut files);

    let key = screen_number_key();
    let mut readers = Vec::new();
    for path in files {
        if std::fs::read_to_string(&path)
            .unwrap()
            .contains(key.as_str())
        {
            readers.push(path.strip_prefix(&root).unwrap().to_path_buf());
        }
    }

    assert_eq!(
        readers,
        vec![PathBuf::from("util.rs")],
        "the screen-number read must live only in util::screen_display_id"
    );
}

#[test]
fn every_screen_mapping_site_calls_the_shared_function() {
    for (name, source) in [
        ("util.rs", UTIL),
        ("bar/appkit.rs", BAR_APPKIT),
        ("overlay.rs", OVERLAY),
        ("platform/inspection/topology.rs", TOPOLOGY),
    ] {
        assert_eq!(
            source.matches("screen_display_id(&screen)").count(),
            1,
            "{name} must map the screen through util::screen_display_id"
        );
    }
}
