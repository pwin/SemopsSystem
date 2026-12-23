//! Paths as the workbook's tool writes them: made absolute and normalised, and relative to a
//! catalogue's directory with `/` separators, whatever the platform.

use std::path::{Component, Path, PathBuf};

/// `path` made absolute against the working directory, with `.` and `..` taken out. Unlike
/// `canonicalize`, the file need not exist and no `\\?\` prefix appears on Windows.
pub(crate) fn absolute(path: &Path) -> PathBuf {
    let joined = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut out = PathBuf::new();
    for part in joined.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// `path` relative to the directory `base`, `/`-separated, as `os.path.relpath` gives it.
/// On another drive, where no relative path leads, it is `path` made absolute.
pub(crate) fn relative(path: &Path, base: &Path) -> String {
    let path = absolute(path);
    let base = absolute(base);
    let ours: Vec<_> = path.components().collect();
    let theirs: Vec<_> = base.components().collect();
    let shared = ours
        .iter()
        .zip(&theirs)
        .take_while(|(a, b)| same(a, b))
        .count();
    let rooted = |c: &Component<'_>| matches!(c, Component::Prefix(_) | Component::RootDir);
    if ours.first().is_some_and(rooted) && !ours[..shared].iter().any(rooted) {
        return display(&path);
    }
    let mut parts: Vec<String> = Vec::new();
    for _ in shared..theirs.len() {
        parts.push("..".to_owned());
    }
    for part in &ours[shared..] {
        parts.push(part.as_os_str().to_string_lossy().into_owned());
    }
    if parts.is_empty() {
        ".".to_owned()
    } else {
        parts.join("/")
    }
}

/// Two path components the same, ignoring case on Windows, where the file system does.
fn same(a: &Component<'_>, b: &Component<'_>) -> bool {
    if cfg!(windows) {
        a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
    } else {
        a == b
    }
}

/// `path`, as text with `/` separators, for messages and reports.
pub(crate) fn display(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_paths_climb_and_descend() {
        let base = absolute(Path::new("a/b"));
        assert_eq!(relative(&base.join("c/d.ttl"), &base), "c/d.ttl");
        assert_eq!(
            relative(&base.join("../../x/y.ttl"), &base),
            "../../x/y.ttl"
        );
        assert_eq!(relative(&base, &base), ".");
    }

    #[cfg(windows)]
    #[test]
    fn another_drive_is_absolute() {
        assert_eq!(
            relative(Path::new(r"E:\data\core.ttl"), Path::new(r"C:\catalogues")),
            "E:/data/core.ttl"
        );
    }
}
