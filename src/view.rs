//! Preview modes and the pixel data each mode displays.

use image::RgbaImage;
use rthid_dither::dither::PaletteColor;

/// Which pixels the preview shows.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    /// Composed card pixels.
    #[default]
    Original,
    /// Palette colors from dithering.
    Dithered,
    /// Four tones from the source mass study.
    Mass,
}

impl View {
    /// Label used in preview status text.
    pub fn name(self) -> &'static str {
        match self {
            Self::Original => "Original",
            Self::Dithered => "Dithered",
            Self::Mass => "Mass",
        }
    }
}

/// Borrowed pixels of the selected view.
#[derive(Clone, Copy)]
pub enum Pixels<'a> {
    /// Dithered pixels as palette indices and their colors.
    Indexed {
        /// One palette index per grid pixel.
        indices: &'a [u8],
        /// Colors referenced by the indices.
        palette: &'a [PaletteColor],
    },
    /// Screen layers sampled directly by enlarged previews.
    Blurred {
        /// Screen layers in grid coordinates.
        dots: crate::grid::BlurPreview<'a>,
        /// Build count of the blurred preview.
        version: u64,
    },
    /// Original or Mass pixels with their overview cache identity.
    Rgb {
        /// Colors at grid dimensions.
        image: &'a RgbaImage,
        /// Build count of the source cache.
        version: u64,
        /// Distinguishes caches with equal build counts.
        view: View,
    },
}

impl Pixels<'_> {
    /// Samples a grid pixel using the supplied row width.
    pub(crate) fn rgb(self, x: u32, y: u32, width: u32) -> [u8; 3] {
        let i = (y * width + x) as usize;
        match self {
            Self::Blurred { dots, .. } => dots.rgb(x, y),
            Self::Indexed { indices, palette } => palette[usize::from(indices[i])].rgb,
            Self::Rgb { image, .. } => image.as_raw()[i * 4..i * 4 + 3].try_into().unwrap(),
        }
    }
}
