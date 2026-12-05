//! Home directory expansion for entered paths.

use std::path::{Path, PathBuf};

/// Expands only `~` and `~/` when a home directory is supplied.
pub fn expand_tilde(text: &str, home: Option<&Path>) -> PathBuf {
    if let Some(home) = home {
        if text == "~" {
            return home.to_path_buf();
        }
        if let Some(rest) = text.strip_prefix("~/") {
            return home.join(rest);
        }
    }
    PathBuf::from(text)
}

/// Resolves an entered path against the picker directory after expanding home.
pub fn resolve_entered(path: &Path, dir: Option<&Path>) -> PathBuf {
    let expanded = path.to_str().map_or_else(
        || path.to_path_buf(),
        |text| expand_tilde(text, std::env::var_os("HOME").as_deref().map(Path::new)),
    );
    if expanded.is_relative() {
        dir.map_or_else(|| expanded.clone(), |dir| dir.join(&expanded))
    } else {
        expanded
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tilde_expansion_only_uses_a_home_prefix() {
        for (text, home, expected) in [
            ("~", Some(Path::new("/home/me")), "/home/me"),
            (
                "~/photo.png",
                Some(Path::new("/home/me")),
                "/home/me/photo.png",
            ),
            (
                "~other/photo.png",
                Some(Path::new("/home/me")),
                "~other/photo.png",
            ),
            ("photo~.png", Some(Path::new("/home/me")), "photo~.png"),
            ("~/photo.png", None, "~/photo.png"),
            ("~", None, "~"),
        ] {
            assert_eq!(expand_tilde(text, home), PathBuf::from(expected));
        }
    }
}
