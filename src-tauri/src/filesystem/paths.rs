use std::path::{Component, Path, PathBuf};

use crate::filesystem::filename::sanitize_filename;
use crate::utils::{Result, VortexError};

#[cfg(unix)]
const PROTECTED_ROOTS: &[&str] = &[
    "/bin",
    "/boot",
    "/dev",
    "/etc",
    "/lib",
    "/lib64",
    "/proc",
    "/sbin",
    "/sys",
    "/usr",
    "/System",
    "/Library",
    "/private/etc",
    "/private/var/db",
    "/Applications",
    "/cores",
];

/// Validates a user-chosen download directory and returns its canonical form.
pub fn validate_download_dir(dir: &Path) -> Result<PathBuf> {
    if !dir.is_absolute() {
        return Err(VortexError::UnsafePath(
            "the folder must be an absolute path".into(),
        ));
    }
    let canonical = dir
        .canonicalize()
        .map_err(|_| VortexError::UnsafePath("the folder does not exist".into()))?;
    if !canonical.is_dir() {
        return Err(VortexError::UnsafePath("the path is not a folder".into()));
    }
    if canonical.parent().is_none() || is_protected(&canonical) {
        return Err(VortexError::UnsafePath(
            "downloads cannot be saved to a system folder".into(),
        ));
    }
    Ok(readable_canonical(canonical))
}

/// Drops the Windows verbatim prefix so stored download folders stay readable.
fn readable_canonical(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let text = path.to_string_lossy();
        if let Some(rest) = text.strip_prefix(r"\\?\")
            && rest.as_bytes().get(1) == Some(&b':')
        {
            return PathBuf::from(rest);
        }
    }
    path
}

#[cfg(unix)]
fn is_protected(path: &Path) -> bool {
    PROTECTED_ROOTS.iter().any(|root| path.starts_with(root))
}

#[cfg(windows)]
fn is_protected(path: &Path) -> bool {
    let first = path.components().find_map(|c| match c {
        Component::Normal(name) => Some(name.to_string_lossy().to_ascii_lowercase()),
        _ => None,
    });
    matches!(
        first.as_deref(),
        Some("windows" | "program files" | "program files (x86)" | "programdata")
    )
}

/// Joins a single filename onto `root`, refusing anything that could escape it.
pub fn resolve_in_dir(root: &Path, filename: &str) -> Result<PathBuf> {
    let mut components = Path::new(filename).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => {}
        _ => return Err(VortexError::UnsafePath("invalid filename".into())),
    }
    if filename.contains(['/', '\\', '\0']) {
        return Err(VortexError::UnsafePath("invalid filename".into()));
    }
    let root = root.canonicalize()?;
    let candidate = root.join(filename);
    if let Ok(meta) = candidate.symlink_metadata() {
        if meta.file_type().is_symlink() {
            return Err(VortexError::UnsafePath(
                "refusing to follow a symbolic link".into(),
            ));
        }
        let resolved = candidate.canonicalize()?;
        if resolved.parent() != Some(root.as_path()) {
            return Err(VortexError::UnsafePath(
                "path escapes the download folder".into(),
            ));
        }
    }
    Ok(candidate)
}

/// Finds a filename in `root` that does not collide with an existing file.
pub fn unique_filename(root: &Path, filename: &str) -> Result<String> {
    unique_filename_excluding(root, filename, &[])
}

/// Like [`unique_filename`], also avoiding names reserved by other downloads.
pub fn unique_filename_excluding(
    root: &Path,
    filename: &str,
    reserved: &[String],
) -> Result<String> {
    let safe = sanitize_filename(filename);
    let taken = |name: &str| -> Result<bool> {
        Ok(reserved.iter().any(|r| r.eq_ignore_ascii_case(name))
            || resolve_in_dir(root, name)?.symlink_metadata().is_ok())
    };
    if !taken(&safe)? {
        return Ok(safe);
    }
    let (stem, ext) = match safe.rfind('.') {
        Some(i) if i > 0 => (&safe[..i], &safe[i..]),
        _ => (safe.as_str(), ""),
    };
    for n in 1..10_000 {
        let candidate = format!("{stem} ({n}){ext}");
        if resolve_in_dir(root, &candidate)?
            .symlink_metadata()
            .is_err()
        {
            return Ok(candidate);
        }
    }
    Err(VortexError::InvalidState(
        "no free filename available".into(),
    ))
}

/// Resolves an existing regular file inside `root`.
pub fn existing_file_in_dir(root: &Path, filename: &str) -> Result<PathBuf> {
    let path = resolve_in_dir(root, filename)?;
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => Ok(path),
        Ok(_) => Err(VortexError::UnsafePath("not a regular file".into())),
        Err(_) => Err(VortexError::NotFound("file".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_traversal() {
        let dir = tempfile::tempdir().unwrap();
        for bad in ["../x", "a/b", "..", "/etc/passwd", "a\\b", ""] {
            assert!(resolve_in_dir(dir.path(), bad).is_err(), "{bad}");
        }
        assert!(resolve_in_dir(dir.path(), "ok.zip").is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinks_and_system_dirs() {
        let dir = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink("/etc/passwd", dir.path().join("link")).unwrap();
        assert!(resolve_in_dir(dir.path(), "link").is_err());
        assert!(validate_download_dir(Path::new("/etc")).is_err());
        assert!(validate_download_dir(Path::new("/")).is_err());
        assert!(validate_download_dir(Path::new("relative")).is_err());
        assert!(validate_download_dir(dir.path()).is_ok());
    }

    #[test]
    fn deduplicates_names() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.zip"), b"x").unwrap();
        assert_eq!(unique_filename(dir.path(), "a.zip").unwrap(), "a (1).zip");
    }

    #[cfg(windows)]
    #[test]
    fn validated_windows_dir_has_no_verbatim_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let validated = validate_download_dir(dir.path()).unwrap();
        assert!(
            !validated.to_string_lossy().starts_with(r"\\?\"),
            "{}",
            validated.display()
        );
    }
}
