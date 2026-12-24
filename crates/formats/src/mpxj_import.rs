use crate::mspdi::{self, Review};
use anyhow::{Context, Result, ensure};
use jacaplan_core::Plan;
use std::{path::Path, process::Command};

/// Convert a private temporary copy with a separately installed MPXJ distribution.
pub fn review_file(path: &Path) -> Result<Review<Plan>> {
    Ok(review_session_file(path)?.into_plan())
}

pub fn review_session_file(path: &Path) -> Result<Review<jacaplan_core::Session>> {
    ensure!(
        path.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mpp")),
        "Choose an .mpp file."
    );
    let home = mpxj_home()?;
    let home = std::path::absolute(&home).context("Open the MPXJ distribution")?;
    let jar = home.join("mpxj.jar");
    ensure!(
        jar.is_file() && home.join("lib").is_dir(),
        "The MPXJ directory needs mpxj.jar and lib/."
    );
    let classpath = std::env::join_paths([jar, home.join("lib").join("*")])?;
    let temp = tempfile::tempdir()?;
    let input = temp.path().join("input.mpp");
    let output = temp.path().join("schedule.xml");
    std::fs::copy(path, &input).context("Copy the MPP input for read-only conversion")?;
    let mut java = background_command("java");
    java.arg("-cp")
        .arg(classpath)
        .arg("org.mpxj.sample.MpxjConvert")
        .arg(&input)
        .arg(&output);
    let result = java.output().context("Start Java for MPXJ conversion")?;
    ensure!(
        result.status.success() && output.is_file(),
        "MPXJ conversion failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    mspdi::review_session_file(&output).context("Review the converted schedule")
}

fn background_command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut command = Command::new(program);
        command.creation_flags(0x0800_0000);
        command
    }
    #[cfg(not(windows))]
    Command::new(program)
}

fn mpxj_home() -> Result<std::path::PathBuf> {
    if let Some(home) = std::env::var_os("JACAPLAN_MPXJ_HOME") {
        return Ok(home.into());
    }
    #[cfg(windows)]
    return install_mpxj();
    #[cfg(not(windows))]
    anyhow::bail!("Set JACAPLAN_MPXJ_HOME to the extracted MPXJ distribution.");
}

#[cfg(windows)]
fn install_mpxj() -> Result<std::path::PathBuf> {
    let local_data =
        std::env::var_os("LOCALAPPDATA").context("Find the local app data directory")?;
    let cache = Path::new(&local_data).join("JacaPlan").join("mpxj");
    let home = cache.join("16.12.0");
    let installed = || home.join("mpxj.jar").is_file() && home.join("lib").is_dir();
    if installed() {
        return Ok(home);
    }
    let java = background_command("java")
        .arg("-version")
        .output()
        .context("Install Java and make it available on PATH before importing MPP files")?;
    ensure!(
        java.status.success(),
        "Java could not start. Check your Java installation."
    );

    std::fs::create_dir_all(&cache).context("Create the MPXJ cache directory")?;
    let staging = tempfile::tempdir_in(&cache).context("Create an MPXJ setup directory")?;
    let powershell = Path::new(&std::env::var_os("SystemRoot").context("Find Windows PowerShell")?)
        .join("System32/WindowsPowerShell/v1.0/powershell.exe");
    let setup = background_command(powershell)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            include_str!("mpxj_setup.ps1"),
        ])
        .current_dir(staging.path())
        .output()
        .context("Start MPXJ setup")?;
    ensure!(
        setup.status.success(),
        "MPXJ setup failed: {}",
        String::from_utf8_lossy(&setup.stderr).trim()
    );
    if let Err(error) = std::fs::rename(staging.path().join("mpxj"), &home) {
        // Another instance may have published a complete install while we downloaded.
        if !installed() {
            return Err(error).with_context(|| format!("Install MPXJ at {}", home.display()));
        }
    }
    Ok(home)
}
