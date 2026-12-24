use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::cli::{
    is_quiet, set_quiet, set_strict, CleanArgs, CompileArgs, NewArgs, NewTheme, WatchArgs,
};
use crate::html::SiteContextInput;
use crate::typst::compile::{
    compile_with_typst, rendered_images, resolve_output_format, CompileOptions, OutputFormat,
};
use crate::typst::preprocess::{preprocess_cached, PreprocessOptions};
use crate::typst::runtime::publish_active_binding;
use crate::typst::script::extract_scripts;

const NEW_FILE_TEMPLATE: &str = include_str!("../assets/scaffolds/notebook/notebook.typ");

pub fn handle_new(args: NewArgs) -> Result<()> {
    let theme = args.theme.unwrap_or(NewTheme::Calepin).as_str();
    if args.path == Path::new("theme") {
        let dest = match args.output.as_deref() {
            Some(output) => crate::theme::eject_builtin_to(theme, output, args.force)?,
            None => crate::theme::eject_builtin_to(theme, default_theme_dir(), args.force)?,
        };
        if !is_quiet() {
            eprintln!("Created {}", dest.display());
            eprintln!(
                "Select it with `theme = \"{}\"` in calepin.toml",
                dest.display()
            );
        }
        return Ok(());
    }
    if args.path == Path::new("website") {
        let dest = match args.output.as_deref() {
            Some(output) => output,
            None => default_website_dir(),
        };
        crate::website::scaffold_website(dest, theme, args.force)?;
        if !is_quiet() {
            eprintln!("Created {theme} website scaffold in {}", dest.display());
        }
        return Ok(());
    }

    if args.output.is_some() {
        return Err(anyhow::anyhow!(
            "an output path only applies to `calepin new website` or `calepin new theme`"
        ));
    }

    if args.theme.is_some() {
        return Err(anyhow::anyhow!(
            "`--theme` only applies to `calepin new website` or `calepin new theme`"
        ));
    }

    write_notebook_scaffold(&args.path, args.force)?;

    if !is_quiet() {
        eprintln!("Created {}", args.path.display());
    }

    Ok(())
}

fn default_website_dir() -> &'static Path {
    Path::new("calepin_website")
}

fn default_theme_dir() -> &'static Path {
    Path::new("calepin_theme")
}

fn write_notebook_scaffold(path: &Path, force: bool) -> Result<()> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    let mut options = OpenOptions::new();
    options.write(true);
    if force {
        options.create(true).truncate(true);
    } else {
        options.create_new(true);
    }

    let mut file = options
        .open(path)
        .with_context(|| format!("failed to create {}", path.display()))?;
    file.write_all(NEW_FILE_TEMPLATE.as_bytes())
        .with_context(|| format!("failed to write {}", path.display()))
}

// Entry files live beside the input, even when two invocations use
// different output or asset directories. Hold the lock through rendering
// and cleanup. Export uses private entry files and can run during watch.
fn lock_build(input: &Path) -> Result<fs::File> {
    use sha2::{Digest, Sha256};

    let path = input
        .canonicalize()
        .with_context(|| format!("failed to resolve input `{}`", input.display()))?;
    let key = Sha256::digest(path.as_os_str().as_encoded_bytes());
    let lock_path = std::env::temp_dir().join(format!("calepin-{key:x}.lock"));
    // Keep the empty file so competing processes always lock the same inode.
    // The OS releases the lock even if the writer is killed.
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .with_context(|| format!("failed to open build lock for {}", input.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => anyhow::bail!(
            "another compile or watch is active for `{}`; stop it or retry when it finishes",
            input.display()
        ),
        Err(std::fs::TryLockError::Error(error)) => Err(error.into()),
    }
}

pub fn handle_watch(mut args: WatchArgs) -> Result<()> {
    set_quiet(args.common.quiet);
    set_strict(args.common.strict);
    validate_eval_only_watch_flags(&args)?;
    if args.input.is_dir() {
        let _build = lock_build(&args.input)?;
        return crate::website::watch_from_watch_args(args);
    }

    let format = resolve_output_format(args.format.map(OutputFormat::from), args.output.as_deref());
    let is_html = format == Some(OutputFormat::Html);

    validate_single_file_watch_flags(&args, is_html)?;
    apply_html_watch_typst_args(&mut args, is_html);

    let _build = lock_build(&args.input)?;
    crate::typst::watch::run_watch(args)
}

fn validate_eval_only_watch_flags(args: &WatchArgs) -> Result<()> {
    if !args.eval_only {
        return Ok(());
    }
    if args.input.is_dir() {
        return Err(anyhow::anyhow!(
            "`--eval-only` supports a single .typ input, not a website directory"
        ));
    }
    if args.output.is_some() {
        return Err(anyhow::anyhow!(
            "an output path cannot be used with `--eval-only`"
        ));
    }
    if args.format.is_some() {
        return Err(anyhow::anyhow!(
            "`--format` cannot be used with `--eval-only`"
        ));
    }
    if args.serve || args.open || args.port.is_some() || args.host != "127.0.0.1" {
        return Err(anyhow::anyhow!(
            "`--serve`, `--open`, `--host`, and `--port` cannot be used with `--eval-only`"
        ));
    }
    if !args.typst_args.is_empty() {
        return Err(anyhow::anyhow!(
            "Typst pass-through arguments cannot be used with `--eval-only`"
        ));
    }
    Ok(())
}

fn validate_single_file_watch_flags(args: &WatchArgs, is_html: bool) -> Result<()> {
    if is_html {
        if args.serve {
            // `--serve` starts a static file server for a website
            // directory (`website::watch_from_watch_args`); a single .typ
            // file has no such server to start, so accepting and silently
            // ignoring the flag would leave the user waiting on a server
            // that never comes up.
            return Err(anyhow::anyhow!(
                "`calepin watch --serve` only supports a website directory input, not a single .typ file"
            ));
        }
        return Ok(());
    }
    if args.serve {
        return Err(anyhow::anyhow!(
            "`calepin watch --serve` can only be used for HTML output"
        ));
    }
    if args.open {
        return Err(anyhow::anyhow!(
            "`calepin watch --open` can only be used for HTML output"
        ));
    }
    if args.port.is_some() {
        return Err(anyhow::anyhow!(
            "`calepin watch --port` can only be used for HTML output"
        ));
    }
    Ok(())
}

fn apply_html_watch_typst_args(args: &mut WatchArgs, is_html: bool) {
    if is_html {
        if args.open && !has_typst_open_flag(&args.typst_args) {
            args.typst_args.push("--open".to_string());
        }
        if let Some(port) = args.port {
            if !has_typst_port_flag(&args.typst_args) {
                args.typst_args.push("--port".to_string());
                args.typst_args.push(port.to_string());
            }
        }
    }
}

fn has_typst_open_flag(typst_args: &[String]) -> bool {
    typst_args
        .iter()
        .any(|arg| arg == "--open" || arg.starts_with("--open="))
}

fn has_typst_port_flag(typst_args: &[String]) -> bool {
    typst_args
        .iter()
        .any(|arg| arg == "--port" || arg.starts_with("--port="))
}

pub fn handle_clean(args: CleanArgs) -> Result<()> {
    let root = match args.dir {
        Some(dir) => {
            if !dir.is_dir() {
                return Err(anyhow::anyhow!("`{}` is not a directory", dir.display()));
            }
            fs::canonicalize(&dir)
                .with_context(|| format!("failed to resolve {}", dir.display()))?
        }
        None => std::env::current_dir()?,
    };
    let mut calepin_dirs = find_calepin_dirs(&root, args.depth)?;
    calepin_dirs.sort();
    // Generated entry files live beside their documents rather than inside
    // `.calepin`, so they need their own sweep. A build removes its own on
    // success; strays are left behind by interrupted or failed runs.
    let entry_files = find_entry_files_within_depth(&root, args.depth)?;

    // A `.calepin/config.toml` is a user-authored file, not a regenerable
    // artifact, even though it lives inside the otherwise-disposable
    // `.calepin` directory; never delete it.
    let removals: Vec<CalepinDirRemoval> = calepin_dirs
        .iter()
        .map(|dir| CalepinDirRemoval::plan(dir))
        .collect::<Result<Vec<_>>>()?;

    if removals.iter().all(CalepinDirRemoval::is_empty) && entry_files.is_empty() {
        eprintln!("No Calepin artifacts found under {}", root.display());
        return Ok(());
    }

    eprintln!("The following will be removed:");
    for removal in &removals {
        removal.describe();
    }
    for path in &entry_files {
        eprintln!("  {}", path.display());
    }

    if !args.yes && !confirm_deletion()? {
        return Ok(());
    }

    for removal in removals {
        removal.apply()?;
    }
    for path in entry_files {
        fs::remove_file(&path).with_context(|| format!("failed to remove {}", path.display()))?;
    }

    Ok(())
}

const PRESERVED_CALEPIN_DIR_ENTRY: &str = "config.toml";

/// What to do with one discovered `.calepin` directory: remove it outright,
/// or remove everything inside it except `config.toml`.
struct CalepinDirRemoval {
    dir: PathBuf,
    /// Entries to delete. Empty means there is nothing to remove (the
    /// directory holds only `config.toml`, or nothing at all).
    entries: Vec<PathBuf>,
    preserves_config: bool,
}

impl CalepinDirRemoval {
    fn plan(dir: &Path) -> Result<Self> {
        let mut entries = Vec::new();
        let mut preserves_config = false;
        for entry in
            fs::read_dir(dir).with_context(|| format!("failed to read {}", dir.display()))?
        {
            let entry = entry?;
            if entry.file_name() == PRESERVED_CALEPIN_DIR_ENTRY {
                preserves_config = true;
                continue;
            }
            entries.push(entry.path());
        }
        entries.sort();
        Ok(Self {
            dir: dir.to_path_buf(),
            entries,
            preserves_config,
        })
    }

    fn is_empty(&self) -> bool {
        self.entries.is_empty() && !self.removes_whole_dir()
    }

    fn removes_whole_dir(&self) -> bool {
        !self.preserves_config
    }

    fn describe(&self) {
        if self.removes_whole_dir() {
            eprintln!("  {}", self.dir.display());
        } else {
            for entry in &self.entries {
                eprintln!("  {}", entry.display());
            }
        }
    }

    fn apply(self) -> Result<()> {
        if self.removes_whole_dir() {
            return fs::remove_dir_all(&self.dir)
                .with_context(|| format!("failed to remove {}", self.dir.display()));
        }
        for entry in self.entries {
            if entry.is_dir() {
                fs::remove_dir_all(&entry)
                    .with_context(|| format!("failed to remove {}", entry.display()))?;
            } else {
                fs::remove_file(&entry)
                    .with_context(|| format!("failed to remove {}", entry.display()))?;
            }
        }
        Ok(())
    }
}

/// `find_entry_files` walks the whole tree; filter to files whose containing
/// directory is within `max_depth` of `root`, using the same depth
/// convention as `find_calepin_dirs` (root itself is depth 0).
fn find_entry_files_within_depth(root: &Path, max_depth: Option<usize>) -> Result<Vec<PathBuf>> {
    let mut entry_files = crate::typst::paths::find_entry_files(root)?;
    if let Some(max_depth) = max_depth {
        entry_files.retain(|path| {
            let depth = path
                .parent()
                .and_then(|parent| parent.strip_prefix(root).ok())
                .map(|rel| rel.components().count())
                .unwrap_or(0);
            depth <= max_depth
        });
    }
    Ok(entry_files)
}

fn single_document(
    input: PathBuf,
    common: crate::cli::CommonArgs,
    force: bool,
) -> PreprocessOptions {
    PreprocessOptions {
        input,
        root: common.root,
        execute_dir: common.execute_dir,
        config: common.config,
        display_root: None,
        quiet: common.quiet,
        status: true,
        progress: true,
        timeout: common.timeout,
        sync_pages: false,
        theme: None,
        fallback_theme: crate::theme::ThemeSelection::Default,
        html_syntax_theme: None,
        asset_dir: None,
        config_overrides: common.sets,
        force,
        output: None,
    }
}

pub fn handle_export(args: crate::cli::ExportArgs) -> Result<()> {
    set_quiet(args.common.quiet);
    set_strict(args.common.strict);
    let target = args
        .output
        .unwrap_or_else(|| args.input.with_extension("ipynb"));
    anyhow::ensure!(
        args.input.extension().is_some_and(|v| v == "typ")
            && target.extension().is_some_and(|v| v == "ipynb"),
        "export expects a .typ input and an .ipynb output"
    );
    let keep = args.common.keep_intermediates;
    let bytes = super::preprocess::export_snapshot(
        single_document(args.input, args.common, false),
        keep,
        &target,
    )?;
    super::io::ensure_parent(&target)?;
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(&bytes)?;
    #[cfg(unix)]
    super::io::set_export_mode(temp.path(), &target, args.force)?;
    temp.as_file().sync_all()?;
    if args.force {
        temp.persist(&target)?;
    } else {
        temp.persist_noclobber(&target).with_context(|| {
            format!(
                "cannot export to {} (use --force to replace an existing notebook)",
                target.display()
            )
        })?;
    }
    let (cells, stored) = super::results::hidden_content(&bytes)?;
    if !is_quiet() && (cells > 0 || stored > 0) {
        eprintln!(
            "note: {} includes content the document may not show: chunks with hidden code or results: {cells}, stored values: {stored}. Review it before sharing.",
            target.display()
        );
    }
    Ok(())
}

pub fn handle_compile(args: CompileArgs) -> Result<()> {
    let _build = lock_build(&args.input)?;
    set_quiet(args.common.quiet);
    set_strict(args.common.strict);
    if args.format == Some(crate::cli::CompileFormat::Script) {
        if args.input.is_dir() {
            return Err(anyhow::anyhow!(
                "`--format script` only supports a single .typ input; compile website pages individually"
            ));
        }
        if args.minify {
            return Err(anyhow::anyhow!(
                "`--minify` cannot be used with `--format script`"
            ));
        }
        if !args.typst_args.is_empty() {
            return Err(anyhow::anyhow!(
                "Typst pass-through arguments cannot be used with `--format script`"
            ));
        }
        return extract_scripts(args);
    }
    if args.input.is_dir() {
        return crate::website::build_from_compile_args(args);
    }

    let format = args.format.map(OutputFormat::try_from).transpose()?;
    let keep_intermediates = args.common.keep_intermediates;
    let mut site_context = SiteContextInput::default();
    let rendered = rendered_images(
        &args.input,
        args.common.root.as_deref(),
        args.output.as_deref(),
        format,
    )?;
    let output = preprocess_cached(PreprocessOptions {
        output: rendered,
        ..single_document(args.input, args.common, args.force)
    })?;
    let panic_guard =
        crate::typst::paths::EntryFilePanicGuard::new(&output.layout, keep_intermediates);
    // The HTML theme step reuses the merged document variables (config < setup
    // < CLI) resolved during preprocessing.
    site_context.store = output.store.clone();
    compile_with_typst(
        &output.executables.typst,
        &output.layout,
        CompileOptions {
            output: args.output,
            format,
            typst_args: &args.typst_args,
            theme: &output.theme,
            html_scope: crate::theme::HtmlScope::Document,
            html_entry: None,
            html_syntax_theme: None,
            site_context: Some(&site_context),
            pages_input: None,
            current_href_input: None,
            site_root_input: None,
            dependencies_path: None,
            minify_html: args.minify,
            progress: true,
        },
    )?;
    publish_active_binding(&output.layout)?;
    drop(panic_guard);
    if !keep_intermediates {
        crate::typst::paths::remove_entry_files(&output.layout);
    }
    Ok(())
}

fn find_calepin_dirs(root: &Path, max_depth: Option<usize>) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut queue: VecDeque<(PathBuf, usize)> = VecDeque::from([(root.to_path_buf(), 0)]);

    while let Some((dir, depth)) = queue.pop_front() {
        if !dir.is_dir() {
            continue;
        }

        if dir.file_name().is_some_and(|name| name == ".calepin") {
            out.push(dir);
            continue;
        }

        let skip_children = max_depth.is_some_and(|max| depth >= max);
        if skip_children {
            continue;
        }

        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };

        for entry in entries {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                queue.push_back((entry.path(), depth + 1));
            }
        }
    }

    Ok(out)
}

fn confirm_deletion() -> Result<bool> {
    let mut line = String::new();
    let mut stdout = io::stdout();

    loop {
        line.clear();
        print!("Proceed with deletion? [y/N] ");
        stdout.flush()?;
        io::stdin().read_line(&mut line)?;

        match line.trim().to_ascii_lowercase().as_str() {
            "y" | "yes" => return Ok(true),
            "" | "n" | "no" => return Ok(false),
            _ => continue,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{Cli, Command, CommonArgs, WatchFormat};
    use clap::Parser;

    #[test]
    fn clean_respects_dir_argument() {
        let dir = tempfile::tempdir().unwrap();
        let inside = dir.path().join("project");
        let outside = dir.path().join("other");
        fs::create_dir_all(inside.join(".calepin/paper")).unwrap();
        fs::create_dir_all(outside.join(".calepin/paper")).unwrap();

        handle_clean(CleanArgs {
            dir: Some(inside.clone()),
            depth: None,
            yes: true,
        })
        .unwrap();

        assert!(!inside.join(".calepin").exists());
        assert!(outside.join(".calepin").exists());
    }

    #[test]
    fn clean_preserves_config_toml_inside_calepin_dir() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".calepin/paper")).unwrap();
        fs::write(dir.path().join(".calepin/paper/results.ipynb"), "{}").unwrap();
        fs::write(dir.path().join(".calepin/config.toml"), "[executables]\n").unwrap();

        handle_clean(CleanArgs {
            dir: Some(dir.path().to_path_buf()),
            depth: None,
            yes: true,
        })
        .unwrap();

        assert!(dir.path().join(".calepin/config.toml").exists());
        assert!(!dir.path().join(".calepin/paper").exists());
    }

    #[test]
    fn clean_removes_whole_dir_without_config_toml() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".calepin/paper")).unwrap();

        handle_clean(CleanArgs {
            dir: Some(dir.path().to_path_buf()),
            depth: None,
            yes: true,
        })
        .unwrap();

        assert!(!dir.path().join(".calepin").exists());
    }

    #[test]
    fn clean_honors_depth_for_entry_files() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join(".calepin-entry.paper.source.typ"),
            "// entry",
        )
        .unwrap();
        let nested = dir.path().join("nested");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join(".calepin-entry.paper.source.typ"), "// entry").unwrap();

        handle_clean(CleanArgs {
            dir: Some(dir.path().to_path_buf()),
            depth: Some(0),
            yes: true,
        })
        .unwrap();

        assert!(!dir.path().join(".calepin-entry.paper.source.typ").exists());
        assert!(nested.join(".calepin-entry.paper.source.typ").exists());
    }

    #[test]
    fn clean_rejects_missing_dir() {
        let dir = tempfile::tempdir().unwrap();
        let err = handle_clean(CleanArgs {
            dir: Some(dir.path().join("nope")),
            depth: None,
            yes: true,
        })
        .unwrap_err();
        assert!(err.to_string().contains("is not a directory"));
    }

    #[test]
    fn new_writes_example_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes").join("example.typ");

        handle_new(NewArgs {
            path: path.clone(),
            theme: None,
            output: None,
            force: false,
        })
        .unwrap();

        let content = fs::read_to_string(path).unwrap();
        assert!(content.contains(r#"#import "/.calepin/calepin.typ" as calepin"#));
        assert!(content.contains("#show: calepin.document"));
        assert!(content.contains("calepin.inline.with(\"python\")"));
        assert!(content.contains("fenced-chunks: true"));
        assert!(content.contains("```python\n"));
        assert!(content.contains("print(40 + 2)"));
        assert!(content.contains("hello from a code chunk"));
    }

    #[test]
    fn new_does_not_overwrite_existing_file_by_default() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("example.typ");
        fs::write(&path, "existing").unwrap();

        let err = handle_new(NewArgs {
            path: path.clone(),
            theme: None,
            output: None,
            force: false,
        })
        .unwrap_err();

        assert!(err.to_string().contains("failed to create"));
        assert_eq!(fs::read_to_string(path).unwrap(), "existing");
    }

    #[test]
    fn new_force_overwrites_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("example.typ");
        fs::write(&path, "existing").unwrap();

        handle_new(NewArgs {
            path: path.clone(),
            theme: None,
            output: None,
            force: true,
        })
        .unwrap();

        assert!(fs::read_to_string(path)
            .unwrap()
            .contains("Calepin example"));
    }

    #[test]
    fn new_creates_plain_notebook_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.typ");
        handle_new(NewArgs {
            path: path.clone(),
            theme: None,
            output: None,
            force: false,
        })
        .unwrap();

        assert!(path.exists());
    }

    #[test]
    fn new_website_writes_to_requested_dir() {
        let dir = tempfile::tempdir().unwrap();
        let site = dir.path().join("site");

        handle_new(NewArgs {
            path: PathBuf::from("website"),
            theme: None,
            output: Some(site.clone()),
            force: false,
        })
        .unwrap();

        assert!(site.join("calepin.toml").exists());
        let config = std::fs::read_to_string(site.join("calepin.toml")).unwrap();
        assert!(config.contains("[[menus.main]]"));
        assert!(config.contains("[[menus.social]]"));
        assert!(!config.contains("[navbar]"));
        assert!(config
            .contains(r#"target = "https://scholar.google.com/citations?user=RKN66-kAAAAJ&hl""#));
        assert!(config.contains(r#"label = "{icon:simple-icons:googlescholar}""#));
        assert!(config.contains(r#"target = "https://github.com/vincentarelbundock/calepin""#));
        assert!(config.contains(r#"label = "{icon:github}""#));
        assert!(site.join("index.typ").exists());
        let index = std::fs::read_to_string(site.join("index.typ")).unwrap();
        assert!(index.contains("set page(columns: 2)"));
        assert!(index.contains("calepin-scaffold-portrait"));
        assert!(index.contains(r#"src: "assets/portrait.jpg""#));
        assert!(site.join("README.md").exists());
        let readme = std::fs::read_to_string(site.join("README.md")).unwrap();
        assert!(readme.contains("Helmut Koch"));
        assert!(readme.contains("Pixabay"));
        assert!(site.join("assets/portrait.jpg").exists());
        assert!(site.join("404.typ").exists());
        assert!(!site.join("assets/site.typ").exists());
        assert!(site.join("about.typ").exists());
        assert!(site.join("guide/features.typ").exists());
        assert!(site.join("guide/writing.typ").exists());
        assert!(site.join("blog.typ").exists());
        let blog = std::fs::read_to_string(site.join("blog.typ")).unwrap();
        assert!(blog.contains("#let listing("));
        assert!(blog.contains("table.hline"));
        assert!(!blog.contains(r#"#import "/assets/site.typ""#));
        assert!(site.join("posts/first-post.typ").exists());
        assert!(site.join("posts/theme-tour.typ").exists());
        assert!(site.join("posts/code-and-results.typ").exists());
        assert!(site.join("fr/index.typ").exists());
        assert!(site.join("fr/blog.typ").exists());
        assert!(site.join("fr/posts/theme-tour.typ").exists());
    }

    #[test]
    fn new_website_uses_selected_academic_theme() {
        let dir = tempfile::tempdir().unwrap();
        let site = dir.path().join("site");
        let site_arg = site.to_string_lossy().to_string();
        let args = parse_new_args([
            "calepin",
            "new",
            "website",
            site_arg.as_str(),
            "--theme",
            "academic",
        ]);

        handle_new(args).unwrap();

        let config = std::fs::read_to_string(site.join("calepin.toml")).unwrap();
        assert!(config.contains(r#"theme = "academic""#));
        let post = std::fs::read_to_string(site.join("posts/first-post.typ")).unwrap();
        assert!(post.contains(r#"thumbnail: "/assets/flowers_01.jpg""#));
    }

    #[test]
    fn new_theme_writes_to_requested_dir() {
        let dir = tempfile::tempdir().unwrap();
        let theme = dir.path().join("trash");

        handle_new(NewArgs {
            path: PathBuf::from("theme"),
            theme: None,
            output: Some(theme.clone()),
            force: false,
        })
        .unwrap();

        assert!(theme.join("layouts/site.html").exists());
        assert!(theme.join("partials/site-nav-item.html").exists());
        assert!(theme.join("css/50_site.css").exists());
        assert!(theme.join("js/site.js").exists());
        assert!(!theme.join("academic").exists());
    }

    #[test]
    fn new_theme_uses_selected_academic_theme() {
        let dir = tempfile::tempdir().unwrap();
        let theme = dir.path().join("trash");
        let theme_arg = theme.to_string_lossy().to_string();
        let args = parse_new_args([
            "calepin",
            "new",
            "theme",
            theme_arg.as_str(),
            "--theme",
            "academic",
        ]);

        handle_new(args).unwrap();

        assert!(theme.join("layouts/site.html").exists());
        assert!(theme.join("partials/site-nav.html").exists());
        assert!(theme.join("partials/theme-toggle-button.html").exists());
        assert!(theme.join("css/50_main.css").exists());
        assert!(theme.join("js/main.js").exists());
        assert!(theme.join("js/copy-code.js").exists());
        assert!(!theme.parent().unwrap().join("shared").exists());
    }

    #[test]
    fn new_default_dirs_are_fixed() {
        assert_eq!(default_website_dir(), Path::new("calepin_website"));
        assert_eq!(default_theme_dir(), Path::new("calepin_theme"));
    }

    #[test]
    fn new_rejects_output_for_plain_files() {
        let dir = tempfile::tempdir().unwrap();
        let err = handle_new(NewArgs {
            path: dir.path().join("x.typ"),
            theme: None,
            output: Some(dir.path().join("site")),
            force: false,
        })
        .unwrap_err();

        assert!(err.to_string().contains("output path"));
        assert!(err.to_string().contains("new theme"));
    }

    #[test]
    fn new_rejects_theme_for_plain_files() {
        let dir = tempfile::tempdir().unwrap();
        let err = handle_new(NewArgs {
            path: dir.path().join("x.typ"),
            theme: Some(NewTheme::Academic),
            output: None,
            force: false,
        })
        .unwrap_err();

        assert!(err.to_string().contains("--theme"));
        assert!(err.to_string().contains("new website"));
    }

    fn parse_new_args<const N: usize>(args: [&str; N]) -> NewArgs {
        match Cli::try_parse_from(args).unwrap().command {
            Command::New(args) => args,
            other => panic!("expected new command, got {other:?}"),
        }
    }

    #[test]
    fn has_typst_open_flag_detects_typst_open_flags() {
        assert!(has_typst_open_flag(&["--open".to_string()]));
        assert!(has_typst_open_flag(&["--open=chromium".to_string()]));
        assert!(!has_typst_open_flag(&["--port".to_string()]));
    }

    #[test]
    fn has_typst_port_flag_detects_typst_port_flags() {
        assert!(has_typst_port_flag(&["--port".to_string()]));
        assert!(has_typst_port_flag(&["--port=3001".to_string()]));
        assert!(!has_typst_port_flag(&["--open".to_string()]));
    }

    #[test]
    fn watch_rejects_serve_for_non_html_notebooks() {
        let mut args = watch_args(PathBuf::from("missing.typ"), Some(WatchFormat::Pdf));
        args.serve = true;

        let err = handle_watch(args).unwrap_err().to_string();

        assert!(err.contains("--serve"), "{err}");
        assert!(err.contains("HTML"), "{err}");
    }

    #[test]
    fn watch_rejects_port_for_non_html_notebooks() {
        let mut args = watch_args(PathBuf::from("missing.typ"), Some(WatchFormat::Pdf));
        args.port = Some(3000);

        let err = handle_watch(args).unwrap_err().to_string();

        assert!(err.contains("--port"), "{err}");
        assert!(err.contains("HTML"), "{err}");
    }

    #[test]
    fn html_watch_forwards_open_and_port_to_typst() {
        let mut args = watch_args(PathBuf::from("missing.typ"), Some(WatchFormat::Html));
        args.open = true;
        args.port = Some(3000);

        validate_single_file_watch_flags(&args, true).unwrap();
        apply_html_watch_typst_args(&mut args, true);

        assert!(args.typst_args.contains(&"--open".to_string()));
        assert!(args
            .typst_args
            .windows(2)
            .any(|pair| pair == ["--port", "3000"]));
    }

    #[test]
    fn html_watch_rejects_serve_for_a_single_file() {
        let mut args = watch_args(PathBuf::from("missing.typ"), Some(WatchFormat::Html));
        args.serve = true;

        let err = handle_watch(args).unwrap_err().to_string();

        assert!(err.contains("--serve"), "{err}");
        assert!(err.contains("website directory"), "{err}");
    }

    #[test]
    fn eval_only_watch_rejects_render_options() {
        let mut args = watch_args(PathBuf::from("paper.typ"), Some(WatchFormat::Pdf));
        args.eval_only = true;

        let err = validate_eval_only_watch_flags(&args)
            .unwrap_err()
            .to_string();

        assert!(err.contains("--format"), "{err}");
        assert!(err.contains("--eval-only"), "{err}");
    }

    #[test]
    fn eval_only_watch_accepts_computational_options() {
        let mut args = watch_args(PathBuf::from("paper.typ"), None);
        args.eval_only = true;
        args.common.timeout = Some(30);
        args.common.sets = vec!["store.seed=42".to_string()];

        validate_eval_only_watch_flags(&args).unwrap();
    }

    fn watch_args(input: PathBuf, format: Option<WatchFormat>) -> WatchArgs {
        WatchArgs {
            input,
            output: None,
            format,
            eval_only: false,
            serve: false,
            open: false,
            host: "127.0.0.1".to_string(),
            port: None,
            common: CommonArgs {
                config: None,
                root: None,
                execute_dir: None,
                quiet: true,
                timeout: None,
                sets: Vec::new(),
                keep_intermediates: false,
                strict: false,
            },
            typst_args: Vec::new(),
        }
    }
}
