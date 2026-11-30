use image::RgbaImage;
use ratatui::{
    buffer::Buffer,
    layout::{Rect, Size},
    widgets::Widget,
};
use ratatui_image::{
    Image,
    errors::Errors,
    picker::Picker,
    protocol::{Protocol, sixel::Sixel},
};
use rayon::prelude::*;

// Six cell rows end on a six-pixel Sixel band boundary at every font height.
pub(super) const BAND_ROWS: u16 = 6;

pub(super) struct Bands {
    pixels: RgbaImage,
    protocols: Vec<Protocol>,
}

impl Bands {
    pub(super) fn encode(
        pixels: RgbaImage,
        size: Size,
        picker: &Picker,
        previous: Option<Self>,
    ) -> Result<Self, Errors> {
        let width = pixels.width();
        let cell_height = usize::from(picker.font_size().height);
        let row_bytes = width as usize * 4;
        // Cap the number of independent palettes and encoder jobs on tall terminals.
        let rows = size.height.div_ceil(8).next_multiple_of(BAND_ROWS);
        let band_bytes = row_bytes * cell_height * usize::from(rows);
        let (old_pixels, old_protocols) = previous
            .map(|old| (old.pixels.into_raw(), old.protocols))
            .unwrap_or_default();
        let mut old = old_pixels.chunks(band_bytes).zip(old_protocols);
        let jobs: Vec<_> = pixels
            .as_raw()
            .chunks(band_bytes)
            .map(|rgba| {
                let cached = old
                    .next()
                    .and_then(|(bytes, protocol)| (bytes == rgba).then_some(protocol));
                (rgba, cached)
            })
            .collect();
        let tmux = picker.tmux_detected();
        let protocols = jobs
            .into_par_iter()
            .map(|(rgba, cached)| {
                if let Some(protocol) = cached {
                    return Ok(protocol);
                }
                let height = rgba.len() / row_bytes;
                let band = RgbaImage::from_raw(width, height as u32, rgba.to_vec())
                    .expect("whole pixel rows");
                let cells = Size::new(size.width, (height / cell_height) as u16);
                Sixel::new(band.into(), cells, tmux).map(Protocol::Sixel)
            })
            .collect::<Result<_, Errors>>()?;
        Ok(Self { pixels, protocols })
    }

    pub(super) fn render(&self, target: Rect, buf: &mut Buffer) {
        let mut y = target.y;
        for protocol in &self.protocols {
            let height = protocol.size().height;
            Image::new(protocol).render(Rect::new(target.x, y, target.width, height), buf);
            y = y.saturating_add(height);
        }
    }
}
