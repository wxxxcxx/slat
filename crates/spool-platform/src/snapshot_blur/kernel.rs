//! The box-blur kernel: three separable box passes over one RGBA bitmap.

use super::{BLUR_PASSES, CHANNELS};

/// Blur the whole RGBA bitmap in place: three box passes along each axis.
///
/// `radius = 0` returns without touching a byte, which is the documented
/// "blur off" contract (the picture must be the decoded capture, pixel for
/// pixel). Edges clamp (the sample outside the bitmap repeats the nearest
/// inside pixel) so a uniform field stays uniform and no border darkening
/// appears. All four channels blur together: the buffer is premultiplied, so
/// blurring the alpha and the premultiplied colour channels with the same
/// kernel is what keeps a transparent edge from bleeding pure colour.
pub(super) fn gaussian_like_blur(rgba: &mut [u8], width: usize, height: usize, radius: usize) {
    if radius == 0 || width == 0 || height == 0 {
        return;
    }
    if rgba.len() < width * height * CHANNELS {
        return;
    }
    let mut scratch = rgba.to_vec();
    for _ in 0..BLUR_PASSES {
        // Horizontal: reads the picture, writes the scratch buffer.
        box_blur_horizontal(rgba, &mut scratch, width, height, radius);
        // Vertical: reads the scratch buffer, writes the picture back. Two
        // buffers and no copy per pass: three passes end where they started.
        box_blur_vertical(&scratch, rgba, width, height, radius);
    }
}

/// Integer average of one channel's window sum, `(sum + window/2) / window`,
/// as a multiply and shift: a divide per channel per pixel dominated the debug
/// build's blur (Item #162). `multiplier` is `2^32 / window + 1`, so the shift
/// answer is the rounded average and can never exceed 255.
#[inline(always)]
fn average(sum: u32, half_window: u32, multiplier: u64) -> u8 {
    (((u64::from(sum) + u64::from(half_window)) * multiplier) >> 32) as u8
}

#[inline(always)]
fn window_average(width: u32) -> (u32, u64) {
    (width / 2, ((1u64 << 32) / u64::from(width)) + 1)
}

/// One horizontal box pass: every row is walked left to right with a window
/// sum that slides one sample at a time, so the cost does not grow with the
/// radius and every read is adjacent to the previous one.
///
/// The four channels are kept in four plain locals and written out with
/// constant offsets: this loop is the whole cost of a blur, and a debug build
/// without optimisation pays dearly for an iterator and an indexed array here
/// (Item #162 measured 627ms for a 1000x700 capture before this shape).
fn box_blur_horizontal(src: &[u8], dst: &mut [u8], width: usize, height: usize, radius: usize) {
    if width == 0 || height == 0 {
        return;
    }
    let (half, multiplier) = window_average((radius * 2 + 1) as u32);
    let last = width - 1;
    for row in 0..height {
        let base = row * width * CHANNELS;
        let (mut s0, mut s1, mut s2, mut s3) = (0u32, 0u32, 0u32, 0u32);
        // Window at x = 0: the samples `1..=radius` once, the clamped first
        // sample `radius + 1` times (the negative half of the window).
        for offset in 0..=radius {
            let at = base + offset.min(last) * CHANNELS;
            s0 += u32::from(src[at]);
            s1 += u32::from(src[at + 1]);
            s2 += u32::from(src[at + 2]);
            s3 += u32::from(src[at + 3]);
        }
        for _ in 0..radius {
            s0 += u32::from(src[base]);
            s1 += u32::from(src[base + 1]);
            s2 += u32::from(src[base + 2]);
            s3 += u32::from(src[base + 3]);
        }
        for x in 0..width {
            let out = base + x * CHANNELS;
            dst[out] = average(s0, half, multiplier);
            dst[out + 1] = average(s1, half, multiplier);
            dst[out + 2] = average(s2, half, multiplier);
            dst[out + 3] = average(s3, half, multiplier);
            if x + 1 == width {
                continue;
            }
            // The window slides one sample right: one sample leaves on the
            // left (clamped at the first sample) and one enters on the right
            // (clamped at the last).
            let left = base + x.saturating_sub(radius) * CHANNELS;
            s0 -= u32::from(src[left]);
            s1 -= u32::from(src[left + 1]);
            s2 -= u32::from(src[left + 2]);
            s3 -= u32::from(src[left + 3]);
            let right = base + (x + 1 + radius).min(last) * CHANNELS;
            s0 += u32::from(src[right]);
            s1 += u32::from(src[right + 1]);
            s2 += u32::from(src[right + 2]);
            s3 += u32::from(src[right + 3]);
        }
    }
}

/// One vertical box pass: a window sum per pixel column, swept down the rows.
///
/// The naive form walks one column at a time, which reads one byte per 8KB
/// apart in a 2286-pixel-wide capture; this form keeps the sums of all columns
/// in four small arrays and moves down one row at a time, so both the read and
/// the write of a step are adjacent bytes. That is the same three-pass box
/// approximation, computed in the order the caches want.
fn box_blur_vertical(src: &[u8], dst: &mut [u8], width: usize, height: usize, radius: usize) {
    if width == 0 || height == 0 {
        return;
    }
    let (half, multiplier) = window_average((radius * 2 + 1) as u32);
    let last = height - 1;
    // One running window sum per column and channel (`width` entries each).
    let mut sums = vec![0u32; width * CHANNELS];
    let add_row = |row: usize, sums: &mut [u32]| {
        let at = row * width * CHANNELS;
        for column in 0..width {
            let from = at + column * CHANNELS;
            let to = column * CHANNELS;
            sums[to] += u32::from(src[from]);
            sums[to + 1] += u32::from(src[from + 1]);
            sums[to + 2] += u32::from(src[from + 2]);
            sums[to + 3] += u32::from(src[from + 3]);
        }
    };
    let remove_row = |row: usize, sums: &mut [u32]| {
        let at = row * width * CHANNELS;
        for column in 0..width {
            let from = at + column * CHANNELS;
            let to = column * CHANNELS;
            sums[to] -= u32::from(src[from]);
            sums[to + 1] -= u32::from(src[from + 1]);
            sums[to + 2] -= u32::from(src[from + 2]);
            sums[to + 3] -= u32::from(src[from + 3]);
        }
    };
    for offset in 0..=radius {
        add_row(offset.min(last), &mut sums);
    }
    for _ in 0..radius {
        add_row(0, &mut sums);
    }
    for y in 0..height {
        let out = y * width * CHANNELS;
        for column in 0..width {
            let at = out + column * CHANNELS;
            let to = column * CHANNELS;
            dst[at] = average(sums[to], half, multiplier);
            dst[at + 1] = average(sums[to + 1], half, multiplier);
            dst[at + 2] = average(sums[to + 2], half, multiplier);
            dst[at + 3] = average(sums[to + 3], half, multiplier);
        }
        if y + 1 == height {
            continue;
        }
        remove_row(y.saturating_sub(radius), &mut sums);
        add_row((y + 1 + radius).min(last), &mut sums);
    }
}
