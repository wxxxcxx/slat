//! `classify_settle_write_axes`: the axes a tween settle check rewrites
//! (Item #145 ticket 3, ADR-0044 Amendment 6).

use crate::legacy::{Rect, WriteAxes, classify_settle_write_axes};
use slat_core::{ORIGIN_TOLERANCE, SIZE_TOLERANCE};

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::new(x, y, w, h)
}

const TARGET: fn() -> Rect = || rect(400.0, 300.0, 1000.0, 700.0);

/// The settled frame moved but kept its size: rewrite the position axis only.
#[test]
fn a_frame_that_missed_only_its_origin_rewrites_the_position_axis() {
    let observed = rect(400.0 + ORIGIN_TOLERANCE + 1.0, 300.0, 1000.0, 700.0);
    assert_eq!(
        classify_settle_write_axes(TARGET(), observed),
        Some(WriteAxes::PositionOnly)
    );
}

/// The settled frame kept its origin but missed its size: size axis only.
#[test]
fn a_frame_that_missed_only_its_size_rewrites_the_size_axis() {
    let observed = rect(400.0, 300.0, 1000.0 - SIZE_TOLERANCE - 1.0, 700.0);
    assert_eq!(
        classify_settle_write_axes(TARGET(), observed),
        Some(WriteAxes::SizeOnly)
    );
}

/// Both axes missed: a whole-frame write.
#[test]
fn a_frame_that_missed_both_axes_rewrites_the_whole_frame() {
    let observed = rect(0.0, 0.0, 1200.0, 800.0);
    assert_eq!(
        classify_settle_write_axes(TARGET(), observed),
        Some(WriteAxes::Full)
    );
}

/// A frame within tolerance on both axes landed: nothing to rewrite.
#[test]
fn a_frame_within_tolerance_needs_no_write() {
    let observed = rect(
        400.0 + ORIGIN_TOLERANCE,
        300.0 - ORIGIN_TOLERANCE,
        1000.0 - SIZE_TOLERANCE,
        700.0 + SIZE_TOLERANCE,
    );
    assert_eq!(classify_settle_write_axes(TARGET(), observed), None);
}
