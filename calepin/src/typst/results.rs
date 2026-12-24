//! The only persisted computation format is Jupyter nbformat 4.5.
//! Presentation-only edits update cell metadata without rebuilding MIME bundles.
use anyhow::{ensure, Context, Result};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, path::Path};
use xxhash_rust::xxh3::xxh3_64;

use super::io::write_durably_if_changed;
use super::model::{
    ChunkResultDocument, ChunkSpec, ResultItem, ResultItemType, RESULT_SCHEMA_VERSION,
};
use super::paths::slash_path;

const LEGACY_RESULTS_BACKUP: &str = "results.legacy.json";

fn encode_outputs(items: Vec<ResultItem>, metadata: &mut Value) -> Vec<Value> {
    let mut outputs = Vec::new();
    let mut events = Vec::new();
    let segmented = items.iter().any(|i| {
        matches!(
            i.item_type,
            ResultItemType::Source | ResultItemType::Diagnostic
        )
    });
    for item in items {
        if item.item_type == ResultItemType::Source {
            events.push(json!({"source": item.text}));
            continue;
        }
        if segmented {
            let mut event = json!({"output": outputs.len()});
            if let Some(level) = item.level {
                event["diagnostic"] = json!(level);
            }
            events.push(event);
        }
        let output = match item.item_type {
            ResultItemType::Source => unreachable!(),
            ResultItemType::Stream | ResultItemType::Diagnostic => {
                let mut output = json!({
                    "output_type": "stream",
                    "name": item.name.unwrap_or(super::model::ResultItemName::Stderr),
                });
                // Move the payload into the record. json! would copy the entire string.
                output["text"] = Value::String(item.text.unwrap_or_default());
                output
            }
            ResultItemType::Error => json!({
                "output_type": "error",
                "ename": item.error_name.as_deref().unwrap_or("Error"),
                "evalue": item.message.unwrap_or_default(),
                "traceback": item.traceback.unwrap_or_default()
            }),
            ResultItemType::Display | ResultItemType::Result => {
                let mut output = json!({"output_type": "display_data","metadata": item.metadata});
                output["data"] = Value::Object(item.data.unwrap_or_default().into_iter().collect());
                if item.item_type == ResultItemType::Result {
                    output["output_type"] = json!("execute_result");
                    output["execution_count"] = json!(item.execution_count);
                }
                output
            }
        };
        outputs.push(output);
    }
    if segmented {
        metadata["events"] = Value::Array(events);
    }
    outputs
}

#[cfg(test)]
pub fn build_results_document(input: &Path, chunks: Vec<ChunkResultDocument>) -> Result<Value> {
    build_results_document_with_store(input, chunks, Map::new(), String::new())
}

pub fn build_results_document_with_store(
    input: &Path,
    chunks: Vec<ChunkResultDocument>,
    store: Map<String, Value>,
    generation: String,
) -> Result<Value> {
    let mut ids = HashSet::new();
    let mut cells = Vec::with_capacity(chunks.len());
    for chunk in chunks {
        let hash = format!("{:x}", Sha256::digest(chunk.label.as_bytes()));
        let id = format!("cp-{}", &hash[..32]);
        ensure!(
            ids.insert(id.clone()),
            "duplicate chunk label `{}` or cell ID collision",
            chunk.label
        );
        let mut metadata = json!({
            "label": chunk.label,
            "engine": chunk.engine,
            "status": chunk.status,
            "options": chunk.display_options,
            "crossref-labels": chunk.crossref_labels
        });
        let count = chunk.items.iter().find_map(|item| item.execution_count);
        let outputs = encode_outputs(chunk.items, &mut metadata);
        let mut cell = json!({
            "cell_type": "code",
            "id": id,
            "source": chunk.source,
            "metadata": {"calepin": metadata},
            "execution_count": count
        });
        cell["outputs"] = Value::Array(outputs);
        cells.push(cell);
    }
    let mut record = json!({
        "nbformat": 4,
        "nbformat_minor": 5,
        "metadata": {"calepin": {
            "schema": RESULT_SCHEMA_VERSION,
            "version": env!("CARGO_PKG_VERSION"),
            "input": slash_path(input),
            "generation": generation,
            "store": store
        }}
    });
    record["cells"] = Value::Array(cells);
    Ok(record)
}

/// Move a `results.json` left by Calepin 0.0.67 or earlier out of the way. A
/// template that still reads it would otherwise show outdated results without
/// any error. Renamed rather than deleted: the results may be costly to redo.
pub fn retire_legacy_results(results_path: &Path) -> Result<()> {
    let legacy = results_path.with_file_name("results.json");
    match std::fs::rename(&legacy, legacy.with_file_name(LEGACY_RESULTS_BACKUP)) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
            Err(err).with_context(|| format!("failed to rename outdated {}", legacy.display()))
        }
        _ => Ok(()),
    }
}

/// Count the cells whose code or results the document hides, and the stored
/// values. An exported notebook contains all of them.
pub fn hidden_content(record: &[u8]) -> Result<(usize, usize)> {
    let record: Value = serde_json::from_slice(record)?;
    let cells = record["cells"].as_array().map_or(0, |cells| {
        cells
            .iter()
            .map(|cell| &cell["metadata"]["calepin"]["options"])
            .filter(|options| options["echo"] == false || options["results"] == "hide")
            .count()
    });
    let stored = record["metadata"]["calepin"]["store"]
        .as_object()
        .map_or(0, Map::len);
    Ok((cells, stored))
}

pub fn write_results(path: &Path, document: &Value) -> Result<u64> {
    let mut bytes = serde_json::to_vec(document)?;
    bytes.push(b'\n');
    write_durably_if_changed(path, &bytes)?;
    Ok(xxh3_64(&bytes))
}

pub fn refresh_cached_results_metadata(
    path: &Path,
    chunks: &[ChunkSpec],
    expected_hash: u64,
) -> Result<u64> {
    let bytes = std::fs::read(path)
        .with_context(|| format!("failed to read cached results {}", path.display()))?;
    ensure!(
        xxh3_64(&bytes) == expected_hash,
        "cached notebook changed during rendering"
    );
    let updated = updated_record(bytes, chunks)?;
    let hash = xxh3_64(&updated);
    if hash != expected_hash {
        write_durably_if_changed(path, &updated)?;
    }
    Ok(hash)
}

pub(super) fn updated_record(bytes: Vec<u8>, chunks: &[ChunkSpec]) -> Result<Vec<u8>> {
    let mut document: Value =
        serde_json::from_slice(&bytes).context("failed to parse cached results")?;
    let cells = document["cells"]
        .as_array_mut()
        .context("missing notebook cells")?;
    ensure!(
        cells.len() == chunks.len(),
        "cached notebook has a different number of cells"
    );
    let mut changed = false;
    for (cell, chunk) in cells.iter_mut().zip(chunks) {
        let meta = &mut cell["metadata"]["calepin"];
        ensure!(
            meta["label"] == chunk.label,
            "missing cached result for chunk `{}`",
            chunk.label
        );
        let options = serde_json::to_value(&chunk.display_options)?;
        let labels = serde_json::to_value(&chunk.crossref_labels)?;
        if meta["options"] != options || meta["crossref-labels"] != labels {
            meta["options"] = options;
            meta["crossref-labels"] = labels;
            changed = true;
        }
        // Source and engine are already covered by the execution fingerprint.
        ensure!(
            cell["source"] == chunk.code
                && cell["metadata"]["calepin"]["engine"] == chunk.engine.as_str(),
            "cached code mismatch for chunk `{}`",
            chunk.label
        );
    }
    if !changed {
        return Ok(bytes);
    }
    let mut updated = serde_json::to_vec(&document)?;
    updated.push(b'\n');
    Ok(updated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::typst::model::{ChunkStatus, DiagnosticLevel, EngineName, ResultsMode};
    use crate::typst::testfixtures::{chunk, display_options};

    fn result(label: &str) -> ChunkResultDocument {
        ChunkResultDocument {
            label: label.into(),
            engine: EngineName::Python,
            source: "print(42)".into(),
            status: ChunkStatus::Ok,
            display_options: display_options(ResultsMode::Render),
            crossref_labels: vec![],
            items: vec![
                ResultItem::source("print(42)"),
                ResultItem::diagnostic(DiagnosticLevel::Warning, "careful"),
                ResultItem::rich_data(ResultItemType::Result, "application/json", json!([1, 2])),
            ],
        }
    }

    #[test]
    fn stable_identity_and_native_events_survive_refresh() {
        let label = "é/first";
        let record = build_results_document(Path::new("paper.typ"), vec![result(label)]).unwrap();
        let cell = &record["cells"][0];
        assert_eq!(cell["outputs"][0]["name"], "stderr");
        assert_eq!(
            cell["outputs"][1]["data"]["application/json"],
            json!([1, 2])
        );
        assert_eq!(
            cell["metadata"]["calepin"]["events"],
            json!([{"source": "print(42)"},{"output": 0,"diagnostic": "warning"},{"output": 1}])
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("results.ipynb");
        let hash = write_results(&path, &record).unwrap();
        let mut current = chunk(label, "print(42)", ResultsMode::Render);
        current.display_options.echo = false;
        let next = refresh_cached_results_metadata(&path, &[current], hash).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(next, xxh3_64(&bytes));
        let updated: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(updated["cells"][0]["id"], cell["id"]);
        assert_eq!(updated["cells"][0]["outputs"], cell["outputs"]);
        assert_eq!(
            updated["cells"][0]["metadata"]["calepin"]["options"]["echo"],
            false
        );
        assert!(refresh_cached_results_metadata(&path, &[], next).is_err());
    }

    #[test]
    fn rejects_duplicate_labels() {
        assert!(
            build_results_document(Path::new("paper.typ"), vec![result("one"), result("one")])
                .is_err()
        );
    }
}
