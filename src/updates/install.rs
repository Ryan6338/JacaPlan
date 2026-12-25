//! Stage a portable executable beside the running copy. Trust the key built into
//! this copy, never a key or a checksum supplied by the update server.
use super::release::{self, Package};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::signature::{ED25519, UnparsedPublicKey};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::SystemTime,
};
use tempfile::{NamedTempFile, TempPath};

#[derive(Clone)]
pub(super) struct Target {
    path: PathBuf,
    key: [u8; 32],
    modified: SystemTime,
    size: u64,
}

// A portable update must never overwrite a package-owned executable or break
// the signature of an application bundle. Check the path even when run as root.
fn managed_path(path: &Path) -> bool {
    path == Path::new("/usr/bin/jacaplan")
        || path
            .ancestors()
            .any(|p| p.extension().is_some_and(|e| e == "app"))
}

impl Target {
    pub(super) fn current() -> Option<Self> {
        if cfg!(debug_assertions) || std::env::var_os("JACAPLAN_MANAGED").is_some() {
            return None;
        }
        let key = STANDARD
            .decode(option_env!("JACAPLAN_UPDATE_KEY")?)
            .ok()?
            .try_into()
            .ok()?;
        let path = std::env::current_exe().ok()?;
        if managed_path(&path)
            || ["FLATPAK_ID", "SNAP", "APPIMAGE"]
                .iter()
                .any(|var| std::env::var_os(var).is_some())
        {
            return None;
        }
        Self::at(path, key).ok()
    }

    fn at(path: PathBuf, key: [u8; 32]) -> Result<Self> {
        let metadata = path.symlink_metadata()?;
        ensure!(metadata.is_file(), "Expected a regular application file.");
        Ok(Self {
            path,
            key,
            modified: metadata.modified()?,
            size: metadata.len(),
        })
    }

    pub(super) fn prepare(&self, package: &Package, progress: &AtomicU64) -> Result<Staged> {
        let mut signature = Vec::new();
        release::download(&package.signature)?
            .take(65)
            .read_to_end(&mut signature)?;
        ensure!(signature.len() == 64, "Invalid release signature.");
        let data = release::download(&package.binary)?;
        self.stage(package, &signature, data, progress)
    }

    fn stage(
        &self,
        package: &Package,
        signature: &[u8],
        mut data: impl Read,
        progress: &AtomicU64,
    ) -> Result<Staged> {
        let parent = self.path.parent().context("No application directory.")?;
        let mut file = NamedTempFile::new_in(parent)
            .context("Cannot write to the application folder. Download the release manually.")?;
        let mut hash = Sha256::new();
        let mut total = 0;
        let mut buf = [0; 64 * 1024];
        loop {
            let n = data
                .read(&mut buf)
                .context("The update download was interrupted.")?;
            if n == 0 {
                break;
            }
            total += n as u64;
            ensure!(
                total <= package.binary.size,
                "Update exceeds its declared size."
            );
            hash.update(&buf[..n]);
            file.write_all(&buf[..n])
                .context("Could not save the download.")?;
            progress.store(total, Ordering::Relaxed);
        }
        ensure!(
            total == package.binary.size,
            "The update download was incomplete."
        );
        let message = format!(
            "{}\n{}\n",
            package.binary.name,
            STANDARD.encode(hash.finalize())
        );
        UnparsedPublicKey::new(&ED25519, self.key)
            .verify(message.as_bytes(), signature)
            .map_err(|_| {
                anyhow::anyhow!(
                    "Signature verification failed. The installed app was left unchanged."
                )
            })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // Never propagate special permission bits or add write access.
            let mode = self.path.metadata()?.permissions().mode() & 0o777;
            file.as_file()
                .set_permissions(fs::Permissions::from_mode(mode))?;
        }
        file.as_file().sync_all()?;
        Ok(Staged {
            target: self.clone(),
            file: file.into_temp_path(),
        })
    }
}

pub(super) struct Staged {
    target: Target,
    file: TempPath,
}

impl Staged {
    // Commit on the UI thread after the transfer, so closing the app normally
    // cannot interrupt a Windows rename. Keep network and hashing off this thread.
    pub(super) fn install(self) -> Result<PathBuf> {
        let target = &self.target.path;
        let installed = File::open(target)?;
        installed
            .try_lock()
            .context("Another window is updating JacaPlan.")?;
        let info = target.symlink_metadata()?;
        ensure!(
            info.is_file()
                && info.modified()? == self.target.modified
                && info.len() == self.target.size,
            "This installation changed while JacaPlan was running. Reopen it before updating."
        );
        replace(self.file, target)
            .context("Could not replace JacaPlan. Check folder permissions and try again.")?;
        Ok(self.target.path)
    }
}

#[cfg(not(windows))]
fn replace(file: TempPath, target: &Path) -> Result<()> {
    file.persist(target)?;
    Ok(())
}

#[cfg(windows)]
fn replace(file: TempPath, target: &Path) -> Result<()> {
    // Windows permits renaming a running program but cannot overwrite it.
    // Keep one previous executable beside this portable installation.
    let backup = target.with_extension("exe.jacaplan-previous");
    fs::rename(target, &backup)?;
    if let Err(error) = file.persist_noclobber(target) {
        fs::rename(&backup, target).with_context(|| {
            format!(
                "Restore the previous application from {}.",
                backup.display()
            )
        })?;
        return Err(error.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    #[test]
    fn packaged_paths_are_excluded_from_portable_updates() {
        assert!(managed_path(Path::new("/usr/bin/jacaplan")));
        assert!(managed_path(Path::new(
            "/Applications/JacaPlan.app/Contents/MacOS/jacaplan"
        )));
        assert!(!managed_path(Path::new("/home/user/bin/jacaplan")));
        assert!(!managed_path(Path::new("Programs/JacaPlan/jacaplan.exe")));
    }

    fn fixture(dir: &Path) -> (Target, Package, Vec<u8>) {
        let filename = dir.join(if cfg!(windows) {
            "jacaplan.exe"
        } else {
            "jacaplan"
        });
        fs::write(&filename, b"original executable").unwrap();
        let key = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
        let target = Target::at(filename, key.public_key().as_ref().try_into().unwrap()).unwrap();
        let package = release::example().package.unwrap();
        let message = format!(
            "{}\n{}\n",
            package.binary.name,
            STANDARD.encode(Sha256::digest(b"new copy"))
        );
        let signature = key.sign(message.as_bytes()).as_ref().to_vec();
        (target, package, signature)
    }

    #[test]
    fn signed_download_replaces_only_the_requested_file_and_retains_execute_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let (target, package, signature) = fixture(dir.path());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&target.path, fs::Permissions::from_mode(0o750)).unwrap();
        }
        let progress = AtomicU64::new(0);
        let staged = target
            .stage(&package, &signature, &b"new copy"[..], &progress)
            .unwrap();
        assert_eq!(progress.load(Ordering::Relaxed), 8);
        assert_eq!(fs::read(&target.path).unwrap(), b"original executable");
        let path = staged.install().unwrap();
        assert_eq!(path, target.path);
        assert_eq!(fs::read(&path).unwrap(), b"new copy");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o750);
        }
        #[cfg(windows)]
        assert_eq!(
            fs::read(path.with_extension("exe.jacaplan-previous")).unwrap(),
            b"original executable"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn replacing_a_running_portable_app_does_not_end_its_session() {
        use std::process::{Command, Stdio};

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sh");
        fs::copy("/bin/sh", &path).unwrap();
        let mut running = Command::new(&path)
            .args(["-c", r#"read -r line && printf %s "$line""#])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let key = Ed25519KeyPair::from_seed_unchecked(&[8; 32]).unwrap();
        let target =
            Target::at(path.clone(), key.public_key().as_ref().try_into().unwrap()).unwrap();
        let mut package = release::example().package.unwrap();
        let bytes = b"#!/bin/sh\nprintf updated\n";
        package.binary.size = bytes.len() as u64;
        let message = format!(
            "{}\n{}\n",
            package.binary.name,
            STANDARD.encode(Sha256::digest(bytes))
        );
        let signature = key.sign(message.as_bytes());
        target
            .stage(
                &package,
                signature.as_ref(),
                bytes.as_slice(),
                &AtomicU64::new(0),
            )
            .unwrap()
            .install()
            .unwrap();
        assert!(running.try_wait().unwrap().is_none());
        running
            .stdin
            .take()
            .unwrap()
            .write_all(b"still running\n")
            .unwrap();
        assert_eq!(running.wait_with_output().unwrap().stdout, b"still running");
        assert_eq!(Command::new(path).output().unwrap().stdout, b"updated");
    }

    #[test]
    fn corrupt_truncated_oversized_and_relabelled_packages_leave_no_partial_file() {
        let dir = tempfile::tempdir().unwrap();
        let (target, mut package, signature) = fixture(dir.path());
        let progress = AtomicU64::new(0);
        for data in [b"bad copy".as_slice(), b"new", b"new copy extra"] {
            assert!(target.stage(&package, &signature, data, &progress).is_err());
        }
        assert!(
            target
                .stage(&package, &[0; 64], &b"new copy"[..], &progress)
                .is_err()
        );
        package.binary.name = "jacaplan-3.0.0-linux-x86_64".to_owned();
        assert!(
            target
                .stage(&package, &signature, &b"new copy"[..], &progress)
                .is_err()
        );
        assert_eq!(fs::read(&target.path).unwrap(), b"original executable");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_second_updater_cannot_overwrite_a_changed_installation() {
        let dir = tempfile::tempdir().unwrap();
        let (target, package, signature) = fixture(dir.path());
        let staged = target
            .stage(&package, &signature, &b"new copy"[..], &AtomicU64::new(0))
            .unwrap();
        fs::write(&target.path, b"more recent version installed").unwrap();
        assert!(staged.install().is_err());
        assert_eq!(
            fs::read(&target.path).unwrap(),
            b"more recent version installed"
        );
    }
}
