//! iTerm2 Inline Images Protocol (OSC 1337) encoder sized in terminal character cells.

use std::fmt::Write as _;

use image::{
    ExtendedColorType, ImageEncoder, RgbaImage,
    codecs::png::{CompressionType, FilterType, PngEncoder},
};
use ratatui::{
    buffer::Buffer,
    layout::{Rect, Size},
};

use crate::protocol::{EncodeError, SurfaceSpec, stamp_overlay, write_clear_area};

/// Encoded OSC 1337 PNG sequence for a fixed cell rectangle.
pub(crate) struct Frame {
    payload: String,
    size: Size,
}

impl Frame {
    /// Encodes `pixels` as a fast PNG wrapped in OSC 1337 with explicit character-cell
    /// dimensions (`width=W;height=H;preserveAspectRatio=0`).
    ///
    /// Using character cells instead of `px` avoids macOS Retina half-size rendering
    /// because terminals report cell dimensions in logical points while interpreting
    /// OSC 1337 `px` as physical backing pixels.
    pub(crate) fn encode(pixels: &RgbaImage, spec: SurfaceSpec) -> Result<Self, EncodeError> {
        let (w, h) = pixels.dimensions();
        let mut png = Vec::new();
        PngEncoder::new_with_quality(&mut png, CompressionType::Fast, FilterType::Adaptive)
            .write_image(pixels.as_raw(), w, h, ExtendedColorType::Rgba8)
            .map_err(|err| EncodeError::new(format!("iTerm2 PNG encode error: {err}")))?;

        let estimated = png.len().div_ceil(3) * 4 + 128;
        let mut payload = String::with_capacity(estimated);
        spec.passthrough.write_framed(&mut payload, |frame| {
            write_clear_area(frame, spec.size.width, spec.size.height);
            let esc = frame.esc();
            let _ = write!(
                frame,
                "{esc}]1337;File=inline=1;size={};width={};height={};preserveAspectRatio=0;doNotMoveCursor=1:",
                png.len(),
                spec.size.width,
                spec.size.height,
            );
            frame.push_str(&base64_simd::STANDARD.encode_to_string(&png));
            frame.push_char('\x07');
        });
        Ok(Self {
            payload,
            size: spec.size,
        })
    }

    /// Stamps the encoded OSC 1337 sequence into `target` if it fits.
    pub(crate) fn render(&self, target: Rect, buf: &mut Buffer) {
        if self.size.width > target.width || self.size.height > target.height {
            return;
        }
        let area = Rect::new(target.x, target.y, self.size.width, self.size.height);
        stamp_overlay(&self.payload, area, buf);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rthid_term::{escape::Passthrough, probe::CellSize};

    #[test]
    fn iterm2_encodes_cell_dimensions_without_px_and_wraps_tmux() {
        let pixels = RgbaImage::new(120, 80);
        for passthrough in [Passthrough::Direct, Passthrough::Tmux] {
            let spec = SurfaceSpec {
                size: Size::new(12, 4),
                cell: CellSize::new(10, 20).unwrap(),
                passthrough,
            };
            let frame = Frame::encode(&pixels, spec).unwrap();
            let header = frame.payload.split_once(':').unwrap().0;
            assert!(
                header.contains(";width=12;height=4;preserveAspectRatio=0;doNotMoveCursor=1"),
                "unexpected header: {header}"
            );
            assert!(!header.contains("px;"), "unexpected px units: {header}");
            assert_eq!(
                frame.payload.starts_with("\x1bPtmux;"),
                passthrough.is_tmux()
            );
            assert_eq!(frame.payload.ends_with("\x1b\\"), passthrough.is_tmux());
        }
    }
}
