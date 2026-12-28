//! Commit a whole document with a single rename. The caller owns format checks,
//! optimistic revision checks and any locks shared with other writers.
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
};

pub(crate) fn document(path: &Path, bytes: &[u8]) -> io::Result<()> {
    replace(path, false, |output| output.write_all(bytes))
}

/// Write local application state. New Unix settings files are owner-only.
/// Existing files keep their permissions, including on shared project drives.
pub fn private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    replace(path, true, |output| output.write_all(bytes))
}

// Resolve just the leaf before selecting the staging directory. A relative
// symlink is relative to its containing folder, even if its target is new.
fn destination(path: &Path) -> io::Result<(PathBuf, Option<Metadata>)> {
    let mut target = path.to_owned();
    for _ in 0..40 {
        match target.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok((target, None)),
            Err(e) => return Err(e),
            Ok(m) if m.is_symlink() => {
                let next = target.read_link()?;
                target.pop();
                target.push(next);
            }
            Ok(m) if m.is_file() => return Ok((target, Some(m))),
            Ok(_) => {
                return Err(io::Error::new(
                    ErrorKind::InvalidInput,
                    "Expected a regular file",
                ));
            }
        }
    }
    Err(io::Error::new(
        ErrorKind::InvalidInput,
        "Too many links in save path",
    ))
}

// Canonicalise the parent even for a new leaf. Lock names and lock ordering
// must refer to the same path that will be published, including dangling links.
pub(crate) fn save_destination(path: &Path) -> io::Result<PathBuf> {
    let (target, previous) = destination(path)?;
    if previous.is_some() {
        return target.canonicalize();
    }
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    Ok(parent.canonicalize()?.join(
        target
            .file_name()
            .ok_or_else(|| io::Error::other("Missing file name"))?,
    ))
}

// Never follow a new leaf symlink after the caller has locked the target.
pub(crate) fn locked_document(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let previous = match path.symlink_metadata() {
        Ok(m) if m.is_file() => Some(m),
        Ok(_) => return Err(io::Error::other("The save destination changed.")),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    stage(path, previous, false, |file| file.write_all(bytes))
}

fn replace(
    path: &Path,
    private: bool,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    let (path, previous) = destination(path)?;
    stage(&path, previous, private, write)
}

fn stage(
    path: &Path,
    previous: Option<Metadata>,
    private: bool,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    if private || previous.is_some() {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    #[cfg(not(unix))]
    let _ = private;
    #[cfg(windows)]
    if let Some(m) = &previous {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        // Windows requires the replacement to match hidden/system attributes.
        const HIDDEN_AND_SYSTEM: u32 = 0x02 | 0x04;
        options.attributes(m.file_attributes() & HIDDEN_AND_SYSTEM);
    }
    let temp = tempfile::Builder::new()
        .prefix(".jacaplan-")
        .suffix(".tmp")
        .make_in(parent, |name| options.open(name))?;
    let (mut output, mut staged) = temp.into_parts();
    write(&mut output)?;
    if let Some(m) = previous {
        preserve(path, &output, &m)?;
    }
    sync_contents(&output)?;
    #[cfg(not(target_arch = "wasm32"))]
    drop(output);
    publish(&staged, path)?;
    staged.disable_cleanup(true);
    #[cfg(unix)]
    sync_directory(parent)?;
    Ok(())
}

fn publish(source: &Path, target: &Path) -> io::Result<()> {
    #[cfg(windows)]
    // A scanner can briefly deny delete sharing on either file. Never fall
    // back to truncation, even on network drives that refuse replacement.
    for delay in [10, 20, 40, 80, 160, 320] {
        match fs::rename(source, target) {
            Err(e) if matches!(e.raw_os_error(), Some(5 | 32 | 33)) => {
                std::thread::sleep(std::time::Duration::from_millis(delay));
            }
            result => return result,
        }
    }
    fs::rename(source, target)
}

fn sync_contents(file: &File) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    if let Err(error) = file.sync_all() {
        use rustix::io::Errno;
        if error.kind() == ErrorKind::Unsupported
            || error.raw_os_error() == Some(Errno::NOTTY.raw_os_error())
        {
            return Ok(rustix::fs::fsync(file)?);
        }
        return Err(error);
    }
    #[cfg(not(target_os = "macos"))]
    file.sync_all()?;
    Ok(())
}

#[cfg(unix)]
fn sync_directory(directory: &Path) -> io::Result<()> {
    let dir = match File::open(directory) {
        Err(e) if e.kind() == ErrorKind::PermissionDenied => return Ok(()),
        other => other,
    };
    match dir.and_then(|d| sync_contents(&d)) {
        Err(e) if matches!(e.kind(), ErrorKind::InvalidInput | ErrorKind::Unsupported) => Ok(()),
        Err(e) => Err(io::Error::new(
            e.kind(),
            format!(
                "The file was saved, but the folder could not be synced. Changes may be lost after a power failure. {e}"
            ),
        )),
        Ok(()) => Ok(()),
    }
}

#[cfg_attr(not(any(unix, windows)), allow(unused_variables))]
fn preserve(_path: &Path, output: &File, original: &Metadata) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    use std::os::macos::fs::FileTimesExt;
    #[cfg(windows)]
    use std::os::windows::fs::FileTimesExt;
    #[cfg(any(windows, target_os = "macos"))]
    if let Ok(created) = original.created() {
        output.set_times(fs::FileTimes::new().set_created(created))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = original.permissions().mode() & 0o777;
        if output.metadata()?.permissions().mode() & 0o777 != mode {
            output.set_permissions(fs::Permissions::from_mode(mode))?;
        }
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    attributes::copy(_path, output)?;
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod attributes {
    use super::*;
    use rustix::fs::{self as attr, XattrFlags};
    use rustix::io::Errno;
    use std::ffi::OsStr;
    #[cfg(target_os = "macos")]
    use std::os::unix::ffi::OsStrExt;

    fn bounded(size: usize) -> io::Result<Vec<u8>> {
        if size > 64 * 1024 * 1024 {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "File metadata exceeds 64 MiB",
            ));
        }
        Ok(vec![0; size])
    }

    fn transfer(path: &Path, output: &File, name: &OsStr, size: usize) -> io::Result<()> {
        let mut data = bounded(size)?;
        if attr::getxattr(path, name, data.as_mut_slice())? != size {
            return Err(io::Error::other("File metadata changed while saving"));
        }
        attr::fsetxattr(output, name, &data, XattrFlags::empty())?;
        Ok(())
    }

    #[cfg(target_os = "linux")]
    pub(super) fn copy(path: &Path, output: &File) -> io::Result<()> {
        // Avoid inheriting a more permissive ACL from the staging folder.
        let acl = OsStr::new("system.posix_acl_access");
        match attr::getxattr_query(path, acl) {
            Ok(size) => transfer(path, output, acl, size),
            Err(Errno::NODATA) => match attr::fremovexattr(output, acl) {
                Ok(()) | Err(Errno::NODATA | Errno::NOTSUP) => Ok(()),
                Err(e) => Err(e.into()),
            },
            Err(Errno::NOTSUP) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    #[cfg(target_os = "macos")]
    pub(super) fn copy(path: &Path, output: &File) -> io::Result<()> {
        let size = match attr::listxattr_query(path) {
            Ok(size) => size,
            Err(Errno::NOTSUP) => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        let mut names = bounded(size)?;
        if attr::listxattr(path, names.as_mut_slice())? != size {
            return Err(io::Error::other("File attributes changed while saving"));
        }
        for bytes in names.split(|b| *b == 0).filter(|s| !s.is_empty()) {
            let name = OsStr::from_bytes(bytes);
            transfer(path, output, name, attr::getxattr_query(path, name)?)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_write_keeps_previous_revision_and_cleans_up() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("schedule.jplan");
        document(&file, b"original").unwrap();
        let result = replace(&file, false, |temp| {
            temp.write_all(b"incomplete")?;
            assert_eq!(fs::read(&file)?, b"original");
            Err(io::Error::other("interrupted"))
        });
        assert!(result.is_err());
        assert_eq!(fs::read(&file).unwrap(), b"original");
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
        document(&file, b"updated").unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"updated");
        assert!(document(dir.path(), b"invalid").is_err());
    }

    #[test]
    fn interrupted_shared_export_preserves_old_bytes_and_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("shared.json");
        crate::save_shared_export(&file, b"{}").unwrap();
        let permissions = file.metadata().unwrap().permissions();
        let result = replace(&file, true, |temp| {
            temp.write_all(b"{")?;
            Err(io::Error::other("interrupted download write"))
        });
        assert!(result.is_err());
        assert_eq!(fs::read(&file).unwrap(), b"{}");
        assert_eq!(file.metadata().unwrap().permissions(), permissions);
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
        crate::save_shared_export(&file, br#"{"saved":true}"#).unwrap();
        assert_eq!(fs::read(&file).unwrap(), br#"{"saved":true}"#);
        assert_eq!(file.metadata().unwrap().permissions(), permissions);
    }

    #[cfg(windows)]
    #[test]
    fn busy_destination_is_never_truncated_and_retry_keeps_creation_time() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("busy");
        document(&file, b"old").unwrap();
        let created = file.metadata().unwrap().created().unwrap();
        let lock = OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&file)
            .unwrap();
        assert!(document(&file, b"blocked").is_err());
        assert_eq!(fs::read(&file).unwrap(), b"old");
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(45));
            drop(lock);
        });
        document(&file, b"second").unwrap();
        release.join().unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"second");
        assert_eq!(file.metadata().unwrap().created().unwrap(), created);
    }

    #[cfg(unix)]
    #[test]
    fn settings_are_private_and_links_preserve_target_mode() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("prefs");
        let link = dir.path().join("alias");
        private(&file, b"old").unwrap();
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o077, 0);
        fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
        symlink("prefs", &link).unwrap();
        private(&link, b"new").unwrap();
        assert!(link.is_symlink());
        assert_eq!(fs::read(&file).unwrap(), b"new");
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o640);
    }
}
