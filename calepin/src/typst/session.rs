//! Keeps concurrent Calepin processes out of each other's way.
//!
//! Builds that save results take a [`BuildLock`] and wait for each other. A
//! watcher, which stays alive between builds, and commands that save nothing
//! use [`PrivateEntries`], so nobody deletes files that another process needs.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};

use crate::typst::paths::{entry_file_name_for, ENTRY_FILE_NAMES, ENTRY_FILE_PREFIX};

const LOCK_SUFFIX: &str = ".lock";
const QUERY_STORE: &str = "query-store.json";

/// Held while results are computed and saved. The operating system releases
/// it when the process ends, however it ends.
#[derive(Debug)]
pub struct BuildLock(#[allow(dead_code)] File);

impl BuildLock {
    /// Wait for any other build that saves to `dir`. `None` means that the
    /// filesystem has no locks, as on some network drives.
    pub fn acquire(dir: &Path, input: &Path) -> Result<Option<Self>> {
        let file = open_lock(dir)?;
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                if !crate::cli::is_quiet() {
                    eprintln!(
                        "waiting for another build of {} to finish...",
                        input.display()
                    );
                }
                file.lock().context("failed to wait for another build")?;
            }
            Err(TryLockError::Error(_)) => return Ok(None),
        }
        Ok(Some(Self(file)))
    }

    /// True when another process is building into `dir`.
    pub fn is_held(dir: &Path) -> bool {
        open_lock(dir).is_ok_and(|file| matches!(file.try_lock(), Err(TryLockError::WouldBlock)))
    }
}

fn open_lock(dir: &Path) -> Result<File> {
    std::fs::create_dir_all(dir).with_context(|| format!("failed to create {}", dir.display()))?;
    let path = dir.join("build.lock");
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .with_context(|| format!("failed to open {}", path.display()))
}

/// Generated files beside the source under a name no other process uses.
/// They are removed on drop. A lock marks them as in use, so a later run can
/// remove what a killed process left behind.
#[derive(Debug)]
pub struct PrivateEntries {
    dir: PathBuf,
    stem: String,
    keep: bool,
    _lock: (File, tempfile::TempPath),
}

impl PrivateEntries {
    pub fn create(input: &Path, keep: bool) -> Result<Arc<Self>> {
        let input = input
            .canonicalize()
            .with_context(|| format!("failed to resolve input `{}`", input.display()))?;
        let dir = input.parent().unwrap_or(Path::new(".")).to_path_buf();
        let name = input.file_stem().unwrap_or_default().to_string_lossy();
        let lock = tempfile::Builder::new()
            .prefix(&format!("{ENTRY_FILE_PREFIX}{name}-"))
            .suffix(LOCK_SUFFIX)
            .tempfile_in(&dir)
            .with_context(|| format!("failed to create a file in {}", dir.display()))?;
        // Without locks, a later run may mistake these files for leftovers.
        let _ = lock.as_file().try_lock();
        let stem = private_stem(lock.path()).context("invalid entry file name")?;
        Ok(Arc::new(Self {
            dir,
            stem,
            keep,
            _lock: lock.into_parts(),
        }))
    }

    pub fn stem(&self) -> &str {
        &self.stem
    }

    pub fn query_store(&self) -> PathBuf {
        self.dir.join(entry_file_name_for(&self.stem, QUERY_STORE))
    }

    /// Also called by the signal handler, which exits without dropping.
    pub fn remove(&self) {
        if self.keep {
            let _ = std::fs::remove_file(self.query_store());
        } else {
            remove_private_files(&self.dir, &self.stem);
        }
        let _ = std::fs::remove_file(&self._lock.1);
    }
}

impl Drop for PrivateEntries {
    fn drop(&mut self) {
        self.remove();
    }
}

fn private_stem(lock: &Path) -> Option<String> {
    let name = lock.file_name()?.to_str()?;
    let stem = name
        .strip_prefix(ENTRY_FILE_PREFIX)?
        .strip_suffix(LOCK_SUFFIX)?;
    Some(stem.to_string())
}

fn remove_private_files(dir: &Path, stem: &str) {
    for name in ENTRY_FILE_NAMES.iter().chain(&[QUERY_STORE]) {
        let _ = std::fs::remove_file(dir.join(entry_file_name_for(stem, name)));
    }
}

/// Remove private files whose process was killed.
pub fn sweep_abandoned_entries(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for path in entries.filter_map(|entry| Some(entry.ok()?.path())) {
        let Some(stem) = private_stem(&path) else {
            continue;
        };
        let abandoned = OpenOptions::new()
            .write(true)
            .open(&path)
            .is_ok_and(|file| file.try_lock().is_ok());
        if abandoned {
            remove_private_files(dir, &stem);
            let _ = std::fs::remove_file(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sweeping_spares_files_in_use() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("paper.typ");
        std::fs::write(&input, "").unwrap();
        let used = PrivateEntries::create(&input, false).unwrap();
        let wrapper = |stem: &str| dir.path().join(entry_file_name_for(stem, "wrapper.typ"));
        std::fs::write(wrapper(used.stem()), "").unwrap();
        std::fs::write(wrapper("paper-dead"), "").unwrap();
        std::fs::write(dir.path().join(".calepin-entry.paper-dead.lock"), "").unwrap();

        sweep_abandoned_entries(dir.path());
        assert!(wrapper(used.stem()).exists());
        assert!(!wrapper("paper-dead").exists());

        drop(used);
        let left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
        assert_eq!(left.len(), 1, "{left:?}");
    }

    #[test]
    fn build_lock_is_released_on_drop() {
        let dir = tempfile::tempdir().unwrap();
        let lock = BuildLock::acquire(dir.path(), Path::new("paper.typ")).unwrap();
        assert!(lock.is_some());
        assert!(BuildLock::is_held(dir.path()));
        drop(lock);
        assert!(!BuildLock::is_held(dir.path()));
    }
}
