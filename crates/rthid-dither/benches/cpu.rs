//! CPU benchmarks for dithering and mass-study operations.

use std::sync::OnceLock;

use divan::Bencher;
use rthid_dither::{
    dither::{Algorithm, BayerSize, Diffusion, Kernel, Mode, Options, dither, make_palette},
    mass::{MONO, MassOptions, Ring, mass_study, rasterize},
};

const LONG_SIDE: u32 = 256;

fn input() -> &'static (Vec<u8>, usize, usize) {
    static INPUT: OnceLock<(Vec<u8>, usize, usize)> = OnceLock::new();
    INPUT.get_or_init(|| {
        let image = image::load_from_memory(include_bytes!("../tests/fixtures/pratt.png"))
            .unwrap()
            .thumbnail(LONG_SIDE, LONG_SIDE)
            .to_rgba8();
        let (w, h) = image.dimensions();
        (image.into_raw(), w as usize, h as usize)
    })
}

fn bench_dither(bencher: Bencher, options: Options) {
    let (rgba, w, h) = input();
    bencher.bench_local(|| dither(rgba, *w, *h, &options));
}

const KERNELS: [Kernel; 5] = [
    Kernel::Atkinson,
    Kernel::FloydSteinberg,
    Kernel::JarvisJudiceNinke,
    Kernel::Stucki,
    Kernel::SierraLite,
];

#[divan::bench(args = KERNELS)]
fn dither_diffusion(bencher: Bencher, kernel: Kernel) {
    let algorithm = Algorithm::Diffusion(Diffusion {
        kernel,
        ..Diffusion::default()
    });
    bench_dither(
        bencher,
        Options {
            algorithm,
            ..Options::default()
        },
    );
}

/// Four colors so the nearest color search costs what a real palette does.
#[divan::bench(args = KERNELS)]
fn dither_diffusion_color(bencher: Bencher, kernel: Kernel) {
    let algorithm = Algorithm::Diffusion(Diffusion {
        kernel,
        ..Diffusion::default()
    });
    bench_dither(
        bencher,
        Options {
            mode: Mode::Color,
            palette: make_palette(&["#172438", "#c45238", "#f3e8c8", "#6a8f6b"]).unwrap(),
            algorithm,
            ..Options::default()
        },
    );
}

#[divan::bench(args = [BayerSize::Two, BayerSize::Four, BayerSize::Eight])]
fn dither_bayer(bencher: Bencher, size: BayerSize) {
    let algorithm = Algorithm::Bayer(size);
    bench_dither(
        bencher,
        Options {
            algorithm,
            ..Options::default()
        },
    );
}

#[divan::bench]
fn dither_noise(bencher: Bencher) {
    let algorithm = Algorithm::Noise { seed: 42 };
    bench_dither(
        bencher,
        Options {
            algorithm,
            ..Options::default()
        },
    );
}

#[divan::bench]
fn dither_atkinson_color(bencher: Bencher) {
    let mode = Mode::Color;
    bench_dither(
        bencher,
        Options {
            mode,
            ..Options::default()
        },
    );
}

#[divan::bench]
fn mass_study_analysis(bencher: Bencher) {
    let (rgba, w, h) = input();
    let options = MassOptions::default();
    bencher.bench_local(|| mass_study(rgba, *w, *h, &options).unwrap());
}

#[divan::bench]
fn mass_study_rings(bencher: Bencher) {
    let (rgba, w, h) = input();
    let study = mass_study(rgba, *w, *h, &MassOptions::default()).unwrap();
    bencher.bench_local(|| study.rings());
}

#[divan::bench]
fn mass_study_rasterize(bencher: Bencher) {
    let (rgba, w, h) = input();
    let study = mass_study(rgba, *w, *h, &MassOptions::default()).unwrap();
    let rings = study.rings();
    bencher.bench_local(|| rasterize(&rings, study.w(), study.h(), 1));
}

/// A dotted mask stresses scan conversion with many short, disjoint contours.
#[divan::bench]
fn rasterize_dots(bencher: Bencher) {
    let (w, h) = (512, 4096);
    let mut dots = Vec::new();
    for y in (0..h).step_by(8) {
        for x in (0..w).step_by(8) {
            let (x, y) = (x as f64, y as f64);
            dots.push(Ring {
                points: vec![[x, y], [x + 2.0, y], [x + 2.0, y + 2.0], [x, y + 2.0]],
                hole: false,
                parent: None,
            });
        }
    }
    let tiers = [dots, vec![], vec![]];
    bencher.bench_local(|| rasterize(&tiers, w, h, 1));
}

#[divan::bench(args = [1, 8])]
fn mass_study_rgba(bencher: Bencher, scale: usize) {
    let (rgba, w, h) = input();
    let study = mass_study(rgba, *w, *h, &MassOptions::default()).unwrap();
    bencher.bench_local(|| study.rgba(w * scale, h * scale, &MONO));
}

fn main() {
    divan::main();
}
