pub mod atomic;
pub mod gantt_text;
pub mod html;
pub mod master;
pub mod mpxj_import;
pub mod mspdi;
pub mod plan_diff;
pub mod report_layout;
pub mod reports;
pub mod spreadsheet;
pub mod spreadsheet_map;
pub mod template;
pub mod timesheet;
pub mod usage_workbook;
mod workbook;

use anyhow::{Context, Result, ensure};
use jacaplan_core::{Plan, Schedule, Session};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fmt::Write as _,
    fs::{File, OpenOptions, TryLockError},
    io::{self, Read},
    path::{Path, PathBuf},
};

pub const NATIVE_VERSION: u32 = 1;
const RECOVERY_VERSION: u32 = 1;
pub const NATIVE_EXTENSION: &str = "jplan";
const FILE_LIMIT_MIB: u64 = 64;
pub const FILE_LIMIT: u64 = FILE_LIMIT_MIB * 1024 * 1024;

#[derive(Serialize)]
struct NativeFile<'a> {
    version: u32,
    plan: &'a Plan,
}

#[derive(Deserialize)]
struct NativeInput {
    version: u32,
    plan: serde_json::Value,
}

pub fn parse_native(bytes: &[u8]) -> Result<Plan> {
    let plan = decode_native(bytes)?;
    Schedule::calculate(&plan)?;
    Ok(plan)
}

/// Open an editable session with the schedule calculated during native-file validation.
pub fn parse_native_session(bytes: &[u8]) -> Result<Session> {
    Ok(Session::new(decode_native(bytes)?)?)
}

fn decode_native(bytes: &[u8]) -> Result<Plan> {
    let input: NativeInput = serde_json::from_slice(bytes).context("Invalid JacaPlan file")?;
    ensure!(
        input.version == NATIVE_VERSION,
        "JacaPlan file version {} is unsupported. This build opens only version {NATIVE_VERSION}.",
        input.version
    );
    serde_json::from_value(input.plan).context("Invalid plan data")
}

fn read_native<T>(path: &Path, parse: impl FnOnce(&[u8]) -> Result<T>) -> Result<T> {
    ensure!(
        is_native_path(path),
        "Choose a .{NATIVE_EXTENSION} project file."
    );
    parse(&read_file(path)?).with_context(|| format!("Opening {}", path.display()))
}

pub fn open_native(path: &Path) -> Result<Plan> {
    read_native(path, parse_native)
}

pub fn open_native_session(path: &Path) -> Result<Session> {
    read_native(path, parse_native_session)
}

pub fn open_native_snapshot(path: &Path) -> Result<(Plan, String)> {
    read_native(path, |bytes| Ok((parse_native(bytes)?, revision(bytes))))
}

pub fn open_native_session_snapshot(path: &Path) -> Result<(Session, String)> {
    read_native(path, |bytes| {
        Ok((parse_native_session(bytes)?, revision(bytes)))
    })
}

pub fn is_native_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case(NATIVE_EXTENSION))
}

#[derive(Debug, thiserror::Error)]
pub enum NativeSaveConflict {
    #[error("The project changed on disk. Reopen it or save your edits to a different file.")]
    Changed,
    #[error("The project is being saved by another process. Try again.")]
    Busy,
}

pub fn save_native(path: &Path, plan: &Plan) -> Result<()> {
    save_native_versioned(path, plan, None).map(|_| ())
}

pub fn save_native_versioned(path: &Path, plan: &Plan, expected: Option<&str>) -> Result<String> {
    check_native_destination(path)?;
    write_versioned(path, &encode_native(plan)?, expected)
}

// The destination is the resolved publication target. Compare paths even
// when the opened file has been deleted, then check for existing hard links.
fn same_destination(source: &Path, destination: &Path) -> io::Result<bool> {
    let source = match atomic::save_destination(source) {
        Ok(path) => path,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    if source == destination {
        return Ok(true);
    }
    match same_file::is_same_file(&source, destination) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        result => result,
    }
}

/// Reject an export that would replace its input, including through a link.
pub fn check_export(source: &Path, destination: &Path) -> Result<()> {
    check_export_target(source, &atomic::save_destination(destination)?)
}

fn check_export_target(source: &Path, destination: &Path) -> Result<()> {
    ensure!(
        !same_destination(source, destination)?,
        "Choose an output path different from the project file"
    );
    Ok(())
}

fn check_native_destination(path: &Path) -> Result<()> {
    ensure!(
        is_native_path(path),
        "Save JacaPlan projects with the .{NATIVE_EXTENSION} extension."
    );
    Ok(())
}

/// A serialized, validated session revision. File previews can retain these
/// bytes without keeping an entire schedule alive or validating again at commit.
pub struct NativeSnapshot(Vec<u8>);

impl NativeSnapshot {
    pub fn from_session(session: &Session) -> Result<Self> {
        Ok(Self(encode_validated(session.plan())?))
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn save(&self, path: &Path, expected: Option<&str>) -> Result<String> {
        check_native_destination(path)?;
        write_versioned(path, self.bytes(), expected)
    }

    /// Save an open document or a copy. Only the original file is bound to
    /// the revision we opened. Decide against the exact target we publish.
    pub fn save_from(&self, path: &Path, opened: Option<(&Path, &str)>) -> Result<String> {
        check_native_destination(path)?;
        write_versioned_from(path, self.bytes(), opened)
    }
}

pub fn encode_native(plan: &Plan) -> Result<Vec<u8>> {
    Schedule::calculate(plan)?;
    encode_validated(plan)
}

fn encode_validated(plan: &Plan) -> Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec_pretty(&NativeFile {
        version: NATIVE_VERSION,
        plan,
    })?;
    bytes.push(b'\n');

    Ok(bytes)
}

fn write_versioned(path: &Path, bytes: &[u8], expected: Option<&str>) -> Result<String> {
    write_versioned_from(path, bytes, expected.map(|revision| (path, revision)))
}

fn write_versioned_from(
    path: &Path,
    bytes: &[u8],
    opened: Option<(&Path, &str)>,
) -> Result<String> {
    let destination = atomic::save_destination(path)?;
    let _lock = lock_save(&destination)?;
    if let Some((source, revision)) = opened
        && (source == path || same_destination(source, &destination)?)
    {
        check_revision(&destination, Some(revision))?;
    }
    write_locked(&destination, bytes)?;
    Ok(revision(bytes))
}

fn lock_save(path: &Path) -> Result<File> {
    let mut lock_name = OsString::from(".");
    lock_name.push(
        path.file_name()
            .context("A project file name is required")?,
    );
    lock_name.push(".jacaplan.lock");
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_file_name(lock_name))
        .with_context(|| format!("Opening the save lock for {}", path.display()))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Err(NativeSaveConflict::Busy.into()),
        Err(error) => return Err(error).context("Locking the project for save"),
    }
    Ok(lock)
}

fn check_revision(path: &Path, expected: Option<&str>) -> Result<()> {
    if let Some(expected) = expected {
        let current = match read_file(path) {
            Ok(bytes) => revision(&bytes),
            Err(error)
                if error
                    .downcast_ref::<io::Error>()
                    .is_some_and(|error| error.kind() == io::ErrorKind::NotFound) =>
            {
                return Err(NativeSaveConflict::Changed.into());
            }
            Err(error) => return Err(error),
        };
        if current != expected {
            return Err(NativeSaveConflict::Changed.into());
        }
    }
    Ok(())
}

fn revision(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        write!(hex, "{byte:02x}").expect("writing to a String cannot fail");
    }
    hex
}

#[derive(Deserialize)]
pub struct RecoveryCopy {
    #[serde(default)]
    pub workflow_drafts: Option<serde_json::Value>,
    version: u32,
    pub plan: Plan,
    pub source: Option<PathBuf>,
}

pub fn open_recovery(path: &Path) -> Result<RecoveryCopy> {
    let copy: RecoveryCopy =
        serde_json::from_slice(&read_file(path)?).context("Invalid JacaPlan recovery copy")?;
    ensure!(
        copy.version == RECOVERY_VERSION,
        "Unsupported recovery version {}",
        copy.version
    );
    Schedule::calculate(&copy.plan)?;
    Ok(copy)
}

/// Checkpoint the already validated plan from the active session.
pub fn save_recovery(path: &Path, plan: &Plan, source: Option<&Path>) -> Result<()> {
    save_recovery_with_drafts(path, plan, source, None)
}

/// Checkpoint the local plan and its proposed desktop edits in one atomic write.
pub fn save_recovery_with_drafts(
    path: &Path,
    plan: &Plan,
    source: Option<&Path>,
    workflow_drafts: Option<&serde_json::Value>,
) -> Result<()> {
    #[derive(Serialize)]
    struct Snapshot<'a> {
        version: u32,
        plan: &'a Plan,
        source: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        workflow_drafts: Option<&'a serde_json::Value>,
    }
    let bytes = serde_json::to_vec(&Snapshot {
        version: RECOVERY_VERSION,
        workflow_drafts,
        plan,
        source: source.and_then(Path::to_str),
    })?;
    write_file(path, &bytes)
}

/// Publish the complete server export as received. Shared exports can include
/// attachments beyond the native plan size limit. Protect new files like other
/// private workspace data and preserve existing permissions on replacement.
pub fn save_shared_export(path: &Path, bytes: &[u8]) -> io::Result<()> {
    atomic::private(path, bytes)
}

fn read_file(path: &Path) -> Result<Vec<u8>> {
    let read = || -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        File::open(path)?
            .take(FILE_LIMIT + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= FILE_LIMIT,
            "File exceeds {FILE_LIMIT_MIB} MiB"
        );
        Ok(bytes)
    };
    read().with_context(|| format!("Reading {}", path.display()))
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<()> {
    check_output_size(bytes)?;
    atomic::document(path, bytes).with_context(|| format!("Writing {}", path.display()))
}

fn write_locked(path: &Path, bytes: &[u8]) -> Result<()> {
    check_output_size(bytes)?;
    atomic::locked_document(path, bytes).with_context(|| format!("Writing {}", path.display()))
}

fn check_output_size(bytes: &[u8]) -> Result<()> {
    ensure!(
        bytes.len() as u64 <= FILE_LIMIT,
        "Output exceeds {FILE_LIMIT_MIB} MiB"
    );
    Ok(())
}

#[cfg(all(test, unix))]
mod save_tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn concurrent_alias_writes_commit_exactly_one_revision() {
        use std::{os::unix::fs::PermissionsExt, sync::Barrier, thread};

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("real.jplan");
        let alias = dir.path().join("alias.jplan");
        let rev = write_versioned(&file, b"original", None).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();
        symlink("real.jplan", &alias).unwrap();
        let start = Barrier::new(2);
        let write = |path: &Path, bytes: &[u8]| {
            start.wait();
            write_versioned(path, bytes, Some(&rev))
        };
        let results = thread::scope(|scope| {
            let first = scope.spawn(|| write(&file, b"direct"));
            let second = write(&alias, b"linked");
            [first.join().unwrap(), second]
        });
        let (bytes, conflict) = match &results {
            [Ok(_), Err(error)] => (b"direct", error),
            [Err(error), Ok(_)] => (b"linked", error),
            _ => panic!("Expected one successful write and one conflict"),
        };
        assert!(matches!(
            conflict.downcast_ref(),
            Some(NativeSaveConflict::Busy | NativeSaveConflict::Changed)
        ));
        assert_eq!(std::fs::read(&alias).unwrap(), bytes);
        assert!(alias.is_symlink());
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o640);
    }

    #[test]
    fn aliased_writes_share_one_lock_and_revision() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("real.jplan");
        let alias = dir.path().join("alias.jplan");
        symlink("real.jplan", &alias).unwrap();
        let rev = write_versioned(&alias, b"first", None).unwrap();
        for (held, attempted) in [(&file, &alias), (&alias, &file)] {
            let _lock = lock_save(&atomic::save_destination(held).unwrap()).unwrap();
            let error = write_versioned(attempted, b"conflict", Some(&rev)).unwrap_err();
            assert!(matches!(
                error.downcast_ref(),
                Some(NativeSaveConflict::Busy)
            ));
        }
        let next = write_versioned(&file, b"second", Some(&rev)).unwrap();
        let stale = write_versioned(&alias, b"stale", Some(&rev)).unwrap_err();
        assert!(matches!(
            stale.downcast_ref(),
            Some(NativeSaveConflict::Changed)
        ));
        assert_eq!(std::fs::read(&file).unwrap(), b"second");
        write_versioned(&alias, b"retry", Some(&next)).unwrap();
        assert!(alias.is_symlink());
        assert_eq!(std::fs::read(&file).unwrap(), b"retry");
    }
}
