//! Read-only nbformat 4 snapshots. The source document and engine stay outside
//! the reader. Unknown metadata stays available alongside the normalized view.
// Shared with the CLI, which cleans engine output before saving it.
#[path = "../../calepin/src/engines/terminal.rs"]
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
    Jupyter,
}

impl Dialect {
    pub fn name(self) -> &'static str {
        match self {
            Self::Calepin => "calepin",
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
            if dialect == Dialect::Calepin {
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
