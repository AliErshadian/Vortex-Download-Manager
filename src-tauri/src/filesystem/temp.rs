use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

use crate::filesystem::paths::resolve_in_dir;
use crate::utils::{Result, VortexError};

pub const TEMP_SUFFIX: &str = ".vortex-part";

/// Temporary files live beside their destination so finalising is an atomic
/// rename on the same filesystem.
pub fn temp_path(root: &Path, download_id: &str) -> Result<PathBuf> {
    if download_id.is_empty()
        || !download_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return Err(VortexError::UnsafePath("invalid download id".into()));
    }
    resolve_in_dir(root, &format!(".{download_id}{TEMP_SUFFIX}"))
}

/// Creates a new temporary file, failing if one already exists.
pub fn create_temp_file(root: &Path, download_id: &str) -> Result<(PathBuf, File)> {
    let path = temp_path(root, download_id)?;
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(&path)?;
    Ok((path, file))
}

/// Opens an existing temporary file for appending, if one is present.
pub fn open_temp_file(root: &Path, download_id: &str) -> Result<Option<(PathBuf, File)>> {
    let path = temp_path(root, download_id)?;
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => {
            return Err(VortexError::UnsafePath(
                "temporary path is not a file".into(),
            ));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let file = OpenOptions::new().read(true).write(true).open(&path)?;
    Ok(Some((path, file)))
}

/// Removes a download's temporary file if present.
pub fn remove_temp_file(root: &Path, download_id: &str) -> Result<bool> {
    let path = temp_path(root, download_id)?;
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// Moves a finished temporary file to its destination without overwriting.
pub fn finalize_temp_file(root: &Path, download_id: &str, filename: &str) -> Result<PathBuf> {
    finalize_from(root, root, download_id, filename)
}

/// Like [`finalize_temp_file`] for a temporary file kept in another folder.
/// Across filesystems the data is first copied next to the destination so the
/// final step is still an atomic rename.
pub fn finalize_from(
    temp_root: &Path,
    root: &Path,
    download_id: &str,
    filename: &str,
) -> Result<PathBuf> {
    let source = temp_path(temp_root, download_id)?;
    let target = resolve_in_dir(root, filename)?;
    if target.symlink_metadata().is_ok() {
        return Err(VortexError::InvalidState(
            "destination already exists".into(),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&source, std::fs::Permissions::from_mode(0o644))?;
    }
    match std::fs::rename(&source, &target) {
        Ok(()) => Ok(target),
        Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => {
            let (staging, mut out) = create_temp_file(root, download_id)?;
            let copied = (|| -> std::io::Result<()> {
                std::io::copy(&mut File::open(&source)?, &mut out)?;
                out.sync_all()?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    out.set_permissions(std::fs::Permissions::from_mode(0o644))?;
                }
                drop(out);
                std::fs::rename(&staging, &target)
            })();
            if let Err(err) = copied {
                let _ = std::fs::remove_file(&staging);
                return Err(err.into());
            }
            std::fs::remove_file(&source)?;
            Ok(target)
        }
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_file_lifecycle() {
        let dir = tempfile::tempdir().unwrap();
        let (path, file) = create_temp_file(dir.path(), "abc-1").unwrap();
        drop(file);
        assert!(path.exists());
        assert!(create_temp_file(dir.path(), "abc-1").is_err());
        let done = finalize_temp_file(dir.path(), "abc-1", "a.bin").unwrap();
        assert!(done.exists() && !path.exists());
        assert!(!remove_temp_file(dir.path(), "abc-1").unwrap());
        assert!(temp_path(dir.path(), "../x").is_err());
    }
}
