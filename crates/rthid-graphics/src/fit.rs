use image::{
    RgbaImage,
    imageops::{self, FilterType},
};
use ratatui::layout::Rect;

/// Nearest sampling keeps upscaled dots crisp, and padding left by rounding stays transparent.
pub(super) fn fit_opaque(image: &RgbaImage, target: Rect, font: (u16, u16)) -> RgbaImage {
    let (w, h) = image.dimensions();
    let (fw, fh) = (u32::from(font.0), u32::from(font.1));
    if target.is_empty() || w == 0 || h == 0 || fw == 0 || fh == 0 {
        return RgbaImage::new(0, 0);
    }
    let (cw, ch) = (target.width, target.height);
    let (pw, ph) = (u32::from(cw) * fw, u32::from(ch) * fh);
    let filter = if pw < w || ph < h {
        FilterType::Triangle
    } else {
        FilterType::Nearest
    };
    let scale = (f64::from(pw) / f64::from(w)).min(f64::from(ph) / f64::from(h));
    let rw = (f64::from(w) * scale).round().max(1.0) as u32;
    let rh = (f64::from(h) * scale).round().max(1.0) as u32;
    let mut resized = imageops::resize(image, rw, rh, filter);
    for pixel in resized.pixels_mut() {
        pixel[3] = 255;
    }
    if resized.dimensions() == (pw, ph) {
        return resized;
    }
    let mut image = RgbaImage::new(pw, ph);
    imageops::overlay(
        &mut image,
        &resized,
        i64::from((pw - resized.width()) / 2),
        i64::from((ph - resized.height()) / 2),
    );
    image
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;
    fn checkerboard(w: u32, h: u32) -> RgbaImage {
        RgbaImage::from_fn(w, h, |x, y| {
            if (x + y) % 2 == 0 {
                Rgba([255, 0, 0, 255])
            } else {
                Rgba([0, 0, 255, 255])
            }
        })
    }

    #[test]
    fn fit_upscales_crisply_with_font_aspect() {
        let pixels = checkerboard(4, 4);
        let image = fit_opaque(&pixels, Rect::new(2, 3, 20, 10), (8, 16));
        assert_eq!(image.dimensions(), (160, 160));
        assert!(
            image
                .pixels()
                .all(|p| p.0 == [255, 0, 0, 255] || p.0 == [0, 0, 255, 255])
        );
        let image = fit_opaque(&pixels, Rect::new(7, 3, 10, 10), (8, 8));
        assert_eq!(image.dimensions(), (80, 80));
    }

    #[test]
    fn fit_ignores_source_alpha() {
        let pixels = RgbaImage::from_raw(1, 2, vec![25, 26, 128, 0, 231, 47, 93, 128]).unwrap();
        let image = fit_opaque(&pixels, Rect::new(0, 0, 1, 1), (1, 2));
        assert_eq!(image.as_raw(), &[25, 26, 128, 255, 231, 47, 93, 255]);
    }

    #[test]
    fn fit_pads_rounding_gaps_and_downscales() {
        let pixels = RgbaImage::from_pixel(300, 100, Rgba([10, 20, 30, 255]));
        let image = fit_opaque(&pixels, Rect::new(2, 8, 11, 1), (7, 15));
        assert_eq!(image.dimensions(), (77, 15));
        let opaque: Vec<_> = image
            .enumerate_pixels()
            .filter(|(_, _, p)| p[3] == 255)
            .collect();
        let width = opaque.iter().map(|(x, _, _)| x).max().unwrap()
            - opaque.iter().map(|(x, _, _)| x).min().unwrap()
            + 1;
        assert_eq!(width, 45);
        assert!(opaque.iter().all(|(_, _, p)| p.0 == [10, 20, 30, 255]));
        assert_eq!(image.get_pixel(0, 0)[3], 0);
        let image = fit_opaque(&RgbaImage::new(0, 3), Rect::new(0, 0, 1, 1), (7, 15));
        assert_eq!(image.dimensions(), (0, 0));
    }
}
