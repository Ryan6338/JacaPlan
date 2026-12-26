//! Install a verified package through the operating system's package manager.
use super::InstallKind;
use anyhow::{Context, Result, bail, ensure};
use semver::Version;
use std::{fs::File, path::Path, process::Command};

const MAC_RECEIPT: &str = "com.jacaplan.JacaPlan";

pub(super) fn installed_version(kind: InstallKind) -> Option<String> {
    let output = match kind {
        InstallKind::Debian => Command::new("/usr/bin/dpkg-query")
            .args(["-W", "-f=${db:Status-Status} ${Version}", "jacaplan"])
            .output(),
        InstallKind::MacPackage => Command::new("/usr/sbin/pkgutil")
            .args(["--pkg-info", MAC_RECEIPT])
            .output(),
        InstallKind::Executable => return None,
    }
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = std::str::from_utf8(&output.stdout).ok()?;
    match kind {
        InstallKind::Debian => text.strip_prefix("installed ").map(str::to_owned),
        InstallKind::MacPackage => text
            .lines()
            .find_map(|line| line.strip_prefix("version: "))
            .map(str::to_owned),
        InstallKind::Executable => None,
    }
}

// Copy into a directory owned by the elevated process. Only this copy is
// installed, and its digest must match the signature-verified download.
const COPY_PACKAGE: &str = r#"
set -eu
umask 077
staging=$(/usr/bin/mktemp -d /tmp/jacaplan-update.XXXXXXXX)
trap '/bin/rm -rf "$staging"' EXIT
package="$staging/jacaplan.$1"
if [ "$1" = deb ]; then
    /usr/bin/head -c "$3" > "$package"
    checksum=$(/usr/bin/sha256sum "$package")
else
    test -f "$5" && test ! -L "$5" || exit 1
    /usr/bin/head -c "$3" < "$5" > "$package"
    checksum=$(/usr/bin/shasum -a 256 "$package")
fi
if [ "${checksum%% *}" != "$2" ]; then
    printf '%s\n' 'The package changed before installation.' >&2
    exit 1
fi
"#;

const INSTALL_DEBIAN: &str = r#"
if [ "$(/usr/bin/dpkg-query -W -f='${db:Status-Status} ${Version}' jacaplan)" != "installed $4" ]; then
    printf '%s\n' 'The installed version changed. Reopen JacaPlan before updating.' >&2
    exit 1
fi
# Let the package manager's unprivileged download worker read the verified file.
/bin/chmod 0755 "$staging"
/bin/chmod 0644 "$package"
DEBIAN_FRONTEND=noninteractive /usr/bin/apt-get -y --no-remove --only-upgrade install "$package"
"#;

const INSTALL_MAC: &str = r#"
if ! /usr/sbin/pkgutil --pkg-info com.jacaplan.JacaPlan | /usr/bin/grep -Fqx "version: $4"; then
    printf '%s\n' 'The installed version changed. Reopen JacaPlan before updating.' >&2
    exit 1
fi
/usr/sbin/installer -pkg "$package" -target /
"#;

const AUTHORIZE_MAC: &str = r#"
on run argv
    set installerCommand to "/bin/sh -c " & quoted form of (item 1 of argv) & " jacaplan-update pkg " & quoted form of (item 2 of argv) & " " & quoted form of (item 3 of argv) & " " & quoted form of (item 4 of argv) & " " & quoted form of (item 5 of argv)
    do shell script installerCommand with administrator privileges
end run
"#;

fn sha256_hex(digest: &[u8; 32]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(super) fn install(
    kind: InstallKind,
    file: &Path,
    version: &Version,
    digest: &[u8; 32],
    size: u64,
) -> Result<()> {
    let digest = sha256_hex(digest);
    let size = size.to_string();
    let current = env!("CARGO_PKG_VERSION");
    let output = match kind {
        InstallKind::Debian => Command::new("/usr/bin/pkexec")
            .args(["--disable-internal-agent", "/bin/sh", "-c"])
            .arg(format!("{COPY_PACKAGE}{INSTALL_DEBIAN}"))
            .args(["jacaplan-update", "deb", &digest, &size, current])
            .stdin(File::open(file)?)
            .output()
            .context("Could not start the system authorization prompt. Install pkexec to enable Debian updates.")?,
        InstallKind::MacPackage => Command::new("/usr/bin/osascript")
            .args(["-e", AUTHORIZE_MAC, "--"])
            .arg(format!("{COPY_PACKAGE}{INSTALL_MAC}"))
            .args([&digest, &size, current])
            .arg(file)
            .output()
            .context("Could not start the macOS installer.")?,
        InstallKind::Executable => bail!("This installation does not use a system package."),
    };
    let details = String::from_utf8_lossy(&output.stderr);
    if (kind == InstallKind::Debian && output.status.code() == Some(126))
        || (kind == InstallKind::MacPackage && details.trim_end().ends_with("(-128)"))
    {
        bail!("Installation was cancelled. Choose Install Update to try again.");
    }
    let detail = details
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("See your system package manager for details.");
    ensure!(
        output.status.success(),
        "Could not install the update. {}",
        detail.chars().take(400).collect::<String>()
    );
    ensure!(
        installed_version(kind).is_some_and(|installed| installed == version.to_string()),
        "The installer did not report the expected JacaPlan version."
    );
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::io::{Seek, Write};

    #[test]
    fn elevated_installer_only_receives_the_verified_copy() {
        let original = b"signed package bytes";
        let digest = sha256_hex(&Sha256::digest(original).into());
        for (bytes, expected) in [
            (original.as_slice(), true),
            (b"changed package", false),
            (b"short", false),
        ] {
            let mut input = tempfile::tempfile().unwrap();
            input.write_all(bytes).unwrap();
            input.rewind().unwrap();
            let output = Command::new("/bin/sh")
                .arg("-c")
                .arg(format!("{COPY_PACKAGE}\n/bin/cat \"$package\""))
                .args(["verify-update", "deb", &digest, &original.len().to_string()])
                .stdin(input)
                .output()
                .unwrap();
            assert_eq!(output.status.success(), expected);
            assert_eq!(
                output.stdout,
                if expected { original.as_slice() } else { b"" }
            );
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn the_macos_authorization_script_compiles() {
    let directory = tempfile::tempdir().unwrap();
    let output = Command::new("/usr/bin/osacompile")
        .arg("-o")
        .arg(directory.path().join("install.scpt"))
        .args(["-e", AUTHORIZE_MAC])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
