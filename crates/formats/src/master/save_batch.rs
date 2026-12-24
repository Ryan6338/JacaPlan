use super::{EXTENSION, MasterFile, SourceEdit, encode, is_master, is_plan};
use crate::{
    FILE_LIMIT, NativeSaveConflict, atomic::save_destination, check_revision, encode_native,
    lock_save, revision, write_locked,
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Default)]
pub struct MasterSave {
    pub master_revision: Option<String>,
    pub sources: BTreeMap<PathBuf, String>,
    /// A write failure after preflight. Files reported above already reached disk.
    pub failure: Option<anyhow::Error>,
}

struct Write<'a> {
    path: &'a Path,
    destination: PathBuf,
    expected: Option<&'a str>,
    bytes: Option<Vec<u8>>,
}

/// Locks and checks all destinations before writing. Each replacement is atomic.
/// The result identifies successful writes so an interrupted save can be retried.
pub fn save_with_sources(
    path: &Path,
    file: &MasterFile,
    expected: Option<&str>,
    write_master: bool,
    sources: &BTreeMap<PathBuf, SourceEdit<'_>>,
) -> Result<MasterSave> {
    ensure!(is_master(path), "Use .{EXTENSION} for a master project.");
    file.validate()?;
    let mut writes = Vec::with_capacity(sources.len() + 1);
    for (path, edit) in sources {
        ensure!(
            is_plan(path) && path.is_absolute(),
            "Expected a linked source plan file."
        );
        writes.push(Write {
            path,
            destination: save_destination(path)?,
            expected: Some(edit.revision),
            bytes: Some(
                encode_native(edit.plan)
                    .with_context(|| format!("Preparing {}", path.display()))?,
            ),
        });
    }
    writes.push(Write {
        path,
        destination: save_destination(path)?,
        expected,
        bytes: write_master.then(|| encode(file)).transpose()?,
    });

    let mut ordered: Vec<_> = writes.iter().collect();
    ordered.sort_unstable_by_key(|write| &write.destination);
    ensure!(
        ordered
            .windows(2)
            .all(|pair| pair[0].destination != pair[1].destination),
        "Several project files resolve to the same save destination."
    );
    let _locks = ordered
        .iter()
        .map(|write| {
            lock_save(&write.destination)
                .with_context(|| format!("Saving {}", write.path.display()))
        })
        .collect::<Result<Vec<_>>>()?;
    for write in ordered {
        if is_plan(write.path)
            && !write
                .destination
                .symlink_metadata()
                .is_ok_and(|meta| meta.is_file())
        {
            return Err(anyhow::Error::from(NativeSaveConflict::Changed)
                .context(format!("Saving {}", write.path.display())));
        }
        check_revision(&write.destination, write.expected)
            .with_context(|| format!("Saving {}", write.path.display()))?;
        ensure!(
            write
                .bytes
                .as_ref()
                .is_none_or(|bytes| bytes.len() as u64 <= FILE_LIMIT),
            "Output for {} exceeds the file size limit",
            write.path.display()
        );
    }

    let mut result = MasterSave::default();
    for write in writes {
        let Some(bytes) = write.bytes else { continue };
        if let Err(error) = write_locked(&write.destination, &bytes) {
            result.failure = Some(error);
            break;
        }
        let revision = revision(&bytes);
        if write.path == path {
            result.master_revision = Some(revision);
        } else {
            result.sources.insert(write.path.to_path_buf(), revision);
        }
    }
    Ok(result)
}
