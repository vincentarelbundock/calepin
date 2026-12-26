use anyhow::{anyhow, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::config::ExecutablePaths;
use crate::engines::{
    self, jupyter::JupyterBridgeSession, python::PythonSession, r::RSession, EngineContext,
    EngineResult,
};

use crate::typst::model::{
    ChunkResultDocument, ChunkSpec, ChunkStatus, DiagnosticLevel, EngineName, FigureSpec,
    ResultItem, ResultItemName, ResultItemType, DEFAULT_FIG_DEVICE_ASPECT, DEFAULT_FIG_DEVICE_DPI,
    DEFAULT_FIG_DEVICE_WIDTH,
};
use crate::typst::preprocess::is_whole_image;

const PRELUDE_FIG_WIDTH: f64 = DEFAULT_FIG_DEVICE_WIDTH;
const PRELUDE_FIG_HEIGHT: f64 = DEFAULT_FIG_DEVICE_WIDTH * DEFAULT_FIG_DEVICE_ASPECT;
const PRELUDE_FIG_DPI: f64 = DEFAULT_FIG_DEVICE_DPI as f64;

#[derive(Debug, Clone)]
pub struct ExecutionConfig {
    pub cwd: PathBuf,
    pub executables: ExecutablePaths,
    pub timeout: Option<Duration>,
    pub store: serde_json::Map<String, Value>,
}

/// A prelude that errored is a Calepin bug (we generate the literal), so surface
/// the raw engine output rather than letting later chunks fail mysteriously.
///
/// The error tag is matched with its per-run sentinel prefix so a variable
/// string value that happens to contain `_ERROR:` cannot trigger a false alarm
/// (the engine echoes the prelude source back as a tagged line).
fn check_prelude_output(raw: &str, engine: &str) -> Result<()> {
    let sentinel = raw.split_once('\n').map_or("", |(first, _)| first);
    if !sentinel.is_empty() && raw.contains(&format!("{sentinel}_ERROR:")) {
        return Err(anyhow!(
            "failed to inject document variables into the {engine} engine: {}",
            raw.trim()
        ));
    }
    Ok(())
}

pub struct EnginePool {
    r: Option<RSession>,
    python: Option<PythonSession>,
    jupyter: Option<JupyterBridgeSession>,
    config: ExecutionConfig,
    store: serde_json::Map<String, Value>,
}

impl EnginePool {
    pub fn new(config: ExecutionConfig) -> Self {
        let store = config.store.clone();
        Self {
            r: None,
            python: None,
            jupyter: None,
            config,
            store,
        }
    }

    pub fn store(&self) -> &serde_json::Map<String, Value> {
        &self.store
    }

    pub fn execute_chunk(
        &mut self,
        chunk: &ChunkSpec,
        figures_dir: &Path,
    ) -> Result<ChunkResultDocument> {
        if !chunk.exec_options.eval {
            return Ok(chunk_result_document(
                chunk,
                ChunkStatus::Skipped,
                Vec::new(),
            ));
        }
        self.validate_store_options(chunk)?;
        self.inject_store_values(chunk)?;

        let engine = chunk.engine.clone();
        let source = lines(&chunk.code);
        let figure = FigureSpec::from_exec_options(&engine, &chunk.exec_options)
            .map_err(|err| anyhow!("{}: {err}", execution_context(chunk)))?;
        let engine_results =
            self.run_engine_results(chunk, figures_dir, engine, &source, &figure)?;
        if let Some(reason) = unavailable_reason(&engine_results) {
            let message = format!(
                "chunk `{}` using engine `{}` did not run: {}",
                chunk.label, chunk.engine, reason
            );
            if crate::cli::is_strict() {
                return Err(anyhow!("{message}"));
            }
            cwarn!("{message}");
            return Ok(unavailable_chunk_result_document(chunk));
        }
        let items = normalize_engine_results(chunk, &figure, engine_results).map_err(|err| {
            anyhow!(
                "failed to normalize results for chunk `{}`: {err}",
                chunk.label
            )
        })?;
        let failure = items
            .iter()
            .find(|item| item.item_type == ResultItemType::Error);
        if let Some(error) = failure {
            if !chunk.exec_options.error || !chunk.exec_options.store_set.is_empty() {
                return Err(anyhow!(
                    "chunk `{}` failed: {}",
                    chunk.label,
                    failure_message(error)
                ));
            }
        } else {
            self.capture_store_values(chunk)?;
        }
        Ok(chunk_result_document(
            chunk,
            if failure.is_some() {
                ChunkStatus::Error
            } else {
                ChunkStatus::Ok
            },
            items,
        ))
    }

    fn run_engine_results(
        &mut self,
        chunk: &ChunkSpec,
        figures_dir: &Path,
        engine: EngineName,
        source: &[String],
        figure: &FigureSpec,
    ) -> Result<Vec<EngineResult>> {
        let results = if engine.is_diagram() {
            let fig_path = figures_dir.join(figure.numbered_filename(&chunk.label));
            engines::diagram::execute_diagram(
                &chunk.code,
                engine.clone(),
                &fig_path,
                source,
                &self.config.executables,
            )
            .map_err(|err| anyhow!("{}: {err}", execution_context(chunk)))
        } else {
            let mut ctx = match self.context_for(engine.clone()) {
                Ok(ctx) => ctx,
                Err(err) => {
                    return match missing_tool(&err) {
                        Some(reason) => Ok(vec![EngineResult::Unavailable(reason)]),
                        None => Err(anyhow!("{}: {err}", execution_context(chunk))),
                    }
                }
            };
            engines::execute_chunk(
                source,
                engine.clone(),
                &chunk.label,
                figures_dir,
                figure,
                &mut ctx,
            )
            .map_err(|err| anyhow!("{}: {err}", execution_context(chunk)))
        };
        results
    }

    fn ensure_r_session(&mut self) -> Result<()> {
        if self.r.as_ref().is_some_and(|session| session.is_dead()) {
            self.r = None;
        }
        if self.r.is_none() {
            let session = RSession::init_with_program(
                &self.config.executables.rscript,
                Some(&self.config.cwd),
                self.config.timeout,
            )?;
            self.r = Some(session);
        }
        Ok(())
    }

    fn ensure_python_session(&mut self) -> Result<()> {
        if self
            .python
            .as_ref()
            .is_some_and(|session| session.is_dead())
        {
            self.python = None;
        }
        if self.python.is_none() {
            let session = PythonSession::init_with_program(
                &self.config.executables.python,
                Some(&self.config.cwd),
                self.config.timeout,
            )?;
            self.python = Some(session);
        }
        Ok(())
    }

    fn ensure_jupyter_session(&mut self) -> Result<()> {
        if self
            .jupyter
            .as_ref()
            .is_some_and(|session| session.is_dead())
        {
            self.jupyter = None;
        }
        if self.jupyter.is_none() {
            self.jupyter = Some(JupyterBridgeSession::init_with_program(
                &self.config.executables.python,
                Some(&self.config.cwd),
                self.config.timeout,
            )?);
        }
        Ok(())
    }

    fn context_for(&mut self, engine: EngineName) -> Result<EngineContext<'_>> {
        match engine {
            EngineName::R => self.ensure_r_session()?,
            EngineName::Python => self.ensure_python_session()?,
            EngineName::Diagram(_) => {
                return Err(anyhow!(
                    "diagram engine `{}` does not use a persistent context",
                    engine
                ));
            }
            EngineName::Jupyter(_) => self.ensure_jupyter_session()?,
        }

        Ok(EngineContext {
            r: self.r.as_mut(),
            python: self.python.as_mut(),
            jupyter: self.jupyter.as_mut(),
        })
    }

    fn validate_store_options(&self, chunk: &ChunkSpec) -> Result<()> {
        if chunk.exec_options.store_get.is_empty() && chunk.exec_options.store_set.is_empty() {
            return Ok(());
        }
        if !matches!(chunk.engine, EngineName::R | EngineName::Python) {
            return Err(anyhow!(
                "chunk `{}` declares a document store option, but engine `{}` does not support the Calepin document store",
                chunk.label,
                chunk.engine
            ));
        }
        for key in &chunk.exec_options.store_get {
            if !self.store.contains_key(key) {
                return Err(anyhow!(
                    "chunk `{}` requests store key `{key}`, but no earlier writer has committed that key",
                    chunk.label
                ));
            }
        }
        for key in &chunk.exec_options.store_set {
            if self.store.contains_key(key) {
                return Err(anyhow!(
                    "chunk `{}` cannot set store key `{key}` because it is already initialized or committed",
                    chunk.label
                ));
            }
        }
        Ok(())
    }

    fn inject_store_values(&mut self, chunk: &ChunkSpec) -> Result<()> {
        if chunk.exec_options.store_get.is_empty() {
            return Ok(());
        }
        let values = Value::Object(
            chunk
                .exec_options
                .store_get
                .iter()
                .map(|key| (key.clone(), self.store[key].clone()))
                .collect(),
        );
        match chunk.engine {
            EngineName::R => {
                self.ensure_r_session()?;
                let session = self.r.as_mut().expect("R session initialized");
                for (key, value) in values.as_object().expect("store values object") {
                    inject_r_binding(session, key, value)?;
                }
            }
            EngineName::Python => {
                self.ensure_python_session()?;
                let session = self.python.as_mut().expect("Python session initialized");
                for (key, value) in values.as_object().expect("store values object") {
                    inject_python_binding(session, key, value)?;
                }
            }
            _ => unreachable!("store engine validated"),
        }
        Ok(())
    }

    fn capture_store_values(&mut self, chunk: &ChunkSpec) -> Result<()> {
        if chunk.exec_options.store_set.is_empty() {
            return Ok(());
        }
        let captured = match chunk.engine {
            EngineName::Python => {
                self.ensure_python_session()?;
                capture_python_store(
                    self.python.as_mut().expect("Python session initialized"),
                    &chunk.exec_options.store_set,
                )
            }
            EngineName::R => {
                self.ensure_r_session()?;
                capture_r_store(
                    self.r.as_mut().expect("R session initialized"),
                    &chunk.exec_options.store_set,
                )
            }
            _ => unreachable!("store engine validated"),
        }
        .map_err(|error| {
            anyhow!(
                "cannot set store values from chunk `{}`: {error}",
                chunk.label
            )
        })?;
        for key in &chunk.exec_options.store_set {
            if !captured.contains_key(key) {
                return Err(anyhow!(
                    "chunk `{}` declares store-set `{key}`, but the {} session has no object named `{key}` after the chunk completed",
                    chunk.label,
                    chunk.engine
                ));
            }
        }
        crate::typst::store::validate_writer_values(&captured)?;
        let mut committed = self.store.clone();
        committed.extend(captured);
        crate::typst::store::validate_store(&committed)?;
        self.store = committed;
        Ok(())
    }
}

fn execution_context(chunk: &ChunkSpec) -> String {
    format!(
        "failed to execute chunk `{}` with engine `{}`",
        chunk.label, chunk.engine
    )
}

/// The reason text from the first `Unavailable` result, if any chunk result
/// carries one. Used both to decide whether the chunk was skipped and to
/// report why.
fn unavailable_reason(results: &[EngineResult]) -> Option<&str> {
    results.iter().find_map(|result| match result {
        EngineResult::Unavailable(reason) => Some(reason.as_str()),
        _ => None,
    })
}

/// The engines Calepin documents as supported, whatever carries them. `julia`
/// and `sh`/`bash` have no named `EngineName` variant because they ride the
/// Jupyter bridge like any third-party kernel, so they have to be named here.
///
/// A fence may pin a version (`julia-1`, `julia-1.11`), so the kernel name is
/// compared on the part before the first `-`.
pub(crate) fn is_documented_engine(engine: &EngineName) -> bool {
    match engine {
        EngineName::R | EngineName::Python | EngineName::Diagram(_) => true,
        EngineName::Jupyter(kernel) => {
            let base = kernel
                .split_once('-')
                .map_or(kernel.as_str(), |(base, _)| base);
            matches!(base, "julia" | "sh" | "bash")
        }
    }
}

fn unavailable_chunk_result_document(chunk: &ChunkSpec) -> ChunkResultDocument {
    let mut display_options = chunk.display_options.clone();
    display_options.echo = true;
    // A missing engine means two different things, and the difference is what
    // the author intended, not how Calepin routes the language internally.
    //
    // A fence in one of the documented engines was written to run: the tool is
    // merely absent, so the block stays a chunk and echoes its source rather
    // than disappearing into prose. Whether the engine is built in or reached
    // through the Jupyter bridge is an implementation detail that must not
    // change what the page looks like.
    //
    // Any other tag reached us because Calepin looks up unrecognised fence
    // languages as kernel names. With no such kernel installed, ```rust or
    // ```json is code the author only meant to display, so tell the runtime it
    // is not a chunk at all (issue #108).
    //
    // The gap this leaves is deliberate: a ```ruby fence on a machine that lost
    // its kernel is indistinguishable from prose. Once a kernel appears, the
    // document runs again (see `preprocess/missing_tools.rs`).
    let status = if is_documented_engine(&chunk.engine) {
        ChunkStatus::Skipped
    } else {
        ChunkStatus::Unavailable
    };
    ChunkResultDocument {
        label: chunk.label.clone(),
        engine: chunk.engine.clone(),
        source: chunk.code.clone(),
        eval: chunk.exec_options.eval,
        preview_inputs: chunk.preview_inputs.clone(),
        status,
        display_options,
        items: Vec::new(),
        crossref_labels: chunk.crossref_labels.clone(),
    }
}

/// The part of an error that says that a tool of the engine is not installed.
fn missing_tool(error: &anyhow::Error) -> Option<String> {
    error.chain().map(ToString::to_string).find(|message| {
        message.contains("executable not found")
            || message.contains("not found on PATH")
            || message.contains("jupyter_client Python package not found")
    })
}

fn inject_r_binding(session: &mut RSession, name: &str, value: &Value) -> Result<()> {
    let code = format!(
        "assign({}, {}, envir=globalenv(), inherits=FALSE)",
        engines::prelude::r_value(&Value::String(name.to_string())),
        engines::prelude::r_store_value(value)?
    );
    let raw = session.capture(
        &code,
        "",
        "svg",
        PRELUDE_FIG_WIDTH,
        PRELUDE_FIG_HEIGHT,
        PRELUDE_FIG_DPI,
    )?;
    check_prelude_output(&raw, "R")
}

fn inject_python_binding(session: &mut PythonSession, name: &str, value: &Value) -> Result<()> {
    let code = format!(
        "globals()[{}] = {}",
        engines::prelude::python_value(&Value::String(name.to_string())),
        engines::prelude::python_value(value)
    );
    let raw = session.capture(
        &code,
        "",
        PRELUDE_FIG_WIDTH,
        PRELUDE_FIG_HEIGHT,
        PRELUDE_FIG_DPI,
    )?;
    check_prelude_output(&raw, "Python")
}

fn capture_outputs(raw: &str) -> Result<Vec<String>> {
    let mut results = Vec::new();
    engines::process_results(raw, Path::new(""), &mut results)?;
    let mut outputs = Vec::new();
    for result in results {
        match result {
            EngineResult::Output(text) => outputs.push(text),
            EngineResult::Error(message) => return Err(anyhow!(message)),
            _ => {}
        }
    }
    Ok(outputs)
}

fn capture_python_store(
    session: &mut PythonSession,
    keys: &[String],
) -> Result<serde_json::Map<String, Value>> {
    let keys = serde_json::to_string(keys)?;
    let code = format!(
        // Everything the adapter needs lives inside the function, whose own
        // name is removed once it has run: a store capture runs in the same
        // namespace as the user's chunks, and the earlier version left
        // _calepin_json, _calepin_math, _calepin_store_value, _calepin_keys and
        // _calepin_missing sitting in it afterwards.
        r#"def _calepin_capture_store(keys):
    import json, math
    def store_value(v, seen=None):
        if seen is None: seen = set()
        if v is None or type(v) in (bool, str): return v
        if type(v) is int:
            if not -(2**63) <= v < 2**63: raise TypeError("integer outside signed 64-bit range")
            return v
        if type(v) is float:
            if not math.isfinite(v): raise TypeError("non-finite number")
            return v
        if type(v) in (list, dict):
            if id(v) in seen: raise TypeError("serialization cycle")
            seen.add(id(v))
            if type(v) is list: out = [store_value(x, seen) for x in v]
            else:
                if any(type(k) is not str for k in v): raise TypeError("mapping keys must be strings")
                out = {{k: store_value(x, seen) for k, x in v.items()}}
            seen.remove(id(v))
            return out
        raise TypeError("the value is outside the supported Python store value model")
    namespace = globals()
    missing = [k for k in keys if k not in namespace]
    if missing: raise NameError("missing store variables: " + ", ".join(missing))
    return json.dumps({{k: store_value(namespace[k]) for k in keys}}, separators=(",", ":"))
try:
    print(_calepin_capture_store({keys}))
finally:
    del _calepin_capture_store"#
    );
    let raw = session.capture(
        &code,
        "",
        PRELUDE_FIG_WIDTH,
        PRELUDE_FIG_HEIGHT,
        PRELUDE_FIG_DPI,
    )?;
    let text = capture_outputs(&raw)?
        .pop()
        .ok_or_else(|| anyhow!("Python store adapter returned no value"))?;
    serde_json::from_str(text.trim()).context("Python store adapter returned invalid JSON")
}

fn capture_r_store(
    session: &mut RSession,
    keys: &[String],
) -> Result<serde_json::Map<String, Value>> {
    let keys = engines::prelude::r_value(&Value::Array(
        keys.iter().cloned().map(Value::String).collect(),
    ));
    let code = format!(
        // Wrapped in local() for the same reason as the Python adapter: the
        // helper and its working variables would otherwise stay in globalenv()
        // alongside the user's own. R hides names starting with a dot from
        // ls(), so this leaked more quietly rather than less.
        r#"cat(local({{
.calepin_json <- function(x) {{
  q <- function(s) encodeString(s, quote="\"", na.encode=FALSE)
  if (is.null(x)) return("null")
  if (is.logical(x) && length(x)==1L && !is.na(x)) return(if (x) "true" else "false")
  if (is.integer(x) && length(x)==1L && !is.na(x)) return(as.character(x))
  if (is.double(x) && length(x)==1L && is.finite(x)) {{
    out <- sprintf("%.17g", x)
    if (!grepl("[.eE]", out)) out <- paste0(out, ".0")
    return(out)
  }}
  if (is.character(x) && !anyNA(x) && (length(x)==0L || length(x)>1L))
    return(paste0("[", paste(vapply(x, q, ""), collapse=","), "]"))
  if ((is.integer(x) || is.double(x)) && !anyNA(x) && (length(x)==0L || length(x)>1L)) {{
    if (is.double(x) && any(!is.finite(x))) stop("non-finite number")
    return(paste0("[", paste(vapply(as.list(x), .calepin_json, ""), collapse=","), "]"))
  }}
  if (is.character(x) && length(x)==1L && !is.na(x)) return(q(x))
  if (is.list(x) && length(x)>0L && !is.null(names(x)) && all(nzchar(names(x))) && !anyDuplicated(names(x)))
    return(paste0("{{", paste(vapply(seq_along(x), function(i) paste0(q(names(x)[i]), ":", .calepin_json(x[[i]])), ""), collapse=","), "}}"))
  stop("the value is outside the supported R store value model")
}}
.calepin_keys <- {keys}
.calepin_missing <- .calepin_keys[!vapply(.calepin_keys, exists, FALSE, envir=globalenv(), inherits=FALSE)]
if (length(.calepin_missing)) stop(paste("missing store variables:", paste(.calepin_missing, collapse=", ")))
paste0("{{", paste(vapply(.calepin_keys, function(k) paste0(encodeString(k, quote="\""), ":", .calepin_json(get(k, envir=globalenv(), inherits=FALSE))), ""), collapse=","), "}}")
}}))"#
    );
    let raw = session.capture(
        &code,
        "",
        "svg",
        PRELUDE_FIG_WIDTH,
        PRELUDE_FIG_HEIGHT,
        PRELUDE_FIG_DPI,
    )?;
    let text = capture_outputs(&raw)?
        .pop()
        .ok_or_else(|| anyhow!("R store adapter returned no value"))?;
    serde_json::from_str(text.trim()).context("R store adapter returned invalid JSON")
}

fn chunk_result_document(
    chunk: &ChunkSpec,
    status: ChunkStatus,
    items: Vec<ResultItem>,
) -> ChunkResultDocument {
    ChunkResultDocument {
        label: chunk.label.clone(),
        engine: chunk.engine.clone(),
        source: chunk.code.clone(),
        eval: chunk.exec_options.eval,
        preview_inputs: chunk.preview_inputs.clone(),
        status,
        display_options: chunk.display_options.clone(),
        items,
        crossref_labels: chunk.crossref_labels.clone(),
    }
}

fn terminal_text(text: String) -> String {
    match crate::engines::terminal::plain_text(&text) {
        std::borrow::Cow::Borrowed(_) => text,
        std::borrow::Cow::Owned(cleaned) => cleaned,
    }
}

fn failure_message(item: &ResultItem) -> String {
    if let Some(trace) = &item.traceback {
        let message = trace.join("\n");
        if !message.trim().is_empty() {
            return message;
        }
    }
    let message = [item.error_name.as_deref(), item.message.as_deref()]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(": ");
    if message.is_empty() {
        "execution failed".into()
    } else {
        message
    }
}

fn normalize_engine_results(
    chunk: &ChunkSpec,
    figure: &FigureSpec,
    engine_results: Vec<EngineResult>,
) -> Result<Vec<ResultItem>> {
    let mut items = Vec::new();
    for result in engine_results {
        // Whatever an engine prints was written for a terminal; the
        // document gets the text a terminal would show, without control
        // sequences that PDF shows as junk and HTML cannot hold (#137).
        let result = match result {
            EngineResult::Output(text) => EngineResult::Output(terminal_text(text)),
            EngineResult::Warning(text) => EngineResult::Warning(terminal_text(text)),
            EngineResult::Message(text) => EngineResult::Message(terminal_text(text)),
            EngineResult::Error(text) => EngineResult::Error(terminal_text(text)),
            other => other,
        };
        match result {
            EngineResult::Source(lines) => {
                let text = lines.join("\n");
                if !text.trim().is_empty() {
                    items.push(ResultItem::source(text));
                }
            }
            EngineResult::Unavailable(_) => {}
            EngineResult::Output(text) => {
                items.push(ResultItem::stream(ResultItemName::Stdout, text))
            }
            EngineResult::Warning(text) => {
                items.push(ResultItem::diagnostic(DiagnosticLevel::Warning, text))
            }
            EngineResult::Message(text) => {
                items.push(ResultItem::diagnostic(DiagnosticLevel::Message, text))
            }
            EngineResult::Error(text) => items.push(ResultItem::error(text)),
            EngineResult::Rich(mut bundle) if bundle["output_type"] == "error" => {
                let mut item = ResultItem::error(terminal_text(serde_json::from_value(
                    bundle["evalue"].take(),
                )?));
                item.error_name = Some(terminal_text(serde_json::from_value(
                    bundle["ename"].take(),
                )?));
                let trace: Vec<String> = serde_json::from_value(bundle["traceback"].take())?;
                item.traceback = Some(trace.into_iter().map(terminal_text).collect());
                items.push(item);
            }
            EngineResult::Rich(mut bundle) => {
                let mut data: super::model::MimeData =
                    serde_json::from_value(bundle["data"].take())?;
                // Match the native engines: a table chunk must not capture plots.
                if chunk.label.starts_with("tbl-") {
                    data.retain(|mime, _| !mime.starts_with("image/") && mime != "application/pdf");
                }
                let before = data.len();
                data.retain(|mime, value| is_notebook_value(mime, value));
                if data.len() < before {
                    items.push(ResultItem::diagnostic(
                        DiagnosticLevel::Warning,
                        "The kernel sent data that a notebook cannot hold.",
                    ));
                }
                let before = data.len();
                data.retain(|mime, value| is_readable_image(mime, value));
                if data.len() < before {
                    items.push(ResultItem::diagnostic(
                        DiagnosticLevel::Warning,
                        "The kernel sent an empty or invalid image.",
                    ));
                }
                if data.is_empty() {
                    continue;
                }
                if let Some(Value::String(text)) = data.get_mut("text/plain") {
                    *text = terminal_text(std::mem::take(text));
                }
                let mut item = ResultItem {
                    item_type: if bundle["output_type"] == "execute_result" {
                        ResultItemType::Result
                    } else {
                        ResultItemType::Display
                    },
                    execution_count: bundle["execution_count"].as_u64(),
                    metadata: serde_json::from_value(bundle["metadata"].take())?,
                    ..Default::default()
                };
                if data.contains_key(figure.mime_type()) {
                    item.metadata
                        .insert("calepin_mime".into(), Value::from(figure.mime_type()));
                }
                item.data = Some(data);
                items.push(item);
            }
            EngineResult::Plot(path) => {
                validate_plot_artifact_format(&path, figure, &chunk.label)?;
                let bytes = std::fs::read(&path)
                    .with_context(|| format!("failed to read plot artifact {}", path.display()))?;
                let mime = figure.mime_type();
                let value = if mime == "image/svg+xml" {
                    String::from_utf8(bytes).context("SVG must be UTF-8")?
                } else {
                    STANDARD.encode(bytes)
                };
                items.push(ResultItem::rich_data(
                    ResultItemType::Display,
                    mime,
                    Value::String(value),
                ));
            }
        }
    }
    Ok(items)
}

/// Whether nbformat allows this value: only JSON types may hold something other
/// than text.
fn is_notebook_value(mime: &str, value: &Value) -> bool {
    let json = mime
        .strip_prefix("application/")
        .is_some_and(|name| name == "json" || name.ends_with("+json"));
    json || match value {
        Value::String(_) => true,
        Value::Array(lines) => lines.iter().all(Value::is_string),
        _ => false,
    }
}

/// False for an image that Typst could not show. Saving one would make every
/// later render of the document fail.
fn is_readable_image(mime: &str, value: &Value) -> bool {
    if !matches!(
        mime,
        "image/svg+xml" | "image/png" | "image/jpeg" | "application/pdf"
    ) {
        return true;
    }
    let Some(text) = value.as_str() else {
        return false;
    };
    if mime == "image/svg+xml" {
        return is_whole_image(mime, text.as_bytes());
    }
    let compact: String = text.split_ascii_whitespace().collect();
    STANDARD
        .decode(compact)
        .is_ok_and(|bytes| is_whole_image(mime, &bytes))
}

fn validate_plot_artifact_format(path: &Path, figure: &FigureSpec, label: &str) -> Result<()> {
    let Some(actual) = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.to_ascii_lowercase())
    else {
        return Err(anyhow!(
            "plot artifact format mismatch for chunk `{label}`: expected .{}, got no extension from `{}`",
            figure.extension(),
            path.display()
        ));
    };
    if plot_extensions_match(&actual, figure.extension()) {
        return Ok(());
    }
    Err(anyhow!(
        "plot artifact format mismatch for chunk `{label}`: expected .{}, got .{} from `{}`",
        figure.extension(),
        actual,
        path.display()
    ))
}

fn plot_extensions_match(actual: &str, expected: &str) -> bool {
    if actual == expected {
        return true;
    }
    matches!((actual, expected), ("jpeg", "jpg") | ("jpg", "jpeg"))
}

fn lines(code: &str) -> Vec<String> {
    code.lines().map(ToOwned::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::typst::model::{ExecOptions, ResultsMode};
    use crate::typst::testfixtures;
    use crate::utils::testutil::command_available;

    fn chunk(results: ResultsMode) -> ChunkSpec {
        let mut chunk = testfixtures::chunk("fig-demo", "x <- 1", results);
        chunk.engine = EngineName::R;
        chunk
    }

    fn figure_for(chunk: &ChunkSpec) -> FigureSpec {
        FigureSpec::from_exec_options(&chunk.engine, &chunk.exec_options).unwrap()
    }

    #[test]
    fn normalizes_verbatim_output_and_diagnostics() {
        let chunk = chunk(ResultsMode::Verbatim);
        let figure = figure_for(&chunk);
        let items = normalize_engine_results(
            &chunk,
            &figure,
            vec![
                EngineResult::Source(vec!["x <- 1".to_string()]),
                EngineResult::Output("1".to_string()),
                EngineResult::Warning("careful".to_string()),
                EngineResult::Message("note".to_string()),
            ],
        )
        .unwrap();
        assert_eq!(items.len(), 4);
        assert_eq!(items[0].item_type, ResultItemType::Source);
        assert_eq!(items[0].text.as_deref(), Some("x <- 1"));
        assert_eq!(items[1].item_type, ResultItemType::Stream);
        assert_eq!(items[1].text.as_deref(), Some("1"));
        assert_eq!(items[2].level, Some(DiagnosticLevel::Warning));
        assert_eq!(items[3].level, Some(DiagnosticLevel::Message));
    }

    #[test]
    fn source_segments_are_kept_in_order_and_blank_ones_dropped() {
        let chunk = chunk(ResultsMode::Render);
        let figure = figure_for(&chunk);
        let items = normalize_engine_results(
            &chunk,
            &figure,
            vec![
                EngineResult::Source(vec!["cat(1)".to_string()]),
                EngineResult::Output("1".to_string()),
                EngineResult::Source(vec!["   ".to_string()]),
                EngineResult::Source(vec!["cat(2)".to_string()]),
                EngineResult::Output("2".to_string()),
            ],
        )
        .unwrap();
        let sources: Vec<&str> = items
            .iter()
            .filter(|item| item.item_type == ResultItemType::Source)
            .filter_map(|item| item.text.as_deref())
            .collect();
        assert_eq!(sources, vec!["cat(1)", "cat(2)"]);
        assert_eq!(items[0].item_type, ResultItemType::Source);
        assert_eq!(items[1].item_type, ResultItemType::Stream);
    }

    #[test]
    fn typst_results_preserve_stdout_for_later_display_changes() {
        let chunk = chunk(ResultsMode::Typst);
        let figure = figure_for(&chunk);
        let items = normalize_engine_results(
            &chunk,
            &figure,
            vec![EngineResult::Output("#table()[x]".to_string())],
        )
        .unwrap();

        assert_eq!(items[0].item_type, ResultItemType::Stream);
        assert_eq!(items[0].text.as_deref(), Some("#table()[x]"));
    }

    #[test]
    fn table_keeps_non_image_representations_and_execution_metadata() {
        let mut chunk = chunk(ResultsMode::Render);
        chunk.label = "tbl-data".into();
        let bundle = serde_json::json!({
            "output_type":"execute_result","execution_count":17,"metadata":{"extra":"yes"},
            "data":{"image/png":"AA==","application/pdf":"AA==","text/x-typst":"#table()","application/json":[1,2]}
        });
        let items = normalize_engine_results(
            &chunk,
            &figure_for(&chunk),
            vec![EngineResult::Rich(bundle)],
        )
        .unwrap();
        let item = &items[0];
        assert_eq!(item.item_type, ResultItemType::Result);
        assert_eq!(item.execution_count, Some(17));
        assert_eq!(item.metadata["extra"], "yes");
        let data = item.data.as_ref().unwrap();
        assert_eq!(data.len(), 2);
        assert_eq!(data["application/json"], serde_json::json!([1, 2]));
        assert_eq!(data["text/x-typst"], "#table()");
    }

    #[test]
    fn kernel_failure_prefers_sanitized_traceback_then_name_and_value() {
        let chunk = chunk(ResultsMode::Render);
        let bundle = serde_json::json!({
            "output_type":"error","ename":"ValueError","evalue":"bad",
            "traceback":["line 4","\u{1b}[31mValueError: bad\u{1b}[0m"]
        });
        let mut items = normalize_engine_results(
            &chunk,
            &figure_for(&chunk),
            vec![EngineResult::Rich(bundle)],
        )
        .unwrap();
        assert_eq!(failure_message(&items[0]), "line 4\nValueError: bad");
        items[0].traceback = None;
        assert_eq!(failure_message(&items[0]), "ValueError: bad");
    }

    #[test]
    fn stdout_is_stored_independent_of_results_mode() {
        let chunk = chunk(ResultsMode::Hide);
        let figure = figure_for(&chunk);
        let items = normalize_engine_results(
            &chunk,
            &figure,
            vec![EngineResult::Output("visible to runtime".to_string())],
        )
        .unwrap();
        assert_eq!(items[0].item_type, ResultItemType::Stream);
        assert_eq!(items[0].text.as_deref(), Some("visible to runtime"));
    }

    #[test]
    fn embeds_plots_in_output_order() {
        let dir = tempfile::tempdir().unwrap();
        let chunk = chunk(ResultsMode::Verbatim);
        let plots = ["second.svg", "first.svg"].map(|name| {
            let path = dir.path().join(name);
            std::fs::write(&path, format!("<svg>{name}</svg>")).unwrap();
            EngineResult::Plot(path)
        });
        let items = normalize_engine_results(&chunk, &figure_for(&chunk), plots.into()).unwrap();
        assert_eq!(
            items[0].data.as_ref().unwrap()["image/svg+xml"],
            "<svg>second.svg</svg>"
        );
        assert_eq!(
            items[1].data.as_ref().unwrap()["image/svg+xml"],
            "<svg>first.svg</svg>"
        );
    }

    #[test]
    fn rejects_plot_artifacts_with_mismatched_extension() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("fig-demo-1.png");
        std::fs::write(&source, "png bytes").unwrap();
        let chunk = chunk(ResultsMode::Verbatim);
        let figure = figure_for(&chunk);

        let err = normalize_engine_results(&chunk, &figure, vec![EngineResult::Plot(source)])
            .unwrap_err()
            .to_string();

        assert!(err.contains("plot artifact format"), "{err}");
        assert!(err.contains("fig-demo"), "{err}");
    }

    #[test]
    fn rejects_plot_artifacts_without_extension() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("fig-demo-1");
        std::fs::write(&source, "svg bytes").unwrap();
        let chunk = chunk(ResultsMode::Verbatim);
        let figure = figure_for(&chunk);

        let err = normalize_engine_results(&chunk, &figure, vec![EngineResult::Plot(source)])
            .unwrap_err()
            .to_string();

        assert!(err.contains("plot artifact format"), "{err}");
        assert!(err.contains("expected .svg"), "{err}");
        assert!(err.contains("no extension"), "{err}");
    }

    #[test]
    fn missing_plot_artifact_returns_error() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("fig-demo-1.svg");
        let chunk = chunk(ResultsMode::Verbatim);
        let figure = figure_for(&chunk);

        let err = normalize_engine_results(&chunk, &figure, vec![EngineResult::Plot(missing)])
            .unwrap_err()
            .to_string();

        assert!(err.contains("plot artifact"), "{err}");
        assert!(err.contains("fig-demo"), "{err}");
    }

    #[test]
    fn diagram_engines_always_use_svg_figures() {
        assert_eq!(
            FigureSpec::from_exec_options(
                &EngineName::from_name("mermaid"),
                &ExecOptions {
                    fig_device_format: "png".to_string(),
                    ..chunk(ResultsMode::Verbatim).exec_options
                }
            )
            .unwrap()
            .extension(),
            "svg"
        );
        assert_eq!(
            FigureSpec::from_exec_options(
                &EngineName::from_name("tikz"),
                &ExecOptions {
                    fig_device_format: "pdf".to_string(),
                    ..chunk(ResultsMode::Verbatim).exec_options
                }
            )
            .unwrap()
            .extension(),
            "svg"
        );
        assert_eq!(
            FigureSpec::from_exec_options(
                &EngineName::R,
                &ExecOptions {
                    fig_device_format: "png".to_string(),
                    ..chunk(ResultsMode::Verbatim).exec_options
                }
            )
            .unwrap()
            .extension(),
            "png"
        );
    }

    #[test]
    fn engine_pool_falls_back_when_jupyter_bridge_is_unavailable() {
        let dir = tempfile::tempdir().unwrap();
        let missing_python = dir.path().join("missing-python3");
        let mut executables = ExecutablePaths::defaults();
        executables.python = missing_python.clone();
        let config = ExecutionConfig {
            cwd: dir.path().to_path_buf(),
            executables,
            timeout: Some(std::time::Duration::from_secs(5)),
            store: serde_json::Map::new(),
        };
        let mut pool = EnginePool::new(config);
        let mut octave_chunk = chunk(ResultsMode::Verbatim);
        octave_chunk.engine = EngineName::Jupyter("octave".to_string());
        octave_chunk.label = "octave-test".to_string();
        octave_chunk.code = "disp(42)".to_string();
        let result = pool.execute_chunk(&octave_chunk, dir.path());
        let result = result.unwrap();
        assert_eq!(result.status, ChunkStatus::Unavailable);
        assert!(result.display_options.echo);
        assert!(result.items.is_empty());
    }

    /// `--strict` (or `CALEPIN_STRICT=1`) turns a chunk that could not run into
    /// a hard error instead of a silently skipped/unavailable chunk.
    #[test]
    fn strict_mode_turns_unavailable_engine_into_an_error() {
        let _env_lock = crate::utils::testutil::env_lock();
        let dir = tempfile::tempdir().unwrap();
        let missing_python = dir.path().join("missing-python3");
        let mut executables = ExecutablePaths::defaults();
        executables.python = missing_python;
        let config = ExecutionConfig {
            cwd: dir.path().to_path_buf(),
            executables,
            timeout: Some(std::time::Duration::from_secs(5)),
            store: serde_json::Map::new(),
        };
        let mut pool = EnginePool::new(config);
        let mut python_chunk = chunk(ResultsMode::Verbatim);
        python_chunk.engine = EngineName::Python;
        python_chunk.label = "python-test".to_string();
        python_chunk.code = "print(42)".to_string();

        crate::cli::set_strict(true);
        let result = pool.execute_chunk(&python_chunk, dir.path());
        crate::cli::set_strict(false);

        let error = result.unwrap_err().to_string();
        assert!(error.contains("python-test"), "{error}");
        assert!(error.contains("python"), "{error}");
    }

    /// A missing engine keeps the block a chunk when the document plainly meant
    /// it to run, and demotes it to prose when the language only reached us by
    /// being looked up as a kernel name. Which side a language falls on must not
    /// depend on whether it happens to ride the Jupyter bridge.
    #[test]
    fn missing_engine_demotes_only_undocumented_languages_to_prose() {
        for name in [
            "r",
            "python",
            "mermaid",
            "julia",
            "julia-1.11",
            "sh",
            "bash",
        ] {
            assert!(
                is_documented_engine(&EngineName::from_name(name)),
                "`{name}` is a documented engine and should stay a chunk"
            );
        }
        for name in ["rust", "json", "text", "ruby"] {
            assert!(
                !is_documented_engine(&EngineName::from_name(name)),
                "`{name}` is a bare fence tag and should render as prose"
            );
        }
    }

    #[test]
    fn engine_pool_falls_back_when_builtin_engine_is_unavailable() {
        let dir = tempfile::tempdir().unwrap();
        let missing_python = dir.path().join("missing-python3");
        let mut executables = ExecutablePaths::defaults();
        executables.python = missing_python;
        let config = ExecutionConfig {
            cwd: dir.path().to_path_buf(),
            executables,
            timeout: Some(std::time::Duration::from_secs(5)),
            store: serde_json::Map::new(),
        };
        let mut pool = EnginePool::new(config);
        let mut python_chunk = chunk(ResultsMode::Verbatim);
        python_chunk.engine = EngineName::Python;
        python_chunk.label = "python-test".to_string();
        python_chunk.code = "print(42)".to_string();

        let result = pool.execute_chunk(&python_chunk, dir.path()).unwrap();

        assert_eq!(result.status, ChunkStatus::Skipped);
        assert!(result.display_options.echo);
        assert!(result.items.is_empty());
    }

    #[test]
    fn engine_pool_preserves_available_engine_code_errors() {
        if !command_available("python3") {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let mut executables = ExecutablePaths::defaults();
        executables.python = PathBuf::from("python3");
        let config = ExecutionConfig {
            cwd: dir.path().to_path_buf(),
            executables,
            timeout: Some(std::time::Duration::from_secs(5)),
            store: serde_json::Map::new(),
        };
        let mut pool = EnginePool::new(config);
        let mut python_chunk = chunk(ResultsMode::Verbatim);
        python_chunk.engine = EngineName::Python;
        python_chunk.label = "python-error-test".to_string();
        python_chunk.code = "raise RuntimeError('boom')".to_string();

        let err = pool
            .execute_chunk(&python_chunk, dir.path())
            .unwrap_err()
            .to_string();

        assert!(err.contains("chunk `python-error-test` failed"), "{err}");
        assert!(err.contains("boom"), "{err}");
    }

    #[test]
    fn writer_error_commits_nothing_even_when_errors_are_displayable() {
        if !command_available("python3") {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let mut executables = ExecutablePaths::defaults();
        executables.python = PathBuf::from("python3");
        let mut pool = EnginePool::new(ExecutionConfig {
            cwd: dir.path().to_path_buf(),
            executables,
            timeout: Some(std::time::Duration::from_secs(5)),
            store: serde_json::Map::new(),
        });
        let mut writer = chunk(ResultsMode::Verbatim);
        writer.engine = EngineName::Python;
        writer.label = "failing-writer".to_string();
        writer.code = "answer = 42\nraise RuntimeError('boom')".to_string();
        writer.exec_options.error = true;
        writer.exec_options.store_set = vec!["answer".to_string()];

        let error = pool
            .execute_chunk(&writer, dir.path())
            .unwrap_err()
            .to_string();

        assert!(error.contains("chunk `failing-writer` failed"), "{error}");
        assert!(!pool.store().contains_key("answer"));
    }

    fn pool_with_vars(dir: &Path, vars: Value) -> EnginePool {
        EnginePool::new(ExecutionConfig {
            cwd: dir.to_path_buf(),
            executables: ExecutablePaths::defaults(),
            timeout: Some(std::time::Duration::from_secs(20)),
            store: vars.as_object().cloned().unwrap_or_default(),
        })
    }

    fn run_chunk(pool: &mut EnginePool, dir: &Path, engine: EngineName, code: &str) -> String {
        let mut chunk = chunk(ResultsMode::Verbatim);
        chunk.engine = engine;
        chunk.label = "vars-chunk".to_string();
        chunk.code = code.to_string();
        chunk.exec_options.store_get = pool.store().keys().cloned().collect();
        let result = pool.execute_chunk(&chunk, dir).unwrap();
        result
            .items
            .iter()
            .filter_map(|item| item.text.clone())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn r_engine_reads_injected_vars() {
        if !command_available("Rscript") {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let mut pool = pool_with_vars(
            dir.path(),
            serde_json::json!({"label": "baseline", "alpha": 0.1, "n": 3, "flag": true}),
        );
        let out = run_chunk(
            &mut pool,
            dir.path(),
            EngineName::R,
            "cat(label, alpha, n, flag)",
        );
        assert!(out.contains("baseline"), "{out:?}");
        assert!(out.contains("0.1"), "{out:?}");
        assert!(out.contains('3'), "{out:?}");
        assert!(out.contains("TRUE"), "{out:?}");
    }

    #[test]
    fn r_vars_with_quotes_do_not_break_injection() {
        if !command_available("Rscript") {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let mut pool = pool_with_vars(dir.path(), serde_json::json!({"q": "a\"b"}));
        let out = run_chunk(&mut pool, dir.path(), EngineName::R, "cat(q)");
        assert!(out.contains("a\"b"), "{out:?}");
    }

    #[test]
    fn python_engine_reads_injected_vars() {
        if !command_available("python3") {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let mut pool = pool_with_vars(
            dir.path(),
            serde_json::json!({"label": "baseline", "years": [2020, 2021], "active": true}),
        );
        let out = run_chunk(
            &mut pool,
            dir.path(),
            EngineName::Python,
            "print(label, years[1], active)",
        );
        assert!(out.contains("baseline"), "{out:?}");
        assert!(out.contains("2021"), "{out:?}");
        assert!(out.contains("True"), "{out:?}");
    }

    #[test]
    fn empty_vars_inject_nothing() {
        if !command_available("python3") {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        // No vars: Python should still see its built-in `vars` function,
        // proving Calepin did not inject a document mapping.
        let mut pool = pool_with_vars(dir.path(), serde_json::json!({}));
        let mut chunk = chunk(ResultsMode::Verbatim);
        chunk.engine = EngineName::Python;
        chunk.label = "no-vars".to_string();
        chunk.code = "print(vars)".to_string();
        let result = pool.execute_chunk(&chunk, dir.path()).unwrap();
        let out = result
            .items
            .iter()
            .filter_map(|item| item.text.clone())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(out.contains("<built-in function vars>"), "{out:?}");
    }
}
