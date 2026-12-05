use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use serde::Deserialize;

use crate::utils::path::{absolutize_from, expand_home, is_path_like, normalize_path};
#[cfg(windows)]
use crate::utils::process;
use crate::utils::tools;

pub const PYTHON_EXECUTABLE_ENV_VAR: &str = "CALEPIN_PYTHON";
#[cfg(windows)]
pub const PROJECT_VENV_PYTHON_RELATIVE_PATH: &str = ".venv/Scripts/python.exe";
#[cfg(not(windows))]
pub const PROJECT_VENV_PYTHON_RELATIVE_PATH: &str = ".venv/bin/python";

/// Site-wide or per-page on-page table-of-contents settings (HTML website
/// builds only). Fields are independently optional so a page can override one
/// and inherit the others from `calepin.toml` or their built-in defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct TocConfig {
    pub enabled: Option<bool>,
    pub depth: Option<usize>,
    pub floating: Option<bool>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CalepinConfig {
    pub executables: ExecutablePaths,
    pub config_dir: PathBuf,
    pub theme: Option<String>,
    pub store: BTreeMap<String, toml::Value>,
    /// Directory (relative to project root) for generated Calepin assets.
    /// `None` means the built-in default `.calepin`.
    pub asset_dir: Option<PathBuf>,
    /// Directory that code chunks run in, resolved from `config_dir`. `None`
    /// means each notebook's own directory.
    pub execute_dir: Option<PathBuf>,
    pub toc: TocConfig,
    /// `.tmTheme` files for syntax colors, resolved from `config_dir`. They
    /// drive both targets: the CSS variables behind HTML's light/dark classes,
    /// and the palette paged code is painted with.
    pub highlight_light: Option<PathBuf>,
    pub highlight_dark: Option<PathBuf>,
}

impl CalepinConfig {
    pub fn load(root: &Path, config_path: Option<&Path>) -> Result<Self> {
        Self::load_with_overrides(root, config_path, &[])
    }

    pub fn load_with_overrides(
        root: &Path,
        config_path: Option<&Path>,
        overrides: &[String],
    ) -> Result<Self> {
        let Some(path) = config_path else {
            let mut value = toml::Value::Table(toml::map::Map::new());
            apply_config_overrides(&mut value, overrides)?;
            return Self::from_value(root, root, value, "CLI overrides");
        };
        let path = resolve_config_path(path)?;
        if !path.exists() {
            return Err(anyhow!("config file not found: {}", path.display()));
        }
        if !is_toml_file(&path) {
            return Err(anyhow!(
                "config file must be a .toml file: {}",
                path.display()
            ));
        }
        let contents = std::fs::read_to_string(&path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        let mut raw_value: toml::Value = toml::from_str(&contents)
            .with_context(|| format!("failed to parse {}", path.display()))?;
        apply_config_overrides(&mut raw_value, overrides)?;
        let config_dir = path.parent().unwrap_or(root).to_path_buf();
        Self::from_value(root, &config_dir, raw_value, &path.display().to_string())
    }

    fn from_value(
        root: &Path,
        config_dir: &Path,
        raw_value: toml::Value,
        source: &str,
    ) -> Result<Self> {
        reject_removed_asset_dir_keys(&raw_value)?;
        reject_removed_styles_key(&raw_value)?;
        reject_disallowed_config_keys(&raw_value)?;
        reject_non_table_store(&raw_value)?;
        let raw: RawCalepinConfig = raw_value
            .try_into()
            .with_context(|| format!("failed to parse {source}"))?;
        let asset_dir = resolve_asset_dir(raw.asset_dir)?;
        let toc = validate_toc_config(raw.toc)?;
        Ok(Self {
            executables: ExecutablePaths::from_raw(root, config_dir, raw.executables),
            config_dir: config_dir.to_path_buf(),
            theme: raw.theme,
            store: raw.store,
            asset_dir,
            execute_dir: raw.execute_dir.map(|dir| config_dir.join(expand_home(dir))),
            toc,
            highlight_light: raw.highlight_light,
            highlight_dark: raw.highlight_dark,
        })
    }

    pub fn theme_selection(&self) -> Result<Option<crate::theme::ThemeSelection>> {
        match &self.theme {
            None => Ok(None),
            Some(value) => Ok(Some(crate::theme::ThemeSelection::parse(
                value,
                &self.config_dir,
            )?)),
        }
    }
}

pub fn apply_config_overrides(value: &mut toml::Value, overrides: &[String]) -> Result<()> {
    for override_entry in overrides {
        apply_config_override(value, override_entry)?;
    }
    Ok(())
}

pub fn apply_store_overrides(
    store: &mut serde_json::Map<String, serde_json::Value>,
    overrides: &[String],
) -> Result<()> {
    for entry in overrides {
        let Some((raw_path, raw_value)) = entry.split_once('=') else {
            continue;
        };
        let path = parse_override_path(raw_path)?;
        if path.first() != Some(&"store") {
            continue;
        }
        let value = serde_json::to_value(parse_override_value(raw_value.trim()))?;
        insert_store_override(store, &path[1..], value, entry)?;
    }
    Ok(())
}

fn insert_store_override(
    store: &mut serde_json::Map<String, serde_json::Value>,
    path: &[&str],
    value: serde_json::Value,
    original_entry: &str,
) -> Result<()> {
    if path.is_empty() {
        let serde_json::Value::Object(replacement) = value else {
            return Err(anyhow!("invalid --set `store`: expected a table"));
        };
        *store = replacement;
        return Ok(());
    }

    let mut table = store;
    for key in &path[..path.len() - 1] {
        let entry = table
            .entry((*key).to_string())
            .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
        let serde_json::Value::Object(nested) = entry else {
            return Err(anyhow!(
                "invalid --set `{original_entry}`: `{key}` is already a non-table value"
            ));
        };
        table = nested;
    }
    table.insert(
        path.last()
            .expect("store override path is non-empty")
            .to_string(),
        value,
    );
    Ok(())
}

fn apply_config_override(value: &mut toml::Value, entry: &str) -> Result<()> {
    let (raw_path, raw_value) = entry
        .split_once('=')
        .ok_or_else(|| anyhow!("invalid --set `{entry}` (expected `key=value`)"))?;
    let path = parse_override_path(raw_path)?;
    let override_value = parse_override_value(raw_value.trim());
    insert_override_value(value, path, override_value, entry)
}

fn parse_override_path(raw_path: &str) -> Result<Vec<&str>> {
    let parts: Vec<&str> = raw_path
        .split('.')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    if parts.is_empty() {
        return Err(anyhow!("invalid --set `{raw_path}` (empty key)"));
    }
    validate_override_root(parts[0])?;
    Ok(parts)
}

fn validate_override_root(root: &str) -> Result<()> {
    const ALLOWED_ROOTS: &[&str] = &[
        "asset-dir",
        "base-url",
        "base_url",
        "default-language",
        "default_language",
        "description",
        "executables",
        "execute-dir",
        "favicon",
        "feeds",
        "footer",
        "generate-feeds",
        "generate_feeds",
        "highlight-dark",
        "highlight-light",
        "image",
        "languages",
        "logo",
        "logo-alt",
        "logo_alt",
        "menus",
        "minify",
        "output",
        "output-dir",
        "pages",
        "pdf",
        "robots",
        "search",
        "sidebar",
        "static",
        "theme",
        "theme-color",
        "theme_color",
        "title",
        "toc",
        "store",
        "typ",
    ];
    if ALLOWED_ROOTS.contains(&root) {
        return Ok(());
    }
    Err(anyhow!("unknown config key `{root}` in --set override"))
}

fn parse_override_value(raw_value: &str) -> toml::Value {
    toml::from_str::<toml::Value>(&format!("value = {raw_value}"))
        .ok()
        .and_then(|value| value.get("value").cloned())
        .unwrap_or_else(|| toml::Value::String(raw_value.to_string()))
}

fn insert_override_value(
    root: &mut toml::Value,
    path: Vec<&str>,
    value: toml::Value,
    original_entry: &str,
) -> Result<()> {
    if !root.is_table() {
        *root = toml::Value::Table(toml::map::Map::new());
    }
    let mut table = root.as_table_mut().expect("root was forced to table");
    for key in &path[..path.len() - 1] {
        let entry = table
            .entry((*key).to_string())
            .or_insert_with(|| toml::Value::Table(toml::map::Map::new()));
        if !entry.is_table() {
            return Err(anyhow!(
                "invalid --set `{original_entry}`: `{key}` is already a non-table value"
            ));
        }
        table = entry.as_table_mut().expect("entry was checked as table");
    }
    let leaf = path.last().expect("path is non-empty");
    table.insert((*leaf).to_string(), value);
    Ok(())
}

fn resolve_config_path(path: &Path) -> Result<PathBuf> {
    Ok(absolutize_from(&std::env::current_dir()?, path))
}

fn is_toml_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("toml"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutablePaths {
    pub typst: PathBuf,
    pub rscript: PathBuf,
    pub python: PathBuf,
    pub mmdc: PathBuf,
    pub dot: PathBuf,
    pub tectonic: PathBuf,
    pub dvisvgm: PathBuf,
    pub pdf2svg: PathBuf,
    pub d2: PathBuf,
    pub chrome: Option<PathBuf>,
}

impl ExecutablePaths {
    pub fn defaults() -> Self {
        Self {
            typst: PathBuf::from("typst"),
            rscript: PathBuf::from(tools::RSCRIPT.cmd),
            python: PathBuf::from(tools::PYTHON.cmd),
            mmdc: PathBuf::from(tools::MMDC.cmd),
            dot: PathBuf::from(tools::DOT.cmd),
            tectonic: PathBuf::from(tools::TECTONIC.cmd),
            dvisvgm: PathBuf::from(tools::DVISVGM.cmd),
            pdf2svg: PathBuf::from(tools::PDF2SVG.cmd),
            d2: PathBuf::from(tools::D2.cmd),
            chrome: None,
        }
    }

    fn from_raw(project_root: &Path, config_dir: &Path, raw: RawExecutablePaths) -> Self {
        let defaults = Self::defaults();
        // The VS Code extension uses this as a process-local default for the
        // selected interpreter; an explicit project config still takes priority.
        let env_python = std::env::var_os(PYTHON_EXECUTABLE_ENV_VAR)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
        // Paths written in the config resolve against the config file's
        // directory. The env var and the autodetected project `.venv` are not
        // values from the file, so they stay relative to the project root.
        let python = match raw.python {
            Some(path) => resolve_tool_path(config_dir, path),
            None => env_python
                .or_else(|| project_venv_python(project_root))
                .map(|path| resolve_tool_path(project_root, path))
                .unwrap_or_else(default_python_executable),
        };
        Self {
            typst: tool_path(config_dir, raw.typst, defaults.typst),
            rscript: tool_path(config_dir, raw.rscript, defaults.rscript),
            python,
            mmdc: tool_path(config_dir, raw.mmdc, defaults.mmdc),
            dot: tool_path(config_dir, raw.dot, defaults.dot),
            tectonic: tool_path(config_dir, raw.tectonic, defaults.tectonic),
            dvisvgm: tool_path(config_dir, raw.dvisvgm, defaults.dvisvgm),
            pdf2svg: tool_path(config_dir, raw.pdf2svg, defaults.pdf2svg),
            d2: tool_path(config_dir, raw.d2, defaults.d2),
            chrome: raw.chrome.map(|path| resolve_tool_path(config_dir, path)),
        }
    }
}

/// `calepin.toml` is shared with `website::config::WebsiteConfig`, which is
/// parsed from the same file independently and also denies unknown fields.
/// Every website-only key therefore needs a placeholder field here (and vice
/// versa) so a key valid for one purpose does not get rejected as unknown
/// while being parsed for the other. Keep this list in sync with
/// `website/config.rs`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawCalepinConfig {
    #[serde(default)]
    executables: RawExecutablePaths,
    theme: Option<String>,
    store: BTreeMap<String, toml::Value>,
    #[serde(rename = "asset-dir")]
    asset_dir: Option<PathBuf>,
    #[serde(rename = "execute-dir")]
    execute_dir: Option<PathBuf>,
    #[serde(default)]
    toc: TocConfig,
    #[serde(rename = "highlight-light")]
    highlight_light: Option<PathBuf>,
    #[serde(rename = "highlight-dark")]
    highlight_dark: Option<PathBuf>,

    // Website-only keys, resolved by `WebsiteConfig` (website/config.rs), not
    // here. Kept only so `deny_unknown_fields` accepts them in a website
    // `calepin.toml`.
    #[serde(rename(deserialize = "default-language"), alias = "default_language")]
    _default_language: Option<toml::Value>,
    #[serde(rename = "languages")]
    _languages: Option<toml::Value>,
    #[serde(rename = "title")]
    _title: Option<toml::Value>,
    #[serde(rename = "description")]
    _description: Option<toml::Value>,
    #[serde(rename(deserialize = "base-url"), alias = "base_url")]
    _base_url: Option<toml::Value>,
    #[serde(rename = "logo")]
    _logo: Option<toml::Value>,
    #[serde(rename(deserialize = "logo-alt"), alias = "logo_alt")]
    _logo_alt: Option<toml::Value>,
    #[serde(rename = "favicon")]
    _favicon: Option<toml::Value>,
    #[serde(rename = "image")]
    _image: Option<toml::Value>,
    #[serde(rename(deserialize = "theme-color"), alias = "theme_color")]
    _theme_color: Option<toml::Value>,
    #[serde(rename(deserialize = "output-dir"), alias = "output")]
    _output_dir: Option<toml::Value>,
    #[serde(rename = "pdf")]
    _pdf: Option<toml::Value>,
    #[serde(rename = "typ")]
    _typ: Option<toml::Value>,
    #[serde(rename = "minify")]
    _minify: Option<toml::Value>,
    #[serde(rename = "search")]
    _search: Option<toml::Value>,
    #[serde(rename(deserialize = "generate-feeds"), alias = "generate_feeds")]
    _generate_feeds: Option<toml::Value>,
    #[serde(rename = "feeds")]
    _feeds: Option<toml::Value>,
    #[serde(rename = "robots")]
    _robots: Option<toml::Value>,
    #[serde(rename = "llms")]
    _llms: Option<toml::Value>,
    #[serde(rename = "pages")]
    _pages: Option<toml::Value>,
    #[serde(rename = "static")]
    _static_files: Option<toml::Value>,
    #[serde(rename = "menus")]
    _menus: Option<toml::Value>,
    #[serde(rename = "footer")]
    _footer: Option<toml::Value>,
    #[serde(rename = "sidebar")]
    _sidebar: Option<toml::Value>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct RawExecutablePaths {
    typst: Option<PathBuf>,
    rscript: Option<PathBuf>,
    python: Option<PathBuf>,
    mmdc: Option<PathBuf>,
    dot: Option<PathBuf>,
    tectonic: Option<PathBuf>,
    dvisvgm: Option<PathBuf>,
    pdf2svg: Option<PathBuf>,
    d2: Option<PathBuf>,
    chrome: Option<PathBuf>,
}

fn tool_path(root: &Path, value: Option<PathBuf>, default: PathBuf) -> PathBuf {
    value
        .map(|path| resolve_tool_path(root, path))
        .unwrap_or(default)
}

fn project_venv_python(root: &Path) -> Option<PathBuf> {
    let path = root.join(PROJECT_VENV_PYTHON_RELATIVE_PATH);
    path.is_file()
        .then(|| PathBuf::from(PROJECT_VENV_PYTHON_RELATIVE_PATH))
}

fn default_python_executable() -> PathBuf {
    #[cfg(windows)]
    {
        windows_default_python_executable().unwrap_or_else(|| PathBuf::from(tools::PYTHON.cmd))
    }
    #[cfg(not(windows))]
    {
        PathBuf::from(tools::PYTHON.cmd)
    }
}

#[cfg(windows)]
fn windows_default_python_executable() -> Option<PathBuf> {
    ["python", "py", "python3"]
        .into_iter()
        .map(PathBuf::from)
        .find(|program| process::python_interpreter_is_usable(program))
}

fn resolve_tool_path(root: &Path, path: PathBuf) -> PathBuf {
    let path = expand_home(path);
    if path.is_absolute() || !is_path_like(&path) {
        return path;
    }
    root.join(path)
}

fn reject_removed_asset_dir_keys(value: &toml::Value) -> Result<()> {
    let Some(table) = value.as_table() else {
        return Ok(());
    };
    for key in ["runtime-dir", "runtime_dir", "asset_dir"] {
        if table.contains_key(key) {
            return Err(anyhow!(
                "`{key}` is not a supported config key; use `asset-dir` instead"
            ));
        }
    }
    Ok(())
}

fn reject_removed_styles_key(value: &toml::Value) -> Result<()> {
    let Some(table) = value.as_table() else {
        return Ok(());
    };
    if table.contains_key("styles") {
        return Err(anyhow!(
            "`styles` is not a supported config key; customize CSS through a local theme with `extends`"
        ));
    }
    Ok(())
}

fn reject_non_table_store(value: &toml::Value) -> Result<()> {
    if let Some(store) = value.get("store") {
        if !store.is_table() {
            return Err(anyhow!("invalid type for `store`: expected a table"));
        }
    }
    if value.get("vars").is_some() {
        return Err(anyhow!("unknown config key `vars`; use `[store]`"));
    }
    Ok(())
}

fn reject_disallowed_config_keys(value: &toml::Value) -> Result<()> {
    if value.get("revealjs").is_some() {
        return Err(anyhow!("unknown field `revealjs`"));
    }
    Ok(())
}

pub const TOC_MIN_DEPTH: usize = 1;
pub const TOC_MAX_DEPTH: usize = 6;

fn validate_toc_config(toc: TocConfig) -> Result<TocConfig> {
    if let Some(depth) = toc.depth {
        if !(TOC_MIN_DEPTH..=TOC_MAX_DEPTH).contains(&depth) {
            return Err(anyhow!(
                "toc.depth must be between {TOC_MIN_DEPTH} and {TOC_MAX_DEPTH}, got {depth}"
            ));
        }
    }
    Ok(toc)
}

fn resolve_asset_dir(value: Option<PathBuf>) -> Result<Option<PathBuf>> {
    let Some(raw) = value else {
        return Ok(None);
    };
    let path = expand_home(raw);
    if path.as_os_str().is_empty() {
        return Err(anyhow!("asset-dir must not be empty"));
    }
    if path.is_absolute() {
        return Err(anyhow!(
            "asset-dir must be a relative path: {}",
            path.display()
        ));
    }
    if path.to_string_lossy().contains('\\') {
        return Err(anyhow!(
            "asset-dir must not contain '\\': {}",
            path.display()
        ));
    }
    if path.components().any(|component| {
        matches!(
            component,
            std::path::Component::ParentDir | std::path::Component::Prefix(_)
        )
    }) {
        return Err(anyhow!(
            "asset-dir must not include parent or drive path segments: {}",
            path.display()
        ));
    }

    let path = normalize_path(&path);
    if path.as_os_str().is_empty() {
        return Err(anyhow!("asset-dir must include at least one path segment"));
    }
    Ok(Some(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::testutil::{env_lock, EnvVarGuard};

    #[test]
    fn execute_dir_resolves_from_config_file_directory() {
        let temp = tempfile::tempdir().unwrap();
        let config_dir = temp.path().join("cfg");
        std::fs::create_dir_all(&config_dir).unwrap();
        let config_path = config_dir.join("calepin.toml");
        std::fs::write(&config_path, "execute-dir = \"../data\"\n").unwrap();

        let config = CalepinConfig::load(temp.path(), Some(&config_path)).unwrap();

        assert_eq!(config.execute_dir, Some(config_dir.join("../data")));
    }

    #[test]
    fn missing_config_uses_current_defaults() {
        let _env_lock = env_lock();
        let _env = EnvVarGuard::unset(PYTHON_EXECUTABLE_ENV_VAR);
        let dir = tempfile::tempdir().unwrap();
        let config = CalepinConfig::load(dir.path(), None).unwrap();

        assert_eq!(config.executables.typst, PathBuf::from("typst"));
        assert_eq!(config.executables.rscript, PathBuf::from("Rscript"));
        // Windows has no `python3` shim by convention, so the default is
        // whichever of `python`, `py` and `python3` actually runs there.
        if cfg!(windows) {
            let python = config.executables.python;
            assert!(
                ["python", "py", "python3"]
                    .iter()
                    .any(|candidate| python == PathBuf::from(candidate)),
                "unexpected Windows default python: {}",
                python.display()
            );
        } else {
            assert_eq!(config.executables.python, PathBuf::from("python3"));
        }
    }

    #[test]
    fn missing_config_uses_python_env_default() {
        let _env_lock = env_lock();
        let _env = EnvVarGuard::set(PYTHON_EXECUTABLE_ENV_VAR, "env-python");
        let dir = tempfile::tempdir().unwrap();
        let config = CalepinConfig::load(dir.path(), None).unwrap();

        assert_eq!(config.executables.python, PathBuf::from("env-python"));
    }

    #[test]
    fn missing_config_uses_project_venv_python() {
        let _env_lock = env_lock();
        let _env = EnvVarGuard::unset(PYTHON_EXECUTABLE_ENV_VAR);
        let dir = tempfile::tempdir().unwrap();
        let python = dir.path().join(PROJECT_VENV_PYTHON_RELATIVE_PATH);
        std::fs::create_dir_all(python.parent().unwrap()).unwrap();
        std::fs::write(&python, "").unwrap();

        let config = CalepinConfig::load(dir.path(), None).unwrap();

        assert_eq!(config.executables.python, python);
    }

    #[test]
    fn config_overrides_executable_paths() {
        let _env_lock = env_lock();
        let _env = EnvVarGuard::set(PYTHON_EXECUTABLE_ENV_VAR, "env-python");
        let dir = tempfile::tempdir().unwrap();
        let calepin_dir = dir.path().join(".calepin");
        std::fs::create_dir(&calepin_dir).unwrap();
        std::fs::write(
            calepin_dir.join("config.toml"),
            r#"[executables]
typst = "typst-dev"
python = ".venv/bin/python"
chrome = "tools/chrome"
"#,
        )
        .unwrap();

        let config =
            CalepinConfig::load(dir.path(), Some(&calepin_dir.join("config.toml"))).unwrap();

        // Path-like values resolve relative to the config file's directory.
        assert_eq!(config.executables.typst, PathBuf::from("typst-dev"));
        assert_eq!(
            config.executables.python,
            calepin_dir.join(".venv/bin/python")
        );
        assert_eq!(
            config.executables.chrome,
            Some(calepin_dir.join("tools/chrome"))
        );
        assert_eq!(config.asset_dir, None);
    }

    #[test]
    fn config_rejects_runtime_dir_key() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("calepin.toml"),
            "runtime-dir = \"_calepin\"",
        )
        .unwrap();

        let err = CalepinConfig::load(dir.path(), Some(&dir.path().join("calepin.toml")))
            .unwrap_err()
            .to_string();

        assert!(err.contains("runtime-dir"), "{err}");
        assert!(err.contains("asset-dir"), "{err}");
    }

    #[test]
    fn config_accepts_asset_dir() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("calepin.toml"), "asset-dir = \"_calepin\"").unwrap();

        let config =
            CalepinConfig::load(dir.path(), Some(&dir.path().join("calepin.toml"))).unwrap();

        assert_eq!(config.asset_dir, Some(PathBuf::from("_calepin")));
    }

    #[test]
    fn config_rejects_runtime_dir_underscore_key() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("calepin.toml"),
            "runtime_dir = \"_calepin\"",
        )
        .unwrap();

        let err = CalepinConfig::load(dir.path(), Some(&dir.path().join("calepin.toml")))
            .unwrap_err()
            .to_string();

        assert!(err.contains("runtime_dir"), "{err}");
        assert!(err.contains("asset-dir"), "{err}");
    }

    #[test]
    fn config_rejects_asset_dir_underscore_key() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("calepin.toml"), "asset_dir = \"_calepin\"").unwrap();

        let err = CalepinConfig::load(dir.path(), Some(&dir.path().join("calepin.toml")))
            .unwrap_err()
            .to_string();

        assert!(err.contains("asset_dir"), "{err}");
        assert!(err.contains("asset-dir"), "{err}");
    }

    #[test]
    fn config_asset_dir_validation_errors_use_public_key() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("calepin.toml"),
            r#"asset-dir = "../_calepin""#,
        )
        .unwrap();

        let err = CalepinConfig::load(dir.path(), Some(&dir.path().join("calepin.toml")))
            .unwrap_err()
            .to_string();

        assert!(err.contains("asset-dir"), "{err}");
        assert!(!err.contains("runtime-dir"), "{err}");
    }

    #[test]
    fn config_expands_home_in_executable_paths() {
        let _env_lock = env_lock();
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        std::fs::create_dir(&home).unwrap();
        let _home = EnvVarGuard::set("HOME", home.to_str().unwrap());
        let calepin_dir = dir.path().join(".calepin");
        std::fs::create_dir(&calepin_dir).unwrap();
        std::fs::write(
            calepin_dir.join("config.toml"),
            r#"[executables]
typst = "~/Downloads/typst"
"#,
        )
        .unwrap();

        let config =
            CalepinConfig::load(dir.path(), Some(&calepin_dir.join("config.toml"))).unwrap();

        assert_eq!(config.executables.typst, home.join("Downloads/typst"));
    }

    #[test]
    fn explicit_relative_config_path_resolves_from_current_directory() {
        let _env_lock = env_lock();
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        let docs = project.join("docs");
        std::fs::create_dir_all(&docs).unwrap();
        std::fs::write(
            project.join("project.toml"),
            r#"[executables]
typst = "typst-dev"
"#,
        )
        .unwrap();
        let previous = std::env::current_dir().unwrap();
        std::env::set_current_dir(&project).unwrap();

        let config = CalepinConfig::load(&docs, Some(Path::new("project.toml")));

        std::env::set_current_dir(previous).unwrap();
        let config = config.unwrap();

        assert_eq!(config.executables.typst, PathBuf::from("typst-dev"));
    }

    #[test]
    fn config_rejects_removed_styles_key() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("calepin.toml"),
            r#"
theme = "academic"
styles = ["styles/site.css"]
"#,
        )
        .unwrap();

        let err = CalepinConfig::load(dir.path(), Some(&dir.path().join("calepin.toml")))
            .unwrap_err()
            .to_string();

        assert!(
            err.contains("`styles` is not a supported config key"),
            "{err}"
        );
        assert!(err.contains("local theme"), "{err}");
    }

    #[test]
    fn config_theme_resolves_relative_to_config_file() {
        let dir = tempfile::tempdir().unwrap();
        let config_dir = dir.path().join("project");
        let theme_dir = config_dir.join("themes/local");
        std::fs::create_dir_all(theme_dir.join("layouts")).unwrap();
        std::fs::write(theme_dir.join("layouts/document.html"), "{{ body }}").unwrap();
        std::fs::write(config_dir.join("calepin.toml"), r#"theme = "themes/local""#).unwrap();

        let config =
            CalepinConfig::load(dir.path(), Some(&config_dir.join("calepin.toml"))).unwrap();

        assert_eq!(
            config.theme_selection().unwrap(),
            Some(crate::theme::ThemeSelection::Dir(theme_dir))
        );
    }

    #[test]
    fn config_theme_typst_selects_raw_typst_output() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("calepin.toml"), r#"theme = "typst""#).unwrap();

        let config =
            CalepinConfig::load(dir.path(), Some(&dir.path().join("calepin.toml"))).unwrap();

        assert_eq!(
            config.theme_selection().unwrap(),
            Some(crate::theme::ThemeSelection::Typst)
        );
    }

    #[test]
    fn config_theme_rejects_boolean_values() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("calepin.toml"), "theme = false").unwrap();

        let err = CalepinConfig::load(dir.path(), Some(&dir.path().join("calepin.toml")))
            .unwrap_err()
            .to_string();

        assert!(err.contains("failed to parse"), "{err}");
    }

    #[test]
    fn config_path_must_be_toml() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("paper.typ");
        std::fs::write(&input, "#let setup = (:)\n").unwrap();

        let err = CalepinConfig::load(dir.path(), Some(&input))
            .unwrap_err()
            .to_string();

        assert!(err.contains("config file must be a .toml file"), "{err}");
        assert!(err.contains("paper.typ"), "{err}");
    }

    #[test]
    fn config_parses_custom_store() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("calepin.toml"),
            r#"[store]
course = "Econ 101"
semester = "Fall 2026"
credits = 3
"#,
        )
        .unwrap();

        let config =
            CalepinConfig::load(dir.path(), Some(&dir.path().join("calepin.toml"))).unwrap();

        assert_eq!(
            config.store.get("course"),
            Some(&toml::Value::String("Econ 101".to_string()))
        );
        assert_eq!(
            config.store.get("semester"),
            Some(&toml::Value::String("Fall 2026".to_string()))
        );
        assert_eq!(config.store.get("credits"), Some(&toml::Value::Integer(3)));
    }

    #[test]
    fn config_set_overrides_patch_dotted_paths() {
        let dir = tempfile::tempdir().unwrap();

        let config = CalepinConfig::load_with_overrides(
            dir.path(),
            None,
            &[
                "theme=./theme".to_string(),
                "store.course=Econ 101".to_string(),
                "toc.enabled=false".to_string(),
                "toc.depth=2".to_string(),
            ],
        )
        .unwrap();

        assert_eq!(config.theme, Some("./theme".to_string()));
        assert_eq!(
            config.store.get("course"),
            Some(&toml::Value::String("Econ 101".to_string()))
        );
        assert_eq!(config.toc.enabled, Some(false));
        assert_eq!(config.toc.depth, Some(2));
    }

    #[test]
    fn config_set_rejects_unknown_root_keys() {
        let dir = tempfile::tempdir().unwrap();

        let err = CalepinConfig::load_with_overrides(dir.path(), None, &["thme=academic".into()])
            .unwrap_err()
            .to_string();

        assert!(err.contains("unknown config key `thme`"), "{err}");
    }

    #[test]
    fn store_overrides_patch_nested_paths_without_dropping_siblings() {
        let mut store = serde_json::Map::from_iter([(
            "group".to_string(),
            serde_json::json!({"name":"control","n":20}),
        )]);
        apply_store_overrides(
            &mut store,
            &[
                "store.group.n=25".to_string(),
                "store.group.active=true".to_string(),
            ],
        )
        .unwrap();

        assert_eq!(
            serde_json::Value::Object(store),
            serde_json::json!({"group":{"name":"control","n":25,"active":true}})
        );
    }

    #[test]
    fn vars_config_key_rejects_non_table_values() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("calepin.toml"), "vars = false").unwrap();

        let err = CalepinConfig::load(dir.path(), Some(&dir.path().join("calepin.toml")))
            .unwrap_err()
            .to_string();

        assert!(err.contains("unknown config key"), "{err}");
        assert!(err.contains("vars"), "{err}");
    }

    #[test]
    fn config_parses_toc_table() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("calepin.toml"),
            "[toc]\nenabled = false\ndepth = 2\nfloating = false\n",
        )
        .unwrap();

        let config =
            CalepinConfig::load(dir.path(), Some(&dir.path().join("calepin.toml"))).unwrap();

        assert_eq!(config.toc.enabled, Some(false));
        assert_eq!(config.toc.depth, Some(2));
        assert_eq!(config.toc.floating, Some(false));
    }

    #[test]
    fn config_rejects_out_of_range_toc_depth() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("calepin.toml"), "[toc]\ndepth = 7\n").unwrap();

        let err = CalepinConfig::load(dir.path(), Some(&dir.path().join("calepin.toml")))
            .unwrap_err()
            .to_string();

        assert!(err.contains("toc.depth"), "{err}");
    }

    #[test]
    fn revealjs_config_key_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("calepin.toml"),
            "[revealjs]\nhash = false\n",
        )
        .unwrap();

        let err = CalepinConfig::load(dir.path(), Some(&dir.path().join("calepin.toml")))
            .unwrap_err()
            .to_string();

        assert!(err.contains("unknown field `revealjs`"), "{err}");
    }

    /// The website `calepin.toml` is parsed by both this module and
    /// `website::config`. Both deny unknown keys, so every website key has a
    /// placeholder here; the real docs site config is the drift check.
    #[test]
    fn config_accepts_every_key_used_by_the_docs_website() {
        let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let path = manifest.join("../docs-src/calepin.toml");
        let root = path.parent().unwrap();
        CalepinConfig::load(root, Some(&path))
            .unwrap_or_else(|err| panic!("docs-src/calepin.toml must load: {err:#}"));
    }

    #[test]
    fn config_rejects_unknown_top_level_key_and_lists_valid_ones() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("calepin.toml"), "nonsense-key = true\n").unwrap();

        let err =
            CalepinConfig::load(dir.path(), Some(&dir.path().join("calepin.toml"))).unwrap_err();
        let err = format!("{err:#}");

        assert!(err.contains("nonsense-key"), "{err}");
        assert!(err.contains("executables"), "{err}");
        assert!(err.contains("theme"), "{err}");
    }

    #[test]
    fn config_rejects_unknown_executable_key_and_lists_valid_ones() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("calepin.toml"),
            "[executables]\nnonsense = \"/bin/nonsense\"\n",
        )
        .unwrap();

        let err =
            CalepinConfig::load(dir.path(), Some(&dir.path().join("calepin.toml"))).unwrap_err();
        let err = format!("{err:#}");

        assert!(err.contains("nonsense"), "{err}");
        assert!(err.contains("typst"), "{err}");
        assert!(err.contains("rscript"), "{err}");
    }
}
