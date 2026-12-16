//! Kitty Graphics Protocol encoder using Unicode placeholder cells.

use std::fmt::Write as _;

use base64_simd::AsOut;
use image::RgbaImage;
use ratatui::{
    buffer::Buffer,
    layout::{Rect, Size},
    style::Color,
};
use rthid_term::escape::Passthrough;

use crate::protocol::{SurfaceSpec, UNIT_WIDTH};

/// Fixed image id ("rth" in ASCII) so each upload replaces the previous image
/// and exit cleanup can delete it cleanly.
pub(crate) const IMAGE_ID: u32 = 0x727468;

/// Unicode placeholder character reserved by the Kitty Graphics Protocol.
const PLACEHOLDER: char = '\u{10EEEE}';

/// 3072 raw bytes encode to 4096 base64 characters, matching Kitty's chunk limit.
const RAW_CHUNK_BYTES: usize = 3072;

/// Encoded Kitty image upload plus cell dimensions for placeholder rendering.
pub(crate) struct Frame {
    transmit: String,
    transmitted: bool,
    size: Size,
    fg: Color,
    id_extra: u16,
}

impl Frame {
    /// Encodes `pixels` as a chunked Kitty virtual placement sized in character cells (`c`, `r`).
    pub(crate) fn encode(pixels: &RgbaImage, spec: SurfaceSpec, id: u32) -> Self {
        let transmit = encode_transmit(pixels, spec.size, id, spec.passthrough);
        let [id_extra, r, g, b] = id.to_be_bytes();
        Self {
            transmit,
            transmitted: false,
            size: spec.size,
            fg: Color::Rgb(r, g, b),
            id_extra: u16::from(id_extra),
        }
    }

    /// Paints Unicode placeholder cells into `target`, transmitting the image payload once.
    pub(crate) fn render(&mut self, target: Rect, buf: &mut Buffer) {
        let max = DIACRITICS.len() as u16;
        let width = target.width.min(self.size.width).min(max);
        let height = target.height.min(self.size.height).min(max);
        if width == 0 || height == 0 {
            return;
        }
        let mut send_transmit = !self.transmitted;
        self.transmitted = true;

        let mut symbol = String::with_capacity(64);
        for y in 0..height {
            for x in 0..width {
                let Some(cell) = buf.cell_mut((target.x + x, target.y + y)) else {
                    continue;
                };
                symbol.clear();
                if send_transmit {
                    symbol.push_str(&self.transmit);
                    send_transmit = false;
                }
                symbol.push(PLACEHOLDER);
                if x == 0 {
                    symbol.push(diacritic(y));
                    symbol.push(diacritic(0));
                    symbol.push(diacritic(self.id_extra));
                }
                cell.set_symbol(&symbol)
                    .set_fg(self.fg)
                    .set_diff_option(UNIT_WIDTH);
            }
        }
    }
}

/// Builds the Kitty command that deletes the pinned image id on exit.
pub(crate) fn delete_sequence(passthrough: Passthrough, id: u32) -> String {
    let mut seq = String::with_capacity(32);
    passthrough.write_framed(&mut seq, |frame| {
        let esc = frame.esc();
        let _ = write!(frame, "{esc}_Ga=d,d=I,i={id}{esc}\\");
    });
    seq
}

fn encode_transmit(pixels: &RgbaImage, size: Size, id: u32, passthrough: Passthrough) -> String {
    let raw = pixels.as_raw();
    let (w, h) = pixels.dimensions();
    let chunks = raw.chunks(RAW_CHUNK_BYTES);
    let chunk_count = chunks.len().max(1);
    let estimated = raw.len().div_ceil(3) * 4 + chunk_count * 48 + 64;
    let mut out = String::with_capacity(estimated);

    let mut encoded = [0; 4096];
    for (index, chunk) in chunks.enumerate() {
        let more = u8::from(index + 1 < chunk_count);
        passthrough.write_framed(&mut out, |frame| {
            let esc = frame.esc();
            let _ = write!(frame, "{esc}_Gq=2,");
            if index == 0 {
                let _ = write!(
                    frame,
                    "i={id},a=T,U=1,f=32,t=d,s={w},v={h},c={},r={},",
                    size.width, size.height
                );
            }
            let _ = write!(frame, "m={more};");
            frame.push_str(
                base64_simd::STANDARD.encode_as_str(chunk, encoded.as_mut_slice().as_out()),
            );
            let _ = write!(frame, "{esc}\\");
        });
    }
    out
}

#[inline]
fn diacritic(index: u16) -> char {
    *DIACRITICS.get(usize::from(index)).unwrap_or(&DIACRITICS[0])
}

/// Official Kitty row/column diacritics table (297 entries).
/// Source: <https://sw.kovidgoyal.net/kitty/graphics-protocol/#unicode-placeholders>
#[rustfmt::skip]
static DIACRITICS: [char; 297] = [
    '\u{0305}', '\u{030D}', '\u{030E}', '\u{0310}', '\u{0312}', '\u{033D}', '\u{033E}', '\u{033F}',
    '\u{0346}', '\u{034A}', '\u{034B}', '\u{034C}', '\u{0350}', '\u{0351}', '\u{0352}', '\u{0357}',
    '\u{035B}', '\u{0363}', '\u{0364}', '\u{0365}', '\u{0366}', '\u{0367}', '\u{0368}', '\u{0369}',
    '\u{036A}', '\u{036B}', '\u{036C}', '\u{036D}', '\u{036E}', '\u{036F}', '\u{0483}', '\u{0484}',
    '\u{0485}', '\u{0486}', '\u{0487}', '\u{0592}', '\u{0593}', '\u{0594}', '\u{0595}', '\u{0597}',
    '\u{0598}', '\u{0599}', '\u{059C}', '\u{059D}', '\u{059E}', '\u{059F}', '\u{05A0}', '\u{05A1}',
    '\u{05A8}', '\u{05A9}', '\u{05AB}', '\u{05AC}', '\u{05AF}', '\u{05C4}', '\u{0610}', '\u{0611}',
    '\u{0612}', '\u{0613}', '\u{0614}', '\u{0615}', '\u{0616}', '\u{0617}', '\u{0657}', '\u{0658}',
    '\u{0659}', '\u{065A}', '\u{065B}', '\u{065D}', '\u{065E}', '\u{06D6}', '\u{06D7}', '\u{06D8}',
    '\u{06D9}', '\u{06DA}', '\u{06DB}', '\u{06DC}', '\u{06DF}', '\u{06E0}', '\u{06E1}', '\u{06E2}',
    '\u{06E4}', '\u{06E7}', '\u{06E8}', '\u{06EB}', '\u{06EC}', '\u{0730}', '\u{0732}', '\u{0733}',
    '\u{0735}', '\u{0736}', '\u{073A}', '\u{073D}', '\u{073F}', '\u{0740}', '\u{0741}', '\u{0743}',
    '\u{0745}', '\u{0747}', '\u{0749}', '\u{074A}', '\u{07EB}', '\u{07EC}', '\u{07ED}', '\u{07EE}',
    '\u{07EF}', '\u{07F0}', '\u{07F1}', '\u{07F3}', '\u{0816}', '\u{0817}', '\u{0818}', '\u{0819}',
    '\u{081B}', '\u{081C}', '\u{081D}', '\u{081E}', '\u{081F}', '\u{0820}', '\u{0821}', '\u{0822}',
    '\u{0823}', '\u{0825}', '\u{0826}', '\u{0827}', '\u{0829}', '\u{082A}', '\u{082B}', '\u{082C}',
    '\u{082D}', '\u{0951}', '\u{0953}', '\u{0954}', '\u{0F82}', '\u{0F83}', '\u{0F86}', '\u{0F87}',
    '\u{135D}', '\u{135E}', '\u{135F}', '\u{17DD}', '\u{193A}', '\u{1A17}', '\u{1A75}', '\u{1A76}',
    '\u{1A77}', '\u{1A78}', '\u{1A79}', '\u{1A7A}', '\u{1A7B}', '\u{1A7C}', '\u{1B6B}', '\u{1B6D}',
    '\u{1B6E}', '\u{1B6F}', '\u{1B70}', '\u{1B71}', '\u{1B72}', '\u{1B73}', '\u{1CD0}', '\u{1CD1}',
    '\u{1CD2}', '\u{1CDA}', '\u{1CDB}', '\u{1CE0}', '\u{1DC0}', '\u{1DC1}', '\u{1DC3}', '\u{1DC4}',
    '\u{1DC5}', '\u{1DC6}', '\u{1DC7}', '\u{1DC8}', '\u{1DC9}', '\u{1DCB}', '\u{1DCC}', '\u{1DD1}',
    '\u{1DD2}', '\u{1DD3}', '\u{1DD4}', '\u{1DD5}', '\u{1DD6}', '\u{1DD7}', '\u{1DD8}', '\u{1DD9}',
    '\u{1DDA}', '\u{1DDB}', '\u{1DDC}', '\u{1DDD}', '\u{1DDE}', '\u{1DDF}', '\u{1DE0}', '\u{1DE1}',
    '\u{1DE2}', '\u{1DE3}', '\u{1DE4}', '\u{1DE5}', '\u{1DE6}', '\u{1DFE}', '\u{20D0}', '\u{20D1}',
    '\u{20D4}', '\u{20D5}', '\u{20D6}', '\u{20D7}', '\u{20DB}', '\u{20DC}', '\u{20E1}', '\u{20E7}',
    '\u{20E9}', '\u{20F0}', '\u{2CEF}', '\u{2CF0}', '\u{2CF1}', '\u{2DE0}', '\u{2DE1}', '\u{2DE2}',
    '\u{2DE3}', '\u{2DE4}', '\u{2DE5}', '\u{2DE6}', '\u{2DE7}', '\u{2DE8}', '\u{2DE9}', '\u{2DEA}',
    '\u{2DEB}', '\u{2DEC}', '\u{2DED}', '\u{2DEE}', '\u{2DEF}', '\u{2DF0}', '\u{2DF1}', '\u{2DF2}',
    '\u{2DF3}', '\u{2DF4}', '\u{2DF5}', '\u{2DF6}', '\u{2DF7}', '\u{2DF8}', '\u{2DF9}', '\u{2DFA}',
    '\u{2DFB}', '\u{2DFC}', '\u{2DFD}', '\u{2DFE}', '\u{2DFF}', '\u{A66F}', '\u{A67C}', '\u{A67D}',
    '\u{A6F0}', '\u{A6F1}', '\u{A8E0}', '\u{A8E1}', '\u{A8E2}', '\u{A8E3}', '\u{A8E4}', '\u{A8E5}',
    '\u{A8E6}', '\u{A8E7}', '\u{A8E8}', '\u{A8E9}', '\u{A8EA}', '\u{A8EB}', '\u{A8EC}', '\u{A8ED}',
    '\u{A8EE}', '\u{A8EF}', '\u{A8F0}', '\u{A8F1}', '\u{AAB0}', '\u{AAB2}', '\u{AAB3}', '\u{AAB7}',
    '\u{AAB8}', '\u{AABE}', '\u{AABF}', '\u{AAC1}', '\u{FE20}', '\u{FE21}', '\u{FE22}', '\u{FE23}',
    '\u{FE24}', '\u{FE25}', '\u{FE26}', '\u{10A0F}', '\u{10A38}', '\u{1D185}', '\u{1D186}', '\u{1D187}',
    '\u{1D188}', '\u{1D189}', '\u{1D1AA}', '\u{1D1AB}', '\u{1D1AC}', '\u{1D1AD}', '\u{1D242}', '\u{1D243}',
    '\u{1D244}',
];

#[cfg(test)]
mod tests {
    use super::*;
    use rthid_term::probe::CellSize;

    #[test]
    fn encode_includes_explicit_cell_dimensions_and_tmux_framing() {
        let pixels = RgbaImage::new(20, 40);
        let spec = SurfaceSpec {
            size: Size::new(2, 2),
            cell: CellSize::new(10, 20).unwrap(),
            passthrough: Passthrough::Tmux,
        };
        let frame = Frame::encode(&pixels, spec, IMAGE_ID);
        assert!(frame.transmit.starts_with("\x1bPtmux;\x1b\x1b_Gq=2,"));
        assert!(
            frame
                .transmit
                .contains(&format!("i={IMAGE_ID},a=T,U=1,f=32,t=d,s=20,v=40,c=2,r=2,"))
        );
        assert!(frame.transmit.ends_with("\x1b\x1b\\\x1b\\"));
    }

    #[test]
    fn delete_sequence_respects_passthrough() {
        assert_eq!(
            delete_sequence(Passthrough::Direct, IMAGE_ID),
            format!("\x1b_Ga=d,d=I,i={IMAGE_ID}\x1b\\")
        );
        assert_eq!(
            delete_sequence(Passthrough::Tmux, IMAGE_ID),
            format!("\x1bPtmux;\x1b\x1b_Ga=d,d=I,i={IMAGE_ID}\x1b\x1b\\\x1b\\")
        );
    }
}
