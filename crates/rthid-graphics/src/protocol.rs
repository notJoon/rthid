//! Declarative protocol policies, surface geometry, and unified encoded frame dispatch.

use std::{fmt, num::NonZeroU16, time::Duration};

use image::RgbaImage;
use ratatui::{
    buffer::{Buffer, CellDiffOption},
    layout::{Rect, Size},
};
use rthid_term::{CellSize, Passthrough, ProbeOptions, TerminalKind, TerminalProfile};

use crate::{iterm2, kitty, sixel};

/// Marks a buffer cell containing an escape sequence as occupying one terminal column.
pub(crate) const UNIT_WIDTH: CellDiffOption =
    CellDiffOption::ForcedWidth(NonZeroU16::new(1).unwrap());

/// Image protocol selected for rendering into a ratatui buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProtocolKind {
    /// Kitty Graphics Protocol with Unicode placeholder cells.
    Kitty,
    /// iTerm2 Inline Images Protocol (OSC 1337) sized in character cells.
    Iterm2,
    /// Sixel bitmap graphics with incremental horizontal band caching.
    Sixel,
}

/// How a protocol occupies cells relative to ratatui's buffer differ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlacementMode {
    /// Image is addressed by visible placeholder characters that normal buffer diffing tracks.
    PlaceholderCells,
    /// Image overlays cells outside buffer diffing, so vacated cells need `AlwaysUpdate`.
    DirectOverlay,
}

/// Coordinate unit used by the terminal to size the rendered image.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SizingUnit {
    /// Sized by terminal character cells (`c=W,r=H` or `width=W;height=H`), independent of DPI.
    Cells,
    /// Sized 1:1 in terminal pixels from the detected cell dimensions.
    DevicePixels,
}

impl ProtocolKind {
    /// Human-readable label shown in status lines.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Kitty => "kitty",
            Self::Iterm2 => "iTerm2",
            Self::Sixel => "sixel",
        }
    }

    /// Buffer invalidation policy when this protocol moves or hides.
    pub(crate) const fn placement_mode(self) -> PlacementMode {
        match self {
            Self::Kitty => PlacementMode::PlaceholderCells,
            Self::Iterm2 | Self::Sixel => PlacementMode::DirectOverlay,
        }
    }

    /// Coordinate unit used by the protocol's placement escape sequence.
    #[cfg(test)]
    pub(crate) const fn sizing_unit(self) -> SizingUnit {
        match self {
            Self::Kitty | Self::Iterm2 => SizingUnit::Cells,
            Self::Sixel => SizingUnit::DevicePixels,
        }
    }

    /// Whether dropping a live renderer should send a terminal-side cleanup sequence.
    pub(crate) const fn cleanup_on_drop(self) -> bool {
        matches!(self, Self::Kitty)
    }

    /// Probe options tailored to the detected terminal family, or `None` to skip probing.
    pub(crate) fn probe_options(kind: TerminalKind) -> Option<ProbeOptions> {
        let timeout = Duration::from_millis(200);
        match kind {
            // Apple Terminal supports no inline image protocol.
            TerminalKind::AppleTerminal => None,
            // iTerm2, WezTerm, and Konsole use the iTerm2 protocol directly.
            TerminalKind::Iterm2 | TerminalKind::WezTerm | TerminalKind::Konsole => {
                Some(ProbeOptions {
                    timeout,
                    query_kitty: false,
                    query_sixel: false,
                })
            }
            TerminalKind::Other => Some(ProbeOptions {
                timeout,
                query_kitty: true,
                query_sixel: true,
            }),
        }
    }

    /// Selects the preferred image protocol from a probed terminal profile.
    pub(crate) fn select(profile: &TerminalProfile) -> Option<Self> {
        // Without cell geometry we cannot fit aspect-preserving pixel buffers.
        profile.cell_size?;
        match profile.kind {
            TerminalKind::AppleTerminal => None,
            TerminalKind::Iterm2 | TerminalKind::WezTerm | TerminalKind::Konsole => {
                Some(Self::Iterm2)
            }
            TerminalKind::Other => {
                if profile.graphics.kitty {
                    Some(Self::Kitty)
                } else if profile.graphics.sixel {
                    Some(Self::Sixel)
                } else if profile.graphics.iterm2_hint {
                    Some(Self::Iterm2)
                } else {
                    None
                }
            }
        }
    }
}

/// Geometry and framing parameters shared by every protocol encoder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SurfaceSpec {
    /// Target rectangle size in terminal character cells.
    pub(crate) size: Size,
    /// Detected pixel dimensions of one terminal cell.
    pub(crate) cell: CellSize,
    /// Direct or tmux passthrough framing.
    pub(crate) passthrough: Passthrough,
}

/// Error returned when a protocol encoder fails to encode a fitted image.
#[derive(Debug)]
pub(crate) struct EncodeError(String);

impl EncodeError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for EncodeError {}

/// Protocol-encoded image ready to be stamped into a ratatui buffer.
pub(crate) enum EncodedFrame {
    Kitty(kitty::Frame),
    Iterm2(iterm2::Frame),
    Sixel(sixel::Frame),
}

impl EncodedFrame {
    /// Encodes `pixels` (already fitted to `spec`) for `kind`.
    pub(crate) fn encode(
        kind: ProtocolKind,
        pixels: RgbaImage,
        spec: SurfaceSpec,
        previous: Option<sixel::Frame>,
    ) -> Result<Self, EncodeError> {
        match kind {
            ProtocolKind::Kitty => Ok(Self::Kitty(kitty::Frame::encode(
                &pixels,
                spec,
                kitty::IMAGE_ID,
            ))),
            ProtocolKind::Iterm2 => iterm2::Frame::encode(&pixels, spec).map(Self::Iterm2),
            ProtocolKind::Sixel => sixel::Frame::encode(pixels, spec, previous).map(Self::Sixel),
        }
    }

    /// Writes this frame into `buf` at `target`.
    pub(crate) fn render(&mut self, target: Rect, buf: &mut Buffer) {
        match self {
            Self::Kitty(frame) => frame.render(target, buf),
            Self::Iterm2(frame) => frame.render(target, buf),
            Self::Sixel(frame) => frame.render(target, buf),
        }
    }

    /// Extracts an existing Sixel frame so unchanged horizontal bands can be reused.
    pub(crate) fn into_sixel(self) -> Option<sixel::Frame> {
        match self {
            Self::Sixel(frame) => Some(frame),
            Self::Kitty(_) | Self::Iterm2(_) => None,
        }
    }
}

/// Writes an overlay payload into the top-left cell of `area` and skips the remaining cells.
pub(crate) fn stamp_overlay(payload: &str, area: Rect, buf: &mut Buffer) {
    if area.is_empty() {
        return;
    }
    if let Some(cell) = buf.cell_mut((area.x, area.y)) {
        cell.set_symbol(payload).set_diff_option(UNIT_WIDTH);
    }
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            if x == area.left() && y == area.top() {
                continue;
            }
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_diff_option(CellDiffOption::Skip);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rthid_term::ProbedGraphics;

    fn profile(
        kind: TerminalKind,
        cell: Option<CellSize>,
        graphics: ProbedGraphics,
    ) -> TerminalProfile {
        TerminalProfile {
            kind,
            passthrough: Passthrough::Direct,
            cell_size: cell,
            graphics,
        }
    }

    #[test]
    fn protocol_selection_respects_terminal_policies_and_cell_size() {
        let cell = CellSize::new(10, 20);
        let all = ProbedGraphics {
            kitty: true,
            sixel: true,
            iterm2_hint: true,
        };
        assert_eq!(
            ProtocolKind::select(&profile(TerminalKind::AppleTerminal, cell, all)),
            None
        );
        assert_eq!(
            ProtocolKind::select(&profile(TerminalKind::Other, None, all)),
            None
        );
        assert_eq!(
            ProtocolKind::select(&profile(TerminalKind::Iterm2, cell, all)),
            Some(ProtocolKind::Iterm2)
        );
        assert_eq!(
            ProtocolKind::select(&profile(TerminalKind::WezTerm, cell, all)),
            Some(ProtocolKind::Iterm2)
        );
        assert_eq!(
            ProtocolKind::select(&profile(TerminalKind::Konsole, cell, all)),
            Some(ProtocolKind::Iterm2)
        );
        assert_eq!(
            ProtocolKind::select(&profile(TerminalKind::Other, cell, all)),
            Some(ProtocolKind::Kitty)
        );
        assert_eq!(
            ProtocolKind::select(&profile(
                TerminalKind::Other,
                cell,
                ProbedGraphics {
                    kitty: false,
                    sixel: true,
                    iterm2_hint: true,
                }
            )),
            Some(ProtocolKind::Sixel)
        );
        assert_eq!(
            ProtocolKind::select(&profile(
                TerminalKind::Other,
                cell,
                ProbedGraphics {
                    kitty: false,
                    sixel: false,
                    iterm2_hint: true,
                }
            )),
            Some(ProtocolKind::Iterm2)
        );
        assert_eq!(
            ProtocolKind::select(&profile(
                TerminalKind::Other,
                cell,
                ProbedGraphics::default()
            )),
            None
        );
    }

    #[test]
    fn protocol_metadata_distinguishes_cell_and_pixel_policies() {
        assert_eq!(ProtocolKind::Kitty.sizing_unit(), SizingUnit::Cells);
        assert_eq!(ProtocolKind::Iterm2.sizing_unit(), SizingUnit::Cells);
        assert_eq!(ProtocolKind::Sixel.sizing_unit(), SizingUnit::DevicePixels);

        assert_eq!(
            ProtocolKind::Kitty.placement_mode(),
            PlacementMode::PlaceholderCells
        );
        assert_eq!(
            ProtocolKind::Iterm2.placement_mode(),
            PlacementMode::DirectOverlay
        );
        assert_eq!(
            ProtocolKind::Sixel.placement_mode(),
            PlacementMode::DirectOverlay
        );
    }
}
