//! Chunks that did not run because a tool was missing.
//!
//! Their empty results are saved like any others. The manifest also records
//! what was installed of the things their engine needs, so that a later build
//! runs the document again once one of them appears. A document in which every
//! chunk ran is never checked.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::config::ExecutablePaths;
use crate::typst::model::{ChunkResultDocument, ChunkSpec, ChunkStatus, EngineName};
use crate::utils::process::find_executable;

/// For each engine that did not run, the names of the things that were found.
/// Names, not paths: another terminal can have its own Python, and going back
/// and forth between the two must not run the code each time.
pub(super) type MissingTools = BTreeMap<String, BTreeSet<String>>;

pub(super) fn missing_tools(
    chunks: &[ChunkSpec],
    results: &[ChunkResultDocument],
    executables: &ExecutablePaths,
) -> MissingTools {
    chunks
        .iter()
        .zip(results)
        .filter(|(chunk, result)| {
            chunk.exec_options.eval
                && matches!(
                    result.status,
                    ChunkStatus::Skipped | ChunkStatus::Unavailable
                )
        })
        .map(|(chunk, _)| {
            let found = installed(&chunk.engine, executables);
            (chunk.engine.to_string(), found)
        })
        .collect()
}

/// Whether something that an engine lacked is there now.
pub(super) fn tool_appeared(missing: &MissingTools, executables: &ExecutablePaths) -> bool {
    missing.iter().any(|(engine, before)| {
        !installed(&EngineName::from_name(engine), executables).is_subset(before)
    })
}

/// What is installed of the things this engine needs.
fn installed(engine: &EngineName, executables: &ExecutablePaths) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let programs = match engine {
        EngineName::R => vec![("rscript", Some(&executables.rscript))],
        EngineName::Python | EngineName::Jupyter(_) => {
            vec![("python", Some(&executables.python))]
        }
        EngineName::Diagram(_) => vec![
            ("mmdc", Some(&executables.mmdc)),
            ("chrome", executables.chrome.as_ref()),
            ("dot", Some(&executables.dot)),
            ("d2", Some(&executables.d2)),
            ("tectonic", Some(&executables.tectonic)),
            ("dvisvgm", Some(&executables.dvisvgm)),
            ("pdf2svg", Some(&executables.pdf2svg)),
        ],
    };
    for (name, program) in programs {
        if program.is_some_and(|program| find_executable(program).is_some()) {
            found.insert(name.to_string());
        }
    }
    if let EngineName::Jupyter(kernel) = engine {
        let python = find_executable(&executables.python);
        let prefixes = python_prefixes(python.as_deref());
        for package in ["jupyter_client", "ipykernel"] {
            if package_folders(&prefixes).any(|folder| folder.join(package).is_dir()) {
                found.insert(package.to_string());
            }
        }
        if data_folders(&prefixes).any(|folder| has_kernel(&folder.join("kernels"), kernel)) {
            found.insert("kernel".to_string());
        }
    }
    found
}

/// Where the environment of this interpreter could start: `<prefix>/bin/python`,
/// or `<prefix>\python.exe` on Windows. User-wide packages come last.
fn python_prefixes(python: Option<&Path>) -> Vec<PathBuf> {
    let mut prefixes: Vec<PathBuf> = python
        .into_iter()
        .flat_map(|python| python.ancestors().skip(1).take(2))
        .map(Path::to_path_buf)
        .collect();
    prefixes.extend(home().map(|home| home.join(".local")));
    prefixes
}

fn package_folders(prefixes: &[PathBuf]) -> impl Iterator<Item = PathBuf> + '_ {
    prefixes.iter().flat_map(|prefix| {
        let versions = std::fs::read_dir(prefix.join("lib"))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().starts_with("python"))
            .flat_map(|entry| {
                ["site-packages", "dist-packages"].map(|name| entry.path().join(name))
            });
        std::iter::once(prefix.join("Lib/site-packages")).chain(versions)
    })
}

/// The folders in which Jupyter looks for kernels, on every platform.
fn data_folders(prefixes: &[PathBuf]) -> impl Iterator<Item = PathBuf> {
    let variable = |name| std::env::var_os(name).map(PathBuf::from);
    let mut folders: Vec<PathBuf> = std::env::var_os("JUPYTER_PATH")
        .map(|paths| std::env::split_paths(&paths).collect())
        .unwrap_or_default();
    folders.extend(variable("JUPYTER_DATA_DIR"));
    for parent in ["XDG_DATA_HOME", "APPDATA", "PROGRAMDATA"] {
        folders.extend(variable(parent).map(|parent| parent.join("jupyter")));
    }
    folders.extend(home().map(|home| home.join("Library/Jupyter")));
    folders.extend(prefixes.iter().map(|prefix| prefix.join("share/jupyter")));
    folders.extend(["/usr/local/share/jupyter", "/usr/share/jupyter"].map(PathBuf::from));
    folders.into_iter()
}

/// The bridge also accepts a kernel with a version, such as `julia-1.11`.
fn has_kernel(folder: &Path, kernel: &str) -> bool {
    std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().join("kernel.json").is_file())
        .any(|entry| {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            name.strip_prefix(&kernel.to_lowercase())
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(['.', '-']))
        })
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}
