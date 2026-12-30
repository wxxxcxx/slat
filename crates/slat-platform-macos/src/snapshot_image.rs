//! Decode and wrap capture bitmaps for the stand-in picture (Item #162).
//!
//! The snapshot worker extracts sharp premultiplied RGBA on its own thread and
//! hands it to the presenter; the main thread only wraps those bytes in a
//! `CGImage`. Pure PNG fixtures (tests, legacy callers) still decode here. The
//! whole-picture Gaussian blur was removed in Item 202: the picture is always
//! the sharp capture.

#[cfg(test)]
pub(crate) mod fixtures;
mod image;

pub(crate) use image::{decode_png, image_from_rgba, rgba_pixels};

#[cfg(test)]
mod tests {
    use super::fixtures::{bitmap, png_bytes, step_edge};
    use super::image::{decode_png, image_from_rgba, rgba_pixels};
    use objc2_core_graphics::CGImage;

    #[test]
    fn decode_png_answers_the_capture_dimensions() {
        let width = 12;
        let height = 6;
        let rgba = step_edge(width, height);
        let image = bitmap(width, height, &rgba);
        let png = png_bytes(&image);
        let decoded = decode_png(&png).unwrap();
        assert_eq!(CGImage::width(Some(&decoded)), width);
        assert_eq!(CGImage::height(Some(&decoded)), height);
    }

    #[test]
    fn image_from_rgba_wraps_pre_decoded_pixels_without_a_png() {
        let width = 40;
        let height = 8;
        let rgba = step_edge(width, height);
        let image = image_from_rgba(&rgba, width, height).expect("RGBA wraps into a CGImage");
        assert_eq!(CGImage::width(Some(&image)), width);
        assert_eq!(CGImage::height(Some(&image)), height);
        assert_eq!(rgba_pixels(&image).expect("pixels extract"), rgba);
        assert!(image_from_rgba(&rgba[..rgba.len() - 1], width, height).is_none());
    }
}
