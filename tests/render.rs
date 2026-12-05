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

#[test]
fn duplicate_outputs_preserve_the_first_and_continue_the_batch() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    fs::create_dir(dir.join("other")).unwrap();
    image(dir, "cover.png");
    image::RgbImage::from_pixel(8, 12, image::Rgb([255; 3]))
        .save(dir.join("other/cover.png"))
        .unwrap();
    image(dir, "next.png");
    assert!(render(dir, &["cover.png"]).status.success());
    let first = fs::read(dir.join("cover-image.png")).unwrap();

    let output = render(dir, &["cover.png", "other/cover.png", "next.png"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("same output")
    );
    assert_eq!(fs::read(dir.join("cover-image.png")).unwrap(), first);
    assert!(dir.join("next-image.png").is_file());
}

#[test]
fn explicit_config_is_protected_without_a_template() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    image(dir, "cover.png");
    let config = dir.join("cover-image.png");
    fs::write(&config, "version = 1").unwrap();
    let output = render(dir, &["cover.png", "--config", "cover-image.png"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(fs::read_to_string(config).unwrap(), "version = 1");
}

#[test]
fn template_lookup_reports_config_diagnostics() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    image(dir, "cover.png");
    for (content, reason) in [
        ("version = 99", "unsupported config version 99"),
        (
            "[[template]]\nname = 'Zine'\nalgorithm = 'invalid-algorithm'",
            "invalid-algorithm",
        ),
    ] {
        fs::write(dir.join("config.toml"), content).unwrap();
        let output = render(
            dir,
            &["cover.png", "--template", "Zine", "--config", "config.toml"],
        );
        let error = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(error.contains(reason), "{error}");
    }
}
