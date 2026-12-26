//! Verify update downloads with the key embedded in the running application.
mod native;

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

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum InstallKind {
    #[default]
    Executable,
    Debian,
    MacPackage,
}

#[derive(Clone)]
pub(super) struct Target {
    path: PathBuf,
    pub kind: InstallKind,
    key: [u8; 32],
    modified: SystemTime,
    size: u64,
}

fn installation(path: &Path, os: &str) -> Option<InstallKind> {
    if os == "linux" && path == Path::new("/usr/bin/jacaplan") {
        Some(InstallKind::Debian)
    } else if os == "macos"
        && path == Path::new("/Applications/JacaPlan.app/Contents/MacOS/jacaplan")
    {
        Some(InstallKind::MacPackage)
    } else if path == Path::new("/usr/bin/jacaplan")
        || path
            .ancestors()
            .any(|p| p.extension().is_some_and(|e| e == "app"))
    {
        None
    } else {
        Some(InstallKind::Executable)
    }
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
        if ["FLATPAK_ID", "SNAP", "APPIMAGE"]
            .iter()
            .any(|var| std::env::var_os(var).is_some())
        {
            return None;
        }
        let kind = installation(&path, std::env::consts::OS)?;
        if kind != InstallKind::Executable
            && !native::installed_version(kind)
                .is_some_and(|version| version == env!("CARGO_PKG_VERSION"))
        {
            return None;
        }
        Self::at(path, key, kind).ok()
    }

    pub(super) fn at(path: PathBuf, key: [u8; 32], kind: InstallKind) -> Result<Self> {
        let metadata = path.symlink_metadata()?;
        ensure!(metadata.is_file(), "Expected a regular application file.");
        Ok(Self {
            path,
            kind,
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
        ensure!(
            package.binary.name == release::filename(&package.version, self.kind),
            "The update does not match this installation."
        );
        let mut file = if self.kind == InstallKind::Executable {
            let parent = self.path.parent().context("No application directory.")?;
            NamedTempFile::new_in(parent).context("Cannot write to the application folder.")?
        } else {
            NamedTempFile::new().context("Could not create an update download file.")?
        };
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
        let digest: [u8; 32] = hash.finalize().into();
        let message = format!("{}\n{}\n", package.binary.name, STANDARD.encode(digest));
        UnparsedPublicKey::new(&ED25519, self.key)
            .verify(message.as_bytes(), signature)
            .map_err(|_| {
                anyhow::anyhow!(
                    "Signature verification failed. The installed app was left unchanged."
                )
            })?;
        #[cfg(unix)]
        if self.kind == InstallKind::Executable {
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
            version: package.version.clone(),
            digest,
            size: total,
        })
    }
}

pub(super) struct Staged {
    target: Target,
    file: TempPath,
    version: semver::Version,
    digest: [u8; 32],
    size: u64,
}

impl Staged {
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
        match self.target.kind {
            InstallKind::Executable => replace(self.file, target)
                .context("Could not replace JacaPlan. Check folder permissions and try again.")?,
            kind => native::install(kind, &self.file, &self.version, &self.digest, self.size)?,
        }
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
    fn official_package_paths_select_their_installer() {
        for (path, os, expected) in [
            ("/usr/bin/jacaplan", "linux", Some(InstallKind::Debian)),
            (
                "/Applications/JacaPlan.app/Contents/MacOS/jacaplan",
                "macos",
                Some(InstallKind::MacPackage),
            ),
            (
                "/Applications/Managed.app/Contents/MacOS/jacaplan",
                "macos",
                None,
            ),
            (
                "/home/user/bin/jacaplan",
                "linux",
                Some(InstallKind::Executable),
            ),
            (
                "Programs/JacaPlan/jacaplan.exe",
                "windows",
                Some(InstallKind::Executable),
            ),
        ] {
            assert_eq!(installation(Path::new(path), os), expected);
        }
    }

    fn fixture(dir: &Path) -> (Target, Package, Vec<u8>) {
        let filename = dir.join(if cfg!(windows) {
            "jacaplan.exe"
        } else {
            "jacaplan"
        });
        fs::write(&filename, b"original executable").unwrap();
        let key = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
        let target = Target::at(
            filename,
            key.public_key().as_ref().try_into().unwrap(),
            InstallKind::Executable,
        )
        .unwrap();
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
        let target = Target::at(
            path.clone(),
            key.public_key().as_ref().try_into().unwrap(),
            InstallKind::Executable,
        )
        .unwrap();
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

    #[cfg(windows)]
    #[test]
    fn windows_can_replace_a_running_executable() {
        use std::process::{Command, Stdio};

        const CHILD: &str = "JACAPLAN_UPDATE_LOCK_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            std::io::stdin().read_line(&mut String::new()).unwrap();
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        let (target, package, signature) = fixture(directory.path());
        fs::copy(std::env::current_exe().unwrap(), &target.path).unwrap();
        let target = Target::at(target.path, target.key, target.kind).unwrap();
        let staged = target
            .stage(&package, &signature, &b"new copy"[..], &AtomicU64::new(0))
            .unwrap();
        let mut running = Command::new(&target.path)
            .args([
                "--exact",
                "updates::install::tests::windows_can_replace_a_running_executable",
            ])
            .env(CHILD, "1")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let result = staged.install();
        let still_running = running.try_wait().unwrap().is_none();
        drop(running.stdin.take());
        assert!(running.wait().unwrap().success());
        assert!(still_running);
        assert_eq!(fs::read(result.unwrap()).unwrap(), b"new copy");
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
