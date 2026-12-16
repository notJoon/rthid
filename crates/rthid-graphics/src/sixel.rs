//! Sixel bitmap encoder with parallel horizontal band caching.

use icy_sixel::{EncodeOptions, sixel_encode};
use image::RgbaImage;
use ratatui::{buffer::Buffer, layout::Rect};
use rayon::prelude::*;
use rthid_term::escape::Passthrough;

use crate::protocol::{EncodeError, SurfaceSpec, stamp_overlay, write_clear_area};

/// Six cell rows end on a six-pixel Sixel band boundary at every font height.
pub(crate) const BAND_ROWS: u16 = 6;

/// Threshold above which Sixel splits into parallel cached bands.
const BAND_MIN_BYTES: usize = 256 * 1024;

struct Band {
    payload: String,
    rows: u16,
}

/// Encoded Sixel frame, stored as one or more horizontal bands.
pub(crate) struct Frame {
    pixels: RgbaImage,
    width: u16,
    bands: Vec<Band>,
}

impl Frame {
    /// Encodes `pixels` into one or more Sixel bands, reusing unchanged bands from `previous`.
    pub(crate) fn encode(
        pixels: RgbaImage,
        spec: SurfaceSpec,
        previous: Option<Self>,
    ) -> Result<Self, EncodeError> {
        let width_px = pixels.width() as usize;
        let cell_h = usize::from(spec.cell.height());
        let banded = spec.size.height > BAND_ROWS && pixels.len() >= BAND_MIN_BYTES;

        let band_rows = if banded {
            // Cap the number of independent palettes and encoder jobs on tall terminals.
            spec.size.height.div_ceil(8).next_multiple_of(BAND_ROWS)
        } else {
            spec.size.height
        };
        let row_bytes = width_px * 4;
        let band_bytes = row_bytes * cell_h * usize::from(band_rows);

        let (old_pixels, old_bands) = previous
            .filter(|old| old.width == spec.size.width)
            .map(|old| (old.pixels.into_raw(), old.bands))
            .unwrap_or_default();
        let mut old = old_pixels.chunks(band_bytes).zip(old_bands);

        let jobs: Vec<_> = pixels
            .as_raw()
            .chunks(band_bytes)
            .map(|rgba| {
                let cached = old
                    .next()
                    .and_then(|(bytes, band)| (bytes == rgba).then_some(band));
                (rgba, cached)
            })
            .collect();

        let passthrough = spec.passthrough;
        let cols = spec.size.width;
        let encode_job = |(rgba, cached): (&[u8], Option<Band>)| -> Result<Band, EncodeError> {
            if let Some(band) = cached {
                return Ok(band);
            }
            let height_px = rgba.len() / row_bytes;
            let rows = (height_px / cell_h) as u16;
            let payload = encode_band(rgba, width_px, height_px, cols, rows, passthrough)?;
            Ok(Band { payload, rows })
        };

        let bands = if jobs.len() > 1 {
            jobs.into_par_iter()
                .map(encode_job)
                .collect::<Result<Vec<_>, _>>()?
        } else {
            jobs.into_iter()
                .map(encode_job)
                .collect::<Result<Vec<_>, _>>()?
        };

        Ok(Self {
            pixels,
            width: cols,
            bands,
        })
    }

    /// Stamps every Sixel band sequentially into `target`.
    pub(crate) fn render(&self, target: Rect, buf: &mut Buffer) {
        if self.width > target.width {
            return;
        }
        let mut y = target.y;
        for band in &self.bands {
            if y.saturating_add(band.rows) > target.bottom() {
                break;
            }
            let area = Rect::new(target.x, y, self.width, band.rows);
            stamp_overlay(&band.payload, area, buf);
            y = y.saturating_add(band.rows);
        }
    }
}

fn encode_band(
    rgba: &[u8],
    width_px: usize,
    height_px: usize,
    cols: u16,
    rows: u16,
    passthrough: Passthrough,
) -> Result<String, EncodeError> {
    let sixel_data = sixel_encode(rgba, width_px, height_px, &EncodeOptions::default())
        .map_err(|err| EncodeError::new(format!("sixel encoding error: {err}")))?;

    let mut payload = String::with_capacity(sixel_data.len() + 64);
    passthrough.write_framed(&mut payload, |frame| {
        write_clear_area(frame, cols, rows);
        frame.append_raw(&sixel_data);
    });
    Ok(payload)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::layout::Size;
    use rthid_term::probe::CellSize;

    #[test]
    fn sixel_tmux_wrapping_escapes_inner_dcs_sequences() {
        let pixels = RgbaImage::from_pixel(20, 20, image::Rgba([255, 0, 0, 255]));
        let spec = SurfaceSpec {
            size: Size::new(2, 1),
            cell: CellSize::new(10, 20).unwrap(),
            passthrough: Passthrough::Tmux,
        };
        let frame = Frame::encode(pixels, spec, None).unwrap();
        assert_eq!(frame.bands.len(), 1);
        let payload = &frame.bands[0].payload;
        assert!(payload.starts_with("\x1bPtmux;\x1b\x1b[2X\x1b\x1bP"));
        assert!(payload.ends_with("\x1b\x1b\\\x1b\\"));
    }
}
