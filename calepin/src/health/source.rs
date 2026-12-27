use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::typst::paths::is_generated_entry_file;
use crate::utils::path::normalize_path;
use crate::utils::static_files::{collect_files_by, path_has_common_skip_dir};

/// Walk `root` for `.typ` files, reusing `static_files::collect_files_by` so
/// this shares its symlink-cycle guard (symlinked directories are never
/// descended into, unlike a plain `path.is_dir()` check, which follows them).
pub(super) fn collect_typst_files(root: &Path, max_depth: Option<usize>) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    collect_files_by(
        root,
        root,
        &mut out,
        |rel, _path| {
            !path_has_common_skip_dir(rel)
                && !is_generated_entry_file(rel)
                && max_depth.is_none_or(|limit| rel.components().count() <= limit)
        },
        |rel, path| {
            !path_has_common_skip_dir(rel)
                && !is_generated_entry_file(rel)
                && path.extension().and_then(|extension| extension.to_str()) == Some("typ")
        },
    )?;
    out.sort();
    Ok(out)
}

pub(super) fn display_rel(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .display()
        .to_string()
}

pub(super) fn is_external_or_special_target(target: &str) -> bool {
    target.starts_with('#')
        || target.starts_with("http://")
        || target.starts_with("https://")
        || target.starts_with("//")
        || target.starts_with("mailto:")
        || target.starts_with("tel:")
        || target.starts_with("data:")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LocalReferenceError {
    EscapesRoot,
}

pub(super) fn resolve_local_reference_target(
    root: &Path,
    source: &Path,
    target: &str,
) -> Option<Result<PathBuf, LocalReferenceError>> {
    let target = target.trim();
    if target.is_empty() || is_external_or_special_target(target) {
        return None;
    }
    let path_part = target
        .split_once(['#', '?'])
        .map(|(path, _)| path)
        .unwrap_or(target)
        .trim();
    if path_part.is_empty() {
        return None;
    }

    let base = if path_part.starts_with('/') {
        root.to_path_buf()
    } else {
        source.parent().unwrap_or(root).to_path_buf()
    };
    let candidate = normalize_path(&base.join(path_part.trim_start_matches('/')));
    if candidate.starts_with(root) {
        Some(Ok(candidate))
    } else {
        Some(Err(LocalReferenceError::EscapesRoot))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_local_reference_target_handles_project_and_source_relative_paths() {
        let root = Path::new("/project");
        let source = root.join("notes").join("paper.typ");

        assert_eq!(
            resolve_local_reference_target(root, &source, "/assets/logo.svg")
                .unwrap()
                .unwrap(),
            root.join("assets").join("logo.svg")
        );
        assert_eq!(
            resolve_local_reference_target(root, &source, "figures/plot.svg")
                .unwrap()
                .unwrap(),
            root.join("notes").join("figures").join("plot.svg")
        );
        assert!(resolve_local_reference_target(root, &source, "https://example.com").is_none());
        assert!(
            resolve_local_reference_target(root, &source, "../../secret.txt")
                .unwrap()
                .is_err()
        );
    }

    #[cfg(unix)]
    #[test]
    fn collect_typst_files_does_not_follow_a_directory_symlink_cycle() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("paper.typ"), "").unwrap();
        // A symlink back to the project root would send a naive `path.is_dir()`
        // walk into an infinite loop.
        symlink(dir.path(), dir.path().join("loop")).unwrap();

        let files = collect_typst_files(dir.path(), None).unwrap();

        assert_eq!(files, vec![dir.path().join("paper.typ")]);
    }
}
