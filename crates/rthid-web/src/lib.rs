//! Browser entry point for measuring the dither core on canvas pixels.

use rthid_dither::dither::{
    Algorithm, BayerSize, Diffusion, Kernel, Mode, Options, dither, make_palette,
};
use wasm_bindgen::prelude::*;

/// Returns opaque pixels for ImageData or an error for invalid dimensions or settings.
#[wasm_bindgen]
#[allow(clippy::too_many_arguments)]
pub fn dither_rgba(
    rgba: &[u8],
    w: usize,
    h: usize,
    palette: &str,
    color: bool,
    algorithm: &str,
    strength: f64,
    serpentine: bool,
    seed: u64,
) -> Result<Vec<u8>, JsError> {
    parse_options(palette, color, algorithm, strength, serpentine, seed)
        .and_then(|options| render(rgba, w, h, &options))
        .map_err(|message| JsError::new(&message))
}

fn parse_options(
    palette: &str,
    color: bool,
    algorithm: &str,
    strength: f64,
    serpentine: bool,
    seed: u64,
) -> Result<Options, String> {
    if !(0.0..=1.0).contains(&strength) {
        return Err("strength must be finite and between 0 and 1".into());
    }
    let diffusion = |kernel| {
        Algorithm::Diffusion(Diffusion {
            kernel,
            strength,
            serpentine,
        })
    };
    let algorithm = match algorithm {
        "atkinson" => diffusion(Kernel::Atkinson),
        "floyd-steinberg" => diffusion(Kernel::FloydSteinberg),
        "jarvis" => diffusion(Kernel::JarvisJudiceNinke),
        "stucki" => diffusion(Kernel::Stucki),
        "sierra-lite" => diffusion(Kernel::SierraLite),
        "bayer2" => Algorithm::Bayer(BayerSize::Two),
        "bayer4" => Algorithm::Bayer(BayerSize::Four),
        "bayer8" => Algorithm::Bayer(BayerSize::Eight),
        "noise" => Algorithm::Noise { seed },
        name => return Err(format!("unknown algorithm: {name}")),
    };
    let colors: Vec<_> = palette.split(',').map(str::trim).collect();
    Ok(Options {
        palette: make_palette(&colors).map_err(|err| err.to_string())?,
        mode: if color { Mode::Color } else { Mode::Tone },
        algorithm,
        tone: Default::default(),
    })
}

fn render(rgba: &[u8], w: usize, h: usize, options: &Options) -> Result<Vec<u8>, String> {
    let bytes = w
        .checked_mul(h)
        .and_then(|n| n.checked_mul(4))
        .ok_or("image size overflow")?;
    if rgba.len() != bytes {
        return Err(format!(
            "expected {bytes} RGBA bytes for {w}x{h}, got {}",
            rgba.len()
        ));
    }
    Ok(dither(rgba, w, h, options)
        .into_iter()
        .flat_map(|index| {
            let [r, g, b] = options.palette[usize::from(index)].rgb;
            [r, g, b, 255]
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::{parse_options, render};
    use rthid_dither::dither::{Algorithm, BayerSize, Diffusion, Kernel, Mode};

    #[test]
    fn algorithm_names() {
        let parse = |name| parse_options("#fff", true, name, 0.25, false, 42).unwrap();
        for (name, kernel) in [
            ("atkinson", Kernel::Atkinson),
            ("floyd-steinberg", Kernel::FloydSteinberg),
            ("jarvis", Kernel::JarvisJudiceNinke),
            ("stucki", Kernel::Stucki),
            ("sierra-lite", Kernel::SierraLite),
        ] {
            let options = parse(name);
            assert_eq!(options.mode, Mode::Color);
            assert_eq!(
                options.algorithm,
                Algorithm::Diffusion(Diffusion {
                    kernel,
                    strength: 0.25,
                    serpentine: false
                })
            );
        }
        for (name, size) in [
            ("bayer2", BayerSize::Two),
            ("bayer4", BayerSize::Four),
            ("bayer8", BayerSize::Eight),
        ] {
            assert_eq!(parse(name).algorithm, Algorithm::Bayer(size));
        }
        assert_eq!(parse("noise").algorithm, Algorithm::Noise { seed: 42 });
        assert!(parse_options("#fff", false, "unknown", 1.0, true, 0).is_err());
    }

    #[test]
    fn invalid_palette() {
        assert!(parse_options("#000,badhex", false, "atkinson", 1.0, true, 0).is_err());
    }

    #[test]
    fn invalid_strength() {
        for strength in [-0.1, 1.1, f64::NAN, f64::INFINITY] {
            assert!(parse_options("#fff", false, "noise", strength, true, 0).is_err());
        }
    }

    #[test]
    fn invalid_image_size() {
        let options = parse_options("#fff", false, "atkinson", 1.0, true, 0).unwrap();
        for (w, h) in [(2, 1), (usize::MAX, 2), (usize::MAX, 1)] {
            assert!(render(&[0; 4], w, h, &options).is_err());
        }
    }

    #[test]
    fn maps_indices_to_opaque_sorted_palette_colors() {
        let options = parse_options("#fea, #123", false, "atkinson", 1.0, true, 0).unwrap();
        assert_eq!(options.mode, Mode::Tone);
        assert_eq!(
            render(&[255, 255, 255, 0, 0, 0, 0, 17], 2, 1, &options).unwrap(),
            [255, 238, 170, 255, 17, 34, 51, 255]
        );
    }
}
