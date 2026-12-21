//! Read-only nbformat 4 snapshots. The source document and engine stay outside
//! the reader. Unknown metadata stays available alongside the normalized view.
mod terminal;
pub use terminal::plain_text;

use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

#[cfg(target_arch = "wasm32")]
mod wasm;

pub type Result<T> = std::result::Result<T, String>;
pub const CALEPIN_SCHEMA: u8 = 1;
const IMAGES: [&str; 4] = [
    "image/svg+xml",
    "image/png",
    "image/jpeg",
    "application/pdf",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Calepin,
    Quarto2,
    Jupyter,
}

impl Dialect {
    pub fn name(self) -> &'static str {
        match self {
            Self::Calepin => "calepin",
            Self::Quarto2 => "quarto2",
            Self::Jupyter => "jupyter",
        }
    }
}

#[derive(Debug)]
pub struct Notebook {
    pub dialect: Dialect,
    pub metadata: Value,
    cells: Vec<Cell>,
    ids: BTreeMap<String, usize>,
    labels: BTreeMap<String, Vec<usize>>,
}

#[derive(Debug)]
pub struct Cell {
    pub descriptor: Value,
    pub source: String,
    pub metadata: Value,
    pub outputs: Vec<Value>,
}

fn lines(value: &mut Value) -> Result<String> {
    match value.take() {
        Value::String(s) => Ok(s),
        Value::Array(parts) => {
            let mut s = String::new();
            for part in parts {
                s.push_str(part.as_str().ok_or("Expected a string in a line array")?);
            }
            Ok(s)
        }
        _ => Err("Expected text or an array of lines".into()),
    }
}

fn normalize(output: &mut Value) -> Result<()> {
    match output["output_type"].as_str() {
        Some("stream") => output["text"] = Value::String(lines(&mut output["text"])?),
        Some("error") => {
            if !output["ename"].is_string() || !output["evalue"].is_string() {
                return Err("Invalid notebook error".into());
            }
        }
        Some("display_data" | "execute_result") => {
            let data = output["data"]
                .as_object_mut()
                .ok_or("Expected a MIME bundle")?;
            for (mime, value) in data {
                // JSON arrays contain structured values, not lines of text.
                if mime.starts_with("text/") || IMAGES.contains(&mime.as_str()) {
                    *value = Value::String(lines(value)?);
                }
            }
        }
        _ => return Err("Unknown notebook output".into()),
    }
    Ok(())
}

impl Notebook {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let mut root: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if root["nbformat"] != 4 || !root["cells"].is_array() || !root["metadata"].is_object() {
            return Err("Expected an nbformat 4 notebook".into());
        }
        let metadata = root["metadata"].take();
        let dialect = if metadata["calepin"]["schema"] == CALEPIN_SCHEMA {
            Dialect::Calepin
        } else if metadata["quarto_record_version"] == 1 {
            Dialect::Quarto2
        } else {
            Dialect::Jupyter
        };
        let mut book = Self {
            dialect,
            metadata,
            cells: Vec::new(),
            ids: BTreeMap::new(),
            labels: BTreeMap::new(),
        };
        let Value::Array(cells) = root["cells"].take() else {
            unreachable!()
        };
        for (position, mut cell) in cells.into_iter().enumerate() {
            if !cell.is_object() {
                return Err("Expected a notebook cell".into());
            }
            match cell["cell_type"].as_str() {
                Some("code") => (),
                Some("markdown" | "raw") => continue,
                _ => return Err(format!("Unknown cell type at position {position}")),
            }
            let index = book.cells.len();
            let meta = cell["metadata"].take();
            if !meta.is_object() {
                return Err(format!("Expected metadata for code cell {index}"));
            }
            let id = &cell["id"];
            if let Some(id) = id.as_str() {
                if book.ids.insert(id.into(), index).is_some() {
                    return Err(format!("Duplicate notebook cell ID {id}"));
                }
            }
            let cp = &meta["calepin"];
            let mut description = json!({
                "index":index, "position":position, "id":id,
                "execution_count": cell["execution_count"], "kind": "cell",
                "language":book.metadata["language_info"]["name"].as_str().or_else(|| book.metadata["kernelspec"]["language"].as_str()),
                "engine":null, "label":null, "status":null, "options":{}
            });
            match dialect {
                Dialect::Calepin => {
                    for key in ["label", "engine", "status", "options", "crossref-labels"] {
                        if let Some(value) = cp.get(key) {
                            description[key] = value.clone();
                        }
                    }
                    description["language"] = cp["engine"].clone();
                    if cp["options"]["inline-output"] == true {
                        description["kind"] = json!("inline");
                    }
                }
                Dialect::Quarto2 => {
                    for (key, field) in [
                        ("quarto_kind", "kind"),
                        ("quarto_engine", "engine"),
                        ("quarto_kernel", "kernel"),
                        ("quarto_location", "location"),
                        ("quarto_cell_id", "quarto_cell_id"),
                    ] {
                        if let Some(value) = meta.get(key) {
                            description[field] = value.clone();
                        }
                    }
                    let options: Map<_, _> = meta
                        .as_object()
                        .ok_or("Expected Quarto cell metadata")?
                        .iter()
                        .filter(|(k, _)| !k.starts_with("quarto_"))
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect();
                    description["options"] = Value::Object(options);
                    description["label"] = meta["quarto_label"]
                        .as_str()
                        .or_else(|| meta["label"].as_str())
                        .into();
                }
                Dialect::Jupyter => {
                    // Positron exports may carry labels without Q2 record metadata.
                    description["label"] = meta["quarto_label"].clone();
                }
            }
            if dialect != Dialect::Calepin && meta["quarto_lang"].is_string() {
                description["language"] = meta["quarto_lang"].clone();
            }
            if let Some(label) = description["label"].as_str() {
                book.labels.entry(label.into()).or_default().push(index);
            }
            let Value::Array(mut outputs) = cell["outputs"].take() else {
                return Err(format!("Missing outputs for code cell {index}"));
            };
            for output in &mut outputs {
                normalize(output)?;
            }
            description["outputs"] = outputs.len().into();
            book.cells.push(Cell {
                descriptor: description,
                metadata: meta,
                source: lines(&mut cell["source"])?,
                outputs,
            });
        }
        Ok(book)
    }

    /// Return bytes for an exact Q2 embedded file key. Never resolve paths or URLs.
    pub fn file(&self, name: &str) -> Result<Vec<u8>> {
        if self.dialect != Dialect::Quarto2 {
            return Err("Expected a Quarto 2 record".into());
        }
        let entry = &self.metadata["quarto_files"][name];
        let payload = entry["data"]
            .as_str()
            .ok_or_else(|| format!("Missing embedded file {name}"))?;
        let bytes = STANDARD
            .decode(payload)
            .map_err(|_| format!("Invalid embedded file {name}"))?;
        if entry["size"].as_u64() != Some(bytes.len() as u64) {
            return Err(format!("Incorrect embedded file size for {name}"));
        }
        Ok(bytes)
    }

    pub fn cells(&self) -> &[Cell] {
        &self.cells
    }

    pub fn store(&self) -> Option<&Map<String, Value>> {
        if self.dialect != Dialect::Calepin {
            return None;
        }
        self.metadata["calepin"]["store"].as_object()
    }

    /// Numeric selectors count code cells only. IDs and labels have separate namespaces.
    pub fn cell(&self, key: &Value) -> Result<&Cell> {
        let index = if let Some(id) = key["id"].as_str() {
            *self
                .ids
                .get(id)
                .ok_or_else(|| format!("Missing notebook cell ID {id}"))?
        } else if let Some(label) = key.as_str() {
            match self.labels.get(label).map(Vec::as_slice) {
                Some([i]) => *i,
                Some(indices) => {
                    return Err(format!(
                        "Ambiguous label {label}. Use an index from {indices:?}"
                    ))
                }
                None => return Err(format!("Missing notebook label {label}")),
            }
        } else {
            key.as_u64()
                .and_then(|v| usize::try_from(v).ok())
                .unwrap_or(usize::MAX)
        };
        self.cells
            .get(index)
            .ok_or_else(|| format!("Invalid code index {key} for {} cells", self.cells.len()))
    }

    /// Return a common view for consumers that need ordered presentation items.
    /// Only Calepin records carry a statement map. Never interpret arbitrary
    /// Jupyter metadata as a trusted Calepin event stream.
    pub fn restore(&self, key: &Value) -> Result<Option<Value>> {
        if key
            .as_str()
            .is_some_and(|label| !self.labels.contains_key(label))
        {
            return Ok(None);
        }
        let cell = self.cell(key)?;
        let mut chunk = cell.descriptor.clone();
        let managed = self.dialect == Dialect::Calepin;
        let events = managed
            .then(|| cell.metadata["calepin"].get("events"))
            .flatten();
        let mut items = Vec::new();
        if let Some(events) = events {
            let Value::Array(events) = events else {
                return Err("Invalid Calepin events".into());
            };
            let mut next = 0;
            for event in events {
                if let Some(source) = event["source"].as_str() {
                    items.push(json!({"type":"source","text":source}));
                } else {
                    if event["output"] != next || next >= cell.outputs.len() {
                        return Err("Invalid Calepin output order".into());
                    }
                    items.push(restore_item(
                        &cell.outputs[next],
                        event["diagnostic"].as_str(),
                        managed,
                    )?);
                    next += 1;
                }
            }
            if next != cell.outputs.len() {
                return Err("Incomplete Calepin output order".into());
            }
        } else {
            for output in &cell.outputs {
                items.push(restore_item(output, None, managed)?);
            }
        }
        chunk["source"] = cell.source.clone().into();
        chunk["items"] = Value::Array(items);
        Ok(Some(chunk))
    }
}

fn restore_item(output: &Value, diagnostic: Option<&str>, managed: bool) -> Result<Value> {
    // Preserve the original stream in outputs. A managed document supplies
    // its own block spacing and must not add a newline to inline expressions.
    let text = output["text"].as_str().unwrap_or_default();
    let text = if managed {
        text.trim_end_matches(['\r', '\n'])
    } else {
        text
    };
    if let Some(level) = diagnostic {
        if output["output_type"] != "stream" {
            return Err("Invalid Calepin diagnostic".into());
        }
        return Ok(json!({"type":"diagnostic","level":level,"text":text}));
    }
    Ok(match output["output_type"].as_str() {
        Some("stream") => json!({"type":"stream","name":output["name"],"text":text}),
        Some("error") => {
            let trace = output["traceback"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("\n");
            let message = if trace.is_empty() {
                output["evalue"].as_str().unwrap_or_default()
            } else {
                &trace
            };
            json!({"type":"error","message":message})
        }
        _ => {
            let data = &output["data"];
            if managed
                && data["text/plain"].is_string()
                && data["text/x-typst"].is_null()
                && image_mime(output, false).is_none()
            {
                json!({"type":"stream","name":"stdout","text":data["text/plain"]})
            } else {
                let kind = if output["output_type"] == "execute_result" {
                    "result"
                } else {
                    "display"
                };
                json!({"type":kind,"metadata":output["metadata"],"data":data})
            }
        }
    })
}

fn image_mime(output: &Value, web: bool) -> Option<&'static str> {
    let preferred = output["metadata"]["calepin_mime"].as_str();
    let allowed =
        |mime: &&str| (!web || *mime != "application/pdf") && output["data"][*mime].is_string();
    IMAGES
        .into_iter()
        .filter(allowed)
        .find(|m| Some(*m) == preferred)
        .or_else(|| IMAGES.into_iter().find(allowed))
}

pub fn decode(payload: &[u8]) -> Result<Vec<u8>> {
    let stripped;
    let clean = if payload.iter().any(u8::is_ascii_whitespace) {
        stripped = payload
            .iter()
            .copied()
            .filter(|b| !b.is_ascii_whitespace())
            .collect::<Vec<_>>();
        stripped.as_slice()
    } else {
        payload
    };
    if clean.is_empty() {
        return Err("Invalid base64 image".into());
    }
    STANDARD
        .decode(clean)
        .map_err(|_| "Invalid base64 image".into())
}

impl Cell {
    pub fn is_stale(&self, source: &str) -> bool {
        self.source != source
    }

    pub fn image(&self, index: usize, web: bool) -> Result<(&'static str, Vec<u8>)> {
        let output = self
            .outputs
            .iter()
            .filter(|o| image_mime(o, false).is_some())
            .nth(index)
            .ok_or_else(|| format!("Invalid index {index} for image"))?;
        let mime = image_mime(output, web).ok_or("PDF image needs a static HTML fallback")?;
        let data = output["data"][mime].as_str().unwrap().as_bytes();
        Ok((
            mime,
            if mime == "image/svg+xml" {
                data.to_vec()
            } else {
                decode(data)?
            },
        ))
    }
}
