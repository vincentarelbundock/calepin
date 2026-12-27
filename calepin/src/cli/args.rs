use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

/// Global quiet flag, set once from CLI args and readable anywhere.
pub static QUIET: AtomicBool = AtomicBool::new(false);

pub fn set_quiet(q: bool) {
    QUIET.store(q, Ordering::Relaxed);
}

pub fn is_quiet() -> bool {
    QUIET.load(Ordering::Relaxed)
}

/// Global strict flag, set once from CLI args (or `CALEPIN_STRICT=1`) and
/// readable anywhere. When set, degraded-execution paths that would
/// otherwise only print a warning turn into hard errors.
pub static STRICT: AtomicBool = AtomicBool::new(false);

pub fn set_strict(s: bool) {
    STRICT.store(s, Ordering::Relaxed);
}

pub fn is_strict() -> bool {
    STRICT.load(Ordering::Relaxed) || std::env::var("CALEPIN_STRICT").as_deref() == Ok("1")
}

#[derive(Parser, Debug)]
#[command(
    name = "calepin",
    about = "Preprocess Typst documents with executable code chunks",
    version,
    disable_version_flag = true,
    arg_required_else_help = true
)]
#[command(arg(clap::Arg::new("version")
    .short('v')
    .long("version")
    .action(clap::ArgAction::Version)
    .help("Print version")
))]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Create a notebook file, website scaffold, or ejected theme
    New(NewArgs),

    /// Check Calepin's local runtime environment and local links
    Health(HealthArgs),

    /// Preprocess, then invoke typst compile
    Compile(CompileArgs),

    /// Export a current notebook, including hidden outputs and store values, without running code
    Export(ExportArgs),

    /// Watch and preprocess, optionally delegating rendering to typst watch
    Watch(WatchArgs),

    /// Serve static files locally
    Serve(ServeArgs),

    /// Update Calepin using the official installer updater
    Update,

    /// Remove `.calepin` directories and generated artifacts
    Clean(CleanArgs),
}

#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompileFormat {
    Pdf,
    Png,
    Svg,
    Html,
    Script,
}

#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchFormat {
    Pdf,
    Png,
    Svg,
    Html,
}

impl CompileFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Png => "png",
            Self::Svg => "svg",
            Self::Html => "html",
            Self::Script => "script",
        }
    }
}

#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewTheme {
    Calepin,
    Academic,
}

impl NewTheme {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Calepin => "calepin",
            Self::Academic => "academic",
        }
    }
}

#[derive(clap::Args, Debug, Clone)]
#[command(
    arg_required_else_help = true,
    after_help = "Examples:\n  calepin new paper.typ\n  calepin new website\n  calepin new website --theme academic\n  calepin new theme\n  calepin new theme --theme academic\n  calepin new theme themes/my-theme"
)]
pub struct NewArgs {
    /// What to create: a .typ notebook path, `website`, or `theme`
    #[arg(value_name = "PATH|website|theme")]
    pub path: PathBuf,

    /// Built-in theme to use when creating a website scaffold or ejected theme
    #[arg(long, value_enum)]
    pub theme: Option<NewTheme>,

    /// Destination directory when creating a website scaffold or ejected theme
    #[arg(value_name = "DIR")]
    pub output: Option<PathBuf>,

    /// Overwrite the file if it already exists
    #[arg(short, long)]
    pub force: bool,
}

#[derive(clap::Args, Debug, Clone)]
pub struct HealthArgs {
    /// Path to project config TOML
    #[arg(long)]
    pub config: Option<PathBuf>,

    /// Maximum recursion depth when searching for links
    #[arg(short = 'd', long)]
    pub depth: Option<usize>,

    /// Print machine-readable JSON
    #[arg(long)]
    pub json: bool,

    /// Exit with an error when warnings are present
    #[arg(long)]
    pub strict: bool,

    /// Also check external links
    #[arg(long)]
    pub check_external_links: bool,
}

#[derive(clap::Args, Debug, Clone)]
#[command(arg_required_else_help = true)]
pub struct CompileArgs {
    /// Input .typ file, or a website source directory containing calepin.toml
    pub input: PathBuf,

    /// Output file path, or website output directory when INPUT is a directory
    pub output: Option<PathBuf>,

    /// Output format, including source-code script extraction
    #[arg(long, value_enum)]
    pub format: Option<CompileFormat>,

    /// Minify HTML output after theming and asset processing
    #[arg(long)]
    pub minify: bool,

    /// Re-execute all code chunks even when cached results are up to date
    #[arg(short, long)]
    pub force: bool,

    #[command(flatten)]
    pub common: CommonArgs,

    /// Arguments forwarded to typst compile after `--`
    #[arg(last = true, allow_hyphen_values = true)]
    pub typst_args: Vec<String>,
}

#[derive(clap::Args, Debug, Clone)]
pub struct ExportArgs {
    /// Input .typ document previously compiled by Calepin
    pub input: PathBuf,
    /// Destination .ipynb file (defaults to the input with a .ipynb extension)
    #[arg(short, long)]
    pub output: Option<PathBuf>,
    /// Replace an existing output notebook
    #[arg(short, long)]
    pub force: bool,
    #[command(flatten)]
    pub common: CommonArgs,

    /// Typst arguments the document was compiled with, after `--`
    #[arg(last = true, allow_hyphen_values = true)]
    pub typst_args: Vec<String>,
}

#[derive(clap::Args, Debug, Clone)]
#[command(arg_required_else_help = true)]
pub struct WatchArgs {
    /// Input .typ file, or a website source directory containing calepin.toml
    pub input: PathBuf,

    /// Output file path, or website output directory when INPUT is a directory
    pub output: Option<PathBuf>,

    /// Output format passed to typst watch
    #[arg(long, value_enum)]
    pub format: Option<WatchFormat>,

    /// Evaluate changed chunks and refresh artifacts without starting typst watch
    #[arg(long)]
    pub eval_only: bool,

    /// Serve the website while watching a directory
    #[arg(long)]
    pub serve: bool,

    /// Open the served website in the default browser
    #[arg(long)]
    pub open: bool,

    /// Interface to bind when serving a watched website
    #[arg(long, default_value = "127.0.0.1")]
    pub host: String,

    /// Port to bind when serving a watched website (default: first free port from 8000)
    #[arg(long)]
    pub port: Option<u16>,

    #[command(flatten)]
    pub common: CommonArgs,

    /// Arguments forwarded to typst watch after `--`
    #[arg(last = true, allow_hyphen_values = true)]
    pub typst_args: Vec<String>,
}

#[derive(clap::Args, Debug, Clone)]
#[command(arg_required_else_help = true)]
pub struct ServeArgs {
    /// Directory containing static files to serve
    pub dir: PathBuf,

    /// Interface to bind
    #[arg(long, default_value = "127.0.0.1")]
    pub host: String,

    /// Port to bind (default: first free port from 8000)
    #[arg(short, long)]
    pub port: Option<u16>,

    /// Open the website in the default browser
    #[arg(long)]
    pub open: bool,
}

#[derive(clap::Args, Debug, Clone)]
pub struct CleanArgs {
    /// Directory to search for Calepin artifacts (default: current directory)
    #[arg(value_name = "DIR")]
    pub dir: Option<PathBuf>,

    /// Maximum recursion depth when searching for `.calepin` directories
    #[arg(short, long)]
    pub depth: Option<usize>,

    /// Skip interactive confirmation and delete immediately
    #[arg(short, long)]
    pub yes: bool,
}

#[derive(clap::Args, Debug, Clone)]
pub struct CommonArgs {
    /// Path to project config TOML
    #[arg(long)]
    pub config: Option<PathBuf>,

    /// Project root for a single notebook: where `/`-paths resolve, how far
    /// up imports may reach, and where `.calepin/` lives (default: the
    /// notebook's folder). Does not change where code runs; see
    /// `--execute-dir`.
    #[arg(long, value_name = "DIR")]
    pub root: Option<PathBuf>,

    /// Directory that R, Python, and Jupyter chunks run in (default: each
    /// notebook's folder). Overrides the `execute-dir` config key.
    #[arg(long, value_name = "DIR")]
    pub execute_dir: Option<PathBuf>,

    /// Quiet mode
    #[arg(short, long)]
    pub quiet: bool,

    /// Per-chunk timeout in seconds
    #[arg(long)]
    pub timeout: Option<u64>,

    /// Override a Calepin config value as `key=value` (repeatable).
    ///
    /// Uses dotted paths for nested config, such as `theme=./theme`,
    /// `store.region=CA`, or `toc.enabled=false`.
    #[arg(long = "set", value_name = "KEY=VALUE")]
    pub sets: Vec<String>,

    /// Keep the generated Typst files staged beside each document.
    ///
    /// Calepin renders a generated entry file that carries the document body.
    /// It is normally removed once the render succeeds; keep it to inspect the
    /// exact source Typst saw.
    #[arg(long)]
    pub keep_intermediates: bool,

    /// Fail instead of warning when a chunk cannot run (missing engine or
    /// kernel). Also honored via `CALEPIN_STRICT=1`.
    #[arg(long)]
    pub strict: bool,
}

/// Print a yellow warning to stderr.
macro_rules! cwarn {
    ($($arg:tt)*) => {
        eprint!("\x1b[33mWarning:\x1b[0m ");
        eprintln!($($arg)*);
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn test_health_args() {
        let cli = Cli::try_parse_from([
            "calepin",
            "health",
            "--config",
            "config.toml",
            "--json",
            "--strict",
            "--check-external-links",
        ])
        .unwrap();

        match cli.command {
            Command::Health(args) => {
                assert_eq!(args.config, Some(PathBuf::from("config.toml")));
                assert_eq!(args.depth, None);
                assert!(args.json);
                assert!(args.strict);
                assert!(args.check_external_links);
            }
            other => panic!("expected health command, got {other:?}"),
        }
    }

    #[test]
    fn test_health_args_depth() {
        let cli = Cli::try_parse_from(["calepin", "health", "--depth", "2"]).unwrap();

        match cli.command {
            Command::Health(args) => assert_eq!(args.depth, Some(2)),
            other => panic!("expected health command, got {other:?}"),
        }
    }

    #[test]
    fn test_typst_compile_args() {
        let cli = Cli::try_parse_from([
            "calepin",
            "compile",
            "paper.typ",
            "paper.pdf",
            "--",
            "--font-path",
            "fonts",
            "--input",
            "theme=dark",
        ])
        .unwrap();

        match cli.command {
            Command::Compile(args) => {
                assert_eq!(args.input, PathBuf::from("paper.typ"));
                assert_eq!(args.output, Some(PathBuf::from("paper.pdf")));
                assert_eq!(
                    args.typst_args,
                    vec!["--font-path", "fonts", "--input", "theme=dark"]
                );
            }
            other => panic!("expected compile command, got {other:?}"),
        }
    }

    #[test]
    fn typst_args_after_separator_do_not_fill_missing_output() {
        let cli = Cli::try_parse_from([
            "calepin",
            "compile",
            "paper.typ",
            "--format",
            "pdf",
            "--",
            "--font-path",
            ".",
        ])
        .unwrap();
        match cli.command {
            Command::Compile(args) => {
                assert_eq!(args.output, None);
                assert_eq!(args.typst_args, vec!["--font-path", "."]);
            }
            other => panic!("expected compile command, got {other:?}"),
        }

        let cli = Cli::try_parse_from(["calepin", "watch", "paper.typ", "--", "--font-path", "."])
            .unwrap();
        match cli.command {
            Command::Watch(args) => {
                assert_eq!(args.output, None);
                assert_eq!(args.typst_args, vec!["--font-path", "."]);
            }
            other => panic!("expected watch command, got {other:?}"),
        }
    }

    #[test]
    fn test_new_website_with_output_from_positional_arg() {
        let cli = Cli::try_parse_from(["calepin", "new", "website", "my_site"]).unwrap();

        match cli.command {
            Command::New(args) => {
                assert_eq!(args.path, PathBuf::from("website"));
                assert_eq!(args.output, Some(PathBuf::from("my_site")));
            }
            other => panic!("expected new command, got {other:?}"),
        }
    }

    #[test]
    fn test_typst_compile_args_minify() {
        let cli = Cli::try_parse_from([
            "calepin",
            "compile",
            "paper.typ",
            "--format",
            "html",
            "--minify",
        ])
        .unwrap();

        match cli.command {
            Command::Compile(args) => {
                assert!(args.minify);
            }
            other => panic!("expected compile command, got {other:?}"),
        }
    }

    #[test]
    fn test_typst_compile_script_format() {
        let cli = Cli::try_parse_from([
            "calepin",
            "compile",
            "paper.typ",
            "scripts/paper.{ext}",
            "--format",
            "script",
        ])
        .unwrap();

        match cli.command {
            Command::Compile(args) => {
                assert_eq!(args.format, Some(CompileFormat::Script));
                assert_eq!(args.output, Some(PathBuf::from("scripts/paper.{ext}")));
            }
            other => panic!("expected compile command, got {other:?}"),
        }
    }

    #[test]
    fn test_typst_compile_rejects_template_alias() {
        let err = Cli::try_parse_from([
            "calepin",
            "compile",
            "paper.typ",
            "--format",
            "html",
            "--template",
            "calepin",
        ])
        .unwrap_err();

        assert!(err.to_string().contains("--template"), "{err}");
    }

    #[test]
    fn test_compile_set_overrides() {
        let cli = Cli::try_parse_from([
            "calepin",
            "compile",
            "paper.typ",
            "--set",
            "store.region=NY",
            "--set",
            "store.min_count=25",
        ])
        .unwrap();

        match cli.command {
            Command::Compile(args) => {
                assert_eq!(
                    args.common.sets,
                    vec!["store.region=NY", "store.min_count=25"]
                );
            }
            other => panic!("expected compile command, got {other:?}"),
        }
    }

    #[test]
    fn test_watch_set_overrides() {
        let cli = Cli::try_parse_from(["calepin", "watch", "paper.typ", "--set", "theme=academic"])
            .unwrap();
        match cli.command {
            Command::Watch(args) => {
                assert_eq!(args.common.sets, vec!["theme=academic"]);
            }
            other => panic!("expected watch command, got {other:?}"),
        }
    }

    #[test]
    fn test_typst_watch_args() {
        let cli = Cli::try_parse_from([
            "calepin",
            "watch",
            "paper.typ",
            "out/paper.html",
            "--format",
            "html",
            "--quiet",
            "--timeout",
            "42",
            "--",
            "--font-path",
            "fonts",
        ])
        .unwrap();

        match cli.command {
            Command::Watch(args) => {
                assert_eq!(args.input, PathBuf::from("paper.typ"));
                assert_eq!(args.output, Some(PathBuf::from("out/paper.html")));
                assert_eq!(args.format, Some(WatchFormat::Html));
                assert!(!args.eval_only);
                assert!(!args.serve);
                assert!(!args.open);
                assert!(args.common.quiet);
                assert_eq!(args.common.timeout, Some(42));
                assert_eq!(args.typst_args, vec!["--font-path", "fonts"]);
            }
            other => panic!("expected watch command, got {other:?}"),
        }
    }

    #[test]
    fn test_typst_watch_rejects_script_format() {
        let error = Cli::try_parse_from(["calepin", "watch", "paper.typ", "--format", "script"])
            .unwrap_err();

        assert!(error.to_string().contains("invalid value 'script'"));
    }

    #[test]
    fn test_typst_watch_eval_only_args() {
        let cli = Cli::try_parse_from(["calepin", "watch", "paper.typ", "--eval-only", "--quiet"])
            .unwrap();

        match cli.command {
            Command::Watch(args) => {
                assert_eq!(args.input, PathBuf::from("paper.typ"));
                assert!(args.eval_only);
                assert!(args.common.quiet);
            }
            other => panic!("expected watch command, got {other:?}"),
        }
    }

    #[test]
    fn test_watch_website_serve_args() {
        let cli = Cli::try_parse_from([
            "calepin",
            "watch",
            "docs",
            "--config",
            "project.toml",
            "--serve",
            "--open",
            "--host",
            "0.0.0.0",
            "--port",
            "3000",
        ])
        .unwrap();

        match cli.command {
            Command::Watch(args) => {
                assert_eq!(args.input, PathBuf::from("docs"));
                assert_eq!(args.common.config, Some(PathBuf::from("project.toml")));
                assert!(args.serve);
                assert!(args.open);
                assert_eq!(args.host, "0.0.0.0");
                assert_eq!(args.port, Some(3000));
            }
            other => panic!("expected watch command, got {other:?}"),
        }
    }

    #[test]
    fn test_serve_args() {
        let cli = Cli::try_parse_from([
            "calepin", "serve", "docs", "--host", "0.0.0.0", "--port", "3000", "--open",
        ])
        .unwrap();

        match cli.command {
            Command::Serve(args) => {
                assert_eq!(args.dir, PathBuf::from("docs"));
                assert_eq!(args.host, "0.0.0.0");
                assert_eq!(args.port, Some(3000));
                assert!(args.open);
            }
            other => panic!("expected serve command, got {other:?}"),
        }
    }

    #[test]
    fn test_stop_subcommand_is_not_supported() {
        let error = Cli::try_parse_from(["calepin", "stop"]).unwrap_err();
        assert_eq!(error.kind(), clap::error::ErrorKind::InvalidSubcommand);
    }

    #[test]
    fn test_clean_args_depth() {
        let cli = Cli::try_parse_from(["calepin", "clean", "--depth", "3", "--yes"]).unwrap();

        match cli.command {
            Command::Clean(args) => {
                assert_eq!(args.depth, Some(3));
                assert!(args.yes);
            }
            other => panic!("expected clean command, got {other:?}"),
        }
    }

    #[test]
    fn test_clean_args_dir() {
        let cli = Cli::try_parse_from(["calepin", "clean", "projects/paper", "--yes"]).unwrap();

        match cli.command {
            Command::Clean(args) => {
                assert_eq!(args.dir, Some(PathBuf::from("projects/paper")));
                assert!(args.yes);
            }
            other => panic!("expected clean command, got {other:?}"),
        }

        let cli = Cli::try_parse_from(["calepin", "clean", "--yes"]).unwrap();
        match cli.command {
            Command::Clean(args) => assert_eq!(args.dir, None),
            other => panic!("expected clean command, got {other:?}"),
        }
    }

    #[test]
    fn test_compile_args_force() {
        let cli = Cli::try_parse_from(["calepin", "compile", "--force", "paper.typ"]).unwrap();

        match cli.command {
            Command::Compile(args) => assert!(args.force),
            other => panic!("expected compile command, got {other:?}"),
        }

        let cli = Cli::try_parse_from(["calepin", "compile", "paper.typ"]).unwrap();
        match cli.command {
            Command::Compile(args) => assert!(!args.force),
            other => panic!("expected compile command, got {other:?}"),
        }
    }

    #[test]
    fn test_new_args() {
        let cli = Cli::try_parse_from(["calepin", "new", "paper.typ", "--force"]).unwrap();

        match cli.command {
            Command::New(args) => {
                assert_eq!(args.path, PathBuf::from("paper.typ"));
                assert_eq!(args.output, None);
                assert!(args.force);
            }
            other => panic!("expected new command, got {other:?}"),
        }
    }

    #[test]
    fn test_new_website_args() {
        let cli = Cli::try_parse_from(["calepin", "new", "website", "--force"]).unwrap();

        match cli.command {
            Command::New(args) => {
                assert_eq!(args.path, PathBuf::from("website"));
                assert_eq!(args.output, None);
                assert!(args.force);
            }
            other => panic!("expected new command, got {other:?}"),
        }
    }

    #[test]
    fn test_new_website_output_args() {
        let cli = Cli::try_parse_from(["calepin", "new", "website", "site", "--force"]).unwrap();

        match cli.command {
            Command::New(args) => {
                assert_eq!(args.path, PathBuf::from("website"));
                assert_eq!(args.output, Some(PathBuf::from("site")));
                assert!(args.force);
            }
            other => panic!("expected new command, got {other:?}"),
        }
    }

    #[test]
    fn test_new_website_theme_arg() {
        let cli = Cli::try_parse_from(["calepin", "new", "website", "site", "--theme", "academic"])
            .unwrap();

        match cli.command {
            Command::New(args) => {
                assert_eq!(args.path, PathBuf::from("website"));
                assert_eq!(args.output, Some(PathBuf::from("site")));
                assert_eq!(args.theme, Some(NewTheme::Academic));
            }
            other => panic!("expected new command, got {other:?}"),
        }
    }

    #[test]
    fn test_new_theme_theme_arg() {
        let cli = Cli::try_parse_from(["calepin", "new", "theme", "--theme", "academic"]).unwrap();

        match cli.command {
            Command::New(args) => {
                assert_eq!(args.path, PathBuf::from("theme"));
                assert_eq!(args.output, None);
                assert_eq!(args.theme, Some(NewTheme::Academic));
            }
            other => panic!("expected new command, got {other:?}"),
        }
    }

    #[test]
    fn test_executable_path_flags_removed() {
        for flag in ["--typst", "--rscript", "--python"] {
            let err = Cli::try_parse_from(["calepin", "compile", "paper.typ", flag, "custom"])
                .unwrap_err();
            assert_eq!(err.kind(), clap::error::ErrorKind::UnknownArgument);
        }
    }
}
