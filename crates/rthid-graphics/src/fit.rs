//! Pixel-space fitting of opaque RGBA images into terminal cell rectangles.

use image::{
    GenericImage, GenericImageView, RgbaImage,
    imageops::{self, FilterType},
};
use ratatui::layout::Rect;
use rthid_term::probe::CellSize;

/// Nearest sampling keeps upscaled dots crisp, and padding left by rounding stays transparent.
pub(crate) fn fit_opaque(image: &RgbaImage, target: Rect, cell: CellSize) -> RgbaImage {
    let (w, h) = image.dimensions();
    let (fw, fh) = (u32::from(cell.width()), u32::from(cell.height()));
    if target.is_empty() || w == 0 || h == 0 {
        return RgbaImage::new(0, 0);
    }
    let (cw, ch) = (target.width, target.height);
    let (pw, ph) = (u32::from(cw) * fw, u32::from(ch) * fh);
    let scale = (f64::from(pw) / f64::from(w)).min(f64::from(ph) / f64::from(h));
    let rw = (f64::from(w) * scale).round().max(1.0) as u32;
    let rh = (f64::from(h) * scale).round().max(1.0) as u32;
    let resized = if scale > 1.0 {
        upscale_opaque(image, rw, rh)
    } else {
        let mut resized = imageops::resize(image, rw, rh, FilterType::Triangle);
        for pixel in resized.pixels_mut() {
            pixel[3] = 255;
        }
        resized
    };
    if resized.dimensions() == (pw, ph) {
        return resized;
    }
    let mut image = RgbaImage::new(pw, ph);
    image
        .copy_from(&resized, (pw - rw) / 2, (ph - rh) / 2)
        .expect("fitted image lies inside the target");
    image
}

fn upscale_opaque(image: &RgbaImage, width: u32, height: u32) -> RgbaImage {
    // Match imageops' nearest neighbor pixel centers without an intermediate float image.
    let x_ratio = image.width() as f32 / width as f32;
    let y_ratio = image.height() as f32 / height as f32;
    // Every output row samples the same columns, so compute their indices once per fit.
    let columns: Vec<_> = (0..width)
        .map(|x| (((x as f32 + 0.5) * x_ratio) as u32).min(image.width() - 1))
        .collect();
    let mut result = image.buffer_with_dimensions(width, height);
    let pixels = result.as_mut();
    let stride = width as usize * 4;
    let mut previous = None;
    for y in 0..height {
        let source_y = (((y as f32 + 0.5) * y_ratio) as u32).min(image.height() - 1);
        let start = y as usize * stride;
        if previous == Some(source_y) {
            pixels.copy_within(start - stride..start, start);
        } else {
            let row = &mut pixels[start..start + stride];
            for (pixel, &x) in row.as_chunks_mut::<4>().0.iter_mut().zip(&columns) {
                *pixel = image.get_pixel(x, source_y).0;
                pixel[3] = 255;
            }
            previous = Some(source_y);
        }
    }
    result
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
    fn upscale_matches_nearest_at_fractional_pixel_centers() {
        let source = RgbaImage::from_fn(7, 5, |x, y| Rgba([x as u8, y as u8, 80, 0]));
        for (w, h) in [(8, 6), (14, 10), (19, 13), (37, 5)] {
            let mut expected = imageops::resize(&source, w, h, FilterType::Nearest);
            for pixel in expected.pixels_mut() {
                pixel[3] = 255;
            }
            assert_eq!(upscale_opaque(&source, w, h), expected);
        }
    }

    #[test]
    fn fit_upscales_crisply_with_font_aspect() {
        let pixels = checkerboard(4, 4);
        let image = fit_opaque(
            &pixels,
            Rect::new(2, 3, 20, 10),
            CellSize::new(8, 16).unwrap(),
        );
        assert_eq!(image.dimensions(), (160, 160));
        assert!(
            image
                .pixels()
                .all(|p| p.0 == [255, 0, 0, 255] || p.0 == [0, 0, 255, 255])
        );
        let image = fit_opaque(
            &pixels,
            Rect::new(7, 3, 10, 10),
            CellSize::new(8, 8).unwrap(),
        );
        assert_eq!(image.dimensions(), (80, 80));
    }

    #[test]
    fn fit_ignores_source_alpha() {
        let pixels = RgbaImage::from_raw(1, 2, vec![25, 26, 128, 0, 231, 47, 93, 128]).unwrap();
        let image = fit_opaque(&pixels, Rect::new(0, 0, 1, 1), CellSize::new(1, 2).unwrap());
        assert_eq!(image.as_raw(), &[25, 26, 128, 255, 231, 47, 93, 255]);
    }

    #[test]
    fn fit_pads_rounding_gaps_and_downscales() {
        let pixels = RgbaImage::from_pixel(300, 100, Rgba([10, 20, 30, 255]));
        let image = fit_opaque(
            &pixels,
            Rect::new(2, 8, 11, 1),
            CellSize::new(7, 15).unwrap(),
        );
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
        let image = fit_opaque(
            &RgbaImage::new(0, 3),
            Rect::new(0, 0, 1, 1),
            CellSize::new(7, 15).unwrap(),
        );
        assert_eq!(image.dimensions(), (0, 0));
    }
}
