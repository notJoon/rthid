//! Editor state, input handling and image exports shared by frontends.
//! Frontends supply display measurements, resolve pointer targets and edit text.

pub mod app;
pub mod brush;
pub mod document;
pub mod export;
pub mod grid;
pub mod input;
mod life;
pub mod memo;
pub mod modal;
pub mod print;
pub mod render;
pub mod selection;
pub mod session;
pub mod settings;
pub mod store;
pub mod view;
pub mod viewport;

/// Output formats shared by the editor and batch renderer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Composite raster image.
    Png,
    /// Composite and individual ink plates.
    Zip,
    /// Mass study sheet.
    Svg,
}

#[cfg(test)]
mod test_support;

#[cfg(any(test, feature = "test-util"))]
pub mod test_util;
