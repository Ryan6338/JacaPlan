use std::{
    env, fs,
    path::{Path, PathBuf},
};

pub(super) fn directory() -> Option<PathBuf> {
    let root = if cfg!(target_os = "windows") {
        env::var_os("LOCALAPPDATA")
            .or_else(|| env::var_os("APPDATA"))
            .map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Application Support"))
    } else {
        env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))
    }?;
    Some(root.join("JacaPlan"))
}

/// Check before starting crash reporting. Even a clean shutdown of an older
/// release leaves the crashes directory behind, with or without preferences.
pub(super) fn first_launch(directory: &Path) -> bool {
    if fs::create_dir_all(directory).is_err()
        || !fs::read_dir(directory).is_ok_and(|mut entries| entries.next().is_none())
    {
        return false;
    }
    // Claim the invitation once per user, even if two windows launch together
    // or the user quits without answering. This name must survive updates.
    fs::File::create_new(directory.join("walkthrough-offered")).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_fresh_profile_gets_the_walkthrough_invitation() {
        let root = tempfile::tempdir().unwrap();
        let fresh = root.path().join("fresh");
        assert!(first_launch(&fresh));
        assert!(!first_launch(&fresh));

        let previous = root.path().join("previous");
        fs::create_dir_all(previous.join("crashes")).unwrap();
        assert!(!first_launch(&previous));
        let configured = root.path().join("configured");
        fs::create_dir(&configured).unwrap();
        fs::write(configured.join("theme"), "dark").unwrap();
        assert!(!first_launch(&configured));
        assert!(!first_launch(&configured.join("theme")));
    }
}
