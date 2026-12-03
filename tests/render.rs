//! Batch rendering through the command line without a terminal.

use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn render(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rthid"))
        .current_dir(dir)
        .arg("render")
        .args(args)
        .output()
        .unwrap()
}

fn image(dir: &Path, name: &str) {
    image::RgbImage::from_pixel(8, 12, image::Rgb([40, 70, 100]))
        .save(dir.join(name))
        .unwrap();
}

#[test]
fn writes_png_zip_and_svg() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    image(dir, "photo.png");
    for (format, file) in [
        ("png", "photo-image-300dpi.png"),
        ("zip", "photo-image-300dpi.zip"),
        ("svg", "photo-image.svg"),
    ] {
        let output = render(
            dir,
            &[
                "photo.png",
                "--format",
                format,
                "--dpi",
                "300",
                "--out-dir",
                "prints",
            ],
        );
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8(output.stdout).unwrap().trim_end(),
            Path::new("prints").join(file).to_str().unwrap()
        );
        let bytes = fs::read(dir.join("prints").join(file)).unwrap();
        match format {
            "png" => assert!(image::load_from_memory(&bytes).is_ok()),
            "zip" => {
                assert!(bytes.starts_with(b"PK\x03\x04"));
                assert!(
                    bytes
                        .windows(b"photo-image-300dpi-composite.png".len())
                        .any(|s| s == b"photo-image-300dpi-composite.png")
                );
            }
            _ => assert!(String::from_utf8(bytes).unwrap().contains("<svg")),
        }
    }
}

#[test]
fn template_lookup_precedes_output_and_lists_available_names() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    image(dir, "photo.png");
    fs::write(
        dir.join("config.toml"),
        "version = 1\n[[template]]\nname = 'Zine'\ncard = 'square'\n",
    )
    .unwrap();
    let args = [
        "photo.png",
        "--config",
        "config.toml",
        "--out-dir",
        "prints",
        "--template",
    ];
    let output = render(dir, &[&args[..], &["Unknown"]].concat());
    assert_eq!(output.status.code(), Some(1));
    let errors = String::from_utf8(output.stderr).unwrap();
    assert!(
        errors.contains("Unknown") && errors.contains("Zine"),
        "{errors}"
    );
    assert!(output.stdout.is_empty());
    assert!(!dir.join("prints").exists());
    let output = render(dir, &[&args[..], &["Zine"]].concat());
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(dir.join("prints/photo-square.png").is_file());
}

#[test]
fn failed_inputs_leave_later_sources_intact_and_still_render_them() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    image(dir, "photo.png");
    image(dir, "photo-image.png");
    let source = fs::read(dir.join("photo-image.png")).unwrap();
    let output = render(dir, &["missing.png", ".", "photo.png", "photo-image.png"]);
    assert_eq!(output.status.code(), Some(1));
    let errors = String::from_utf8(output.stderr).unwrap();
    assert!(errors.contains("missing.png") && errors.contains("overwrite an input"));
    assert_eq!(fs::read(dir.join("photo-image.png")).unwrap(), source);
    assert_eq!(String::from_utf8(output.stdout).unwrap().lines().count(), 1);
    assert!(dir.join("photo-image-image.png").is_file());
}
