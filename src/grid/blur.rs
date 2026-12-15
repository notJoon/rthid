//! RGB screen sampling for the terminal and full-resolution PNG rendering.
use crate::{document::screen, print::Placement};
use image::{Rgba, RgbaImage};
use rthid_dither::dither::PaletteColor;
use std::{cell::OnceCell, sync::Arc};

pub(crate) struct DitheredDots {
    pub(super) indices: Vec<u8>,
    palette: Vec<PaletteColor>,
    // The table belongs to these indices and their DitherKey palette, across all offsets.
    sums: OnceCell<Vec<[u32; 3]>>,
}

impl DitheredDots {
    pub(super) fn new(indices: Vec<u8>, palette: Vec<PaletteColor>) -> Self {
        Self {
            indices,
            palette,
            sums: OnceCell::new(),
        }
    }
}

/// Sampling interface for the terminal. Only the PNG path can materialize an RGBA grid.
#[derive(Clone, Copy)]
pub(crate) struct BlurPreview<'a> {
    dots: BlurredDots<'a>,
    sums: &'a OnceCell<Vec<[u32; 3]>>,
}

impl BlurPreview<'_> {
    pub(crate) fn rgb(self, x: u32, y: u32) -> [u8; 3] {
        self.dots.rgb(x, y)
    }

    pub(crate) fn sum(self, x0: u32, y0: u32, x1: u32, y1: u32) -> [u32; 3] {
        let b = self.dots.blur;
        let (left, right) = (x0.max(b.left), x1.min(b.right));
        let (top, bottom) = (y0.max(b.top), y1.min(b.bottom));
        let area = (x1 - x0) * (y1 - y0);
        if area == 1 {
            return self.rgb(x0, y0).map(u32::from);
        }
        let paper = self.dots.palette.last().unwrap().rgb;
        if right <= left || bottom <= top {
            return paper.map(|v| u32::from(v) * area);
        }
        let outside = area - (right - left) * (bottom - top);
        let stride = b.size.0 as usize + 1;
        let sums = self.sums.get_or_init(|| self.dots.channel_sums());
        // A shifted interval can run past an artwork edge. Those dots repeat its edge column.
        let strip = |x: u32, end: u32, channel: usize| {
            let column = |x: u32| {
                sums[bottom as usize * stride + x as usize][channel]
                    - sums[top as usize * stride + x as usize][channel]
            };
            column(end) - column(x)
        };
        std::array::from_fn(|channel| {
            let (start, end, edge) = match channel {
                0 => (
                    (left + b.offset).min(b.right),
                    (right + b.offset).min(b.right),
                    b.right - 1,
                ),
                1 => (left, right, left),
                _ => (
                    left.saturating_sub(b.offset).max(b.left),
                    right.saturating_sub(b.offset).max(b.left),
                    b.left,
                ),
            };
            let repeats = (right - left) - (end - start);
            let mut sum = u32::from(paper[channel]) * outside + strip(start, end, channel);
            if repeats > 0 {
                sum += repeats * strip(edge, edge + 1, channel);
            }
            sum
        })
    }
}

/// Offset-specific screen layers, with the full raster allocated on the first PNG request.
pub(crate) struct LazyScreen {
    size: (u32, u32),
    left: u32,
    top: u32,
    right: u32,
    bottom: u32,
    offset: u32,
    image: OnceCell<Arc<RgbaImage>>,
}

impl LazyScreen {
    pub(super) fn new(placement: Placement, offset: u32) -> Self {
        let (left, top, right, bottom) = placement.covered();
        let inset = placement.inset;
        Self {
            size: (placement.width, placement.height),
            left: left + inset,
            right: right + inset,
            top: top + inset,
            bottom: bottom + inset,
            offset,
            image: OnceCell::new(),
        }
    }

    pub(super) fn preview<'a>(&'a self, dots: &'a DitheredDots) -> BlurPreview<'a> {
        BlurPreview {
            dots: BlurredDots {
                blur: self,
                indices: &dots.indices,
                palette: &dots.palette,
            },
            sums: &dots.sums,
        }
    }

    pub(super) fn png(&self, dots: &DitheredDots) -> Arc<RgbaImage> {
        Arc::clone(
            self.image
                .get_or_init(|| Arc::new(self.preview(dots).dots.render())),
        )
    }
}

#[derive(Clone, Copy)]
struct BlurredDots<'a> {
    blur: &'a LazyScreen,
    indices: &'a [u8],
    palette: &'a [PaletteColor],
}

impl BlurredDots<'_> {
    pub(crate) fn rgb(self, x: u32, y: u32) -> [u8; 3] {
        let b = self.blur;
        if x < b.left || x >= b.right || y < b.top || y >= b.bottom {
            return self.palette.last().unwrap().rgb;
        }
        let row = y as usize * b.size.0 as usize;
        let color = |x: u32| self.palette[self.indices[row + x as usize] as usize].rgb;
        let red = color(x.saturating_add(b.offset).min(b.right - 1))[0];
        let green = color(x)[1];
        let blue = color(x.saturating_sub(b.offset).max(b.left))[2];
        screen(screen([red, 0, 0], [0, green, 0]), [0, 0, blue])
    }

    // Summed-area table of the unshifted channels. MAX_DOTS * 255 fits in u32.
    fn channel_sums(self) -> Vec<[u32; 3]> {
        let (width, height) = self.blur.size;
        let stride = width as usize + 1;
        let mut sums = vec![[0; 3]; stride * (height as usize + 1)];
        for (y, row) in self.indices.chunks_exact(width as usize).enumerate() {
            let (above, below) = sums[y * stride..].split_at_mut(stride);
            let mut horizontal = [0; 3];
            for (x, &index) in row.iter().enumerate() {
                let rgb = self.palette[index as usize].rgb;
                for c in 0..3 {
                    horizontal[c] += u32::from(rgb[c]);
                    below[x + 1][c] = above[x + 1][c] + horizontal[c];
                }
            }
        }
        sums
    }

    fn render(self) -> RgbaImage {
        let b = self.blur;
        let (width, height) = b.size;
        let [r, g, blue] = self.palette.last().unwrap().rgb;
        let mut output = if (b.right - b.left, b.bottom - b.top) == b.size {
            RgbaImage::new(width, height)
        } else {
            RgbaImage::from_pixel(width, height, Rgba([r, g, blue, 255]))
        };
        if b.left == b.right || b.top == b.bottom {
            return output;
        }

        let mut channels = [[0; 256]; 3];
        for (i, color) in self.palette.iter().enumerate() {
            for (table, value) in channels.iter_mut().zip(color.rgb) {
                table[i] = value;
            }
        }
        let width = width as usize;
        let left = b.left as usize;
        let right = b.right as usize;
        let offset = (b.offset as usize).min(right - left - 1);
        let pixels = output.as_flat_samples_mut().samples.as_chunks_mut::<4>().0;
        for y in b.top as usize..b.bottom as usize {
            let range = y * width + left..y * width + right;
            let row = &self.indices[range.clone()];
            let out = &mut pixels[range];
            let interior_end = row.len().saturating_sub(offset).max(offset);
            let edge = |x: usize| {
                let [r, g, b] = self.rgb((left + x) as u32, y as u32);
                [r, g, b, 255]
            };
            for (x, pixel) in out[..offset].iter_mut().enumerate() {
                *pixel = edge(x);
            }
            let count = interior_end - offset;
            if count > 0 {
                screen_span(
                    &mut out[offset..interior_end],
                    &row[2 * offset..][..count],
                    &row[offset..][..count],
                    &row[..count],
                    &channels,
                );
            }
            for (i, pixel) in out[interior_end..].iter_mut().enumerate() {
                *pixel = edge(interior_end + i);
            }
        }
        output
    }
}

// With isolated primaries, Screen takes one component from each layer.
fn screen_span(
    out: &mut [[u8; 4]],
    red: &[u8],
    green: &[u8],
    blue: &[u8],
    channels: &[[u8; 256]; 3],
) {
    // The editor limits palettes to 16 colors, so each channel fits a NEON lookup table.
    #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
    let (out, red, green, blue) = {
        use std::arch::aarch64::*;
        const _: () = assert!(crate::settings::MAX_COLORS <= 16);
        let (blocks, tail) = out.as_chunks_mut::<16>();
        let (rs, rt) = red.as_chunks::<16>();
        let (gs, gt) = green.as_chunks::<16>();
        let (bs, bt) = blue.as_chunks::<16>();
        // Each load reads 16 bytes and each store fills one 16-pixel RGBA block.
        unsafe {
            let tables = channels.each_ref().map(|c| vld1q_u8(c.as_ptr()));
            for (((block, r), g), b) in blocks.iter_mut().zip(rs).zip(gs).zip(bs) {
                let rgba = uint8x16x4_t(
                    vqtbl1q_u8(tables[0], vld1q_u8(r.as_ptr())),
                    vqtbl1q_u8(tables[1], vld1q_u8(g.as_ptr())),
                    vqtbl1q_u8(tables[2], vld1q_u8(b.as_ptr())),
                    vdupq_n_u8(255),
                );
                vst4q_u8(block.as_mut_ptr().cast(), rgba);
            }
        }
        (tail, rt, gt, bt)
    };
    for (((pixel, &r), &g), &b) in out.iter_mut().zip(red).zip(green).zip(blue) {
        *pixel = [
            channels[0][r as usize],
            channels[1][g as usize],
            channels[2][b as usize],
            255,
        ];
    }
}

pub(crate) fn screen_dots(
    indices: &[u8],
    placement: Placement,
    palette: &[PaletteColor],
    offset: u32,
) -> RgbaImage {
    BlurredDots {
        blur: &LazyScreen::new(placement, offset),
        indices,
        palette,
    }
    .render()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app::App,
        cells::{self, View},
        settings::Settings,
        viewport::Zoom,
    };
    use ratatui::{buffer::Buffer, layout::Rect};

    #[test]
    fn previews_only_allocate_the_representation_they_consume() {
        let mut app = App::builtin(RgbaImage::new(128, 96), None);
        app.view.mode = View::Dithered;
        app.view.viewport.hide_minimap = true;
        app.settings.rgb_blur = 1;
        let area = Rect::new(0, 0, 24, 12);
        let mut caches = cells::OverviewCaches::default();
        for zoom in [Zoom::In(2), Zoom::Fit] {
            app.view.viewport.zoom = zoom;
            app.sync(area);
            cells::render(
                app.displayed().unwrap(),
                app.inset().unwrap(),
                app.preview.glyphs,
                &app.geometry(area),
                &mut Buffer::empty(area),
                &mut caches,
            );
            let preview = app.grid_cache.blurred().unwrap();
            assert_eq!(preview.sums.get().is_some(), zoom == Zoom::Fit);
            assert!(preview.dots.blur.image.get().is_none());
        }
        let sums = app
            .grid_cache
            .blurred()
            .unwrap()
            .sums
            .get()
            .unwrap()
            .as_ptr();
        app.settings.rgb_blur = 16;
        app.sync(area);
        assert_eq!(
            app.grid_cache
                .blurred()
                .unwrap()
                .sums
                .get()
                .unwrap()
                .as_ptr(),
            sums
        );
        let png = app.grid_cache.blurred_png().unwrap();
        assert!(Arc::ptr_eq(&png, &app.grid_cache.blurred_png().unwrap()));
        app.settings.palette = crate::settings::Palette::custom(&["#030", "#f48", "#fed"]);
        app.sync(area);
        let preview = app.grid_cache.blurred().unwrap();
        assert!(preview.sums.get().is_none() && preview.dots.blur.image.get().is_none());
    }

    #[test]
    fn raster_and_area_sums_match_dot_sampling_through_the_clipped_edges() {
        let palette: Vec<_> = (0..16)
            .map(|i| PaletteColor {
                rgb: [17 * i, 11 * i, 255 - 15 * i],
            })
            .collect();
        for width in [1, 3, 17, 33, 67] {
            let size = (width, 11);
            let settings = Settings {
                margin: 7,
                zoom: 70,
                ..Settings::default()
            };
            let placement = Placement::new(size, &settings).unwrap();
            let (w, h) = (placement.width, placement.height);
            let indices = (0..w * h).map(|i| ((i ^ (i / 7)) % 16) as u8).collect();
            let dither = DitheredDots::new(indices, palette.clone());
            for offset in [1, 7, 16] {
                let blur = LazyScreen::new(placement, offset);
                let expected = blur.preview(&dither);
                let raster = blur.png(&dither);
                for (x, y, pixel) in raster.enumerate_pixels() {
                    let [r, g, b] = expected.rgb(x, y);
                    assert_eq!(pixel.0, [r, g, b, 255]);
                }
                for y in 0..h {
                    for x in 0..w {
                        let (end, bottom) = ((x + 17).min(w), (y + 4).min(h));
                        let mut sum = [0; 3];
                        for sy in y..bottom {
                            for sx in x..end {
                                for (total, value) in sum.iter_mut().zip(expected.rgb(sx, sy)) {
                                    *total += u32::from(value);
                                }
                            }
                        }
                        assert_eq!(expected.sum(x, y, end, bottom), sum);
                    }
                }
            }
        }
    }
}
