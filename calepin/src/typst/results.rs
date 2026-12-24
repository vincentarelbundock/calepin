//! The only persisted computation format is Jupyter nbformat 4.5.
//! Presentation-only edits update cell metadata without rebuilding MIME bundles.
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, path::Path};
use xxhash_rust::xxh3::xxh3_64;

use super::io::{write_durably_if_changed, write_if_changed};
use super::model::{
    ChunkResultDocument, ChunkSpec, LayoutPaths, ResultItem, ResultItemType, RESULT_SCHEMA_VERSION,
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
/// any error, and so would a document that includes a file from `figures`.
/// Renamed rather than deleted: the results may be costly to redo.
pub fn retire_legacy_results(results_path: &Path) -> Result<()> {
    let legacy = results_path.with_file_name("results.json");
    if !legacy.is_file() {
        return Ok(());
    }
    let figures = legacy.with_file_name("figures");
    if figures.is_dir() {
        // Left by an earlier upgrade that was rolled back.
        let backup = legacy.with_file_name("figures.legacy");
        let _ = std::fs::remove_dir_all(&backup);
        std::fs::rename(&figures, backup)
            .with_context(|| format!("failed to rename outdated {}", figures.display()))?;
    }
    std::fs::rename(&legacy, legacy.with_file_name(LEGACY_RESULTS_BACKUP))
        .with_context(|| format!("failed to rename outdated {}", legacy.display()))
}

/// Names a listing thumbnail can have, by image type in order of preference.
const THUMBNAILS: &[(&str, &str)] = &[
    ("image/svg+xml", "thumbnail.svg"),
    ("image/png", "thumbnail.png"),
    ("image/jpeg", "thumbnail.jpg"),
];

/// Save the first figure a page shows as a small file, so that a listing does
/// not have to load the results of every page.
pub fn save_thumbnail(layout: &LayoutPaths) -> Result<()> {
    let record: Value = serde_json::from_slice(&std::fs::read(&layout.results_path)?)?;
    let image = first_visible_image(&record);
    for (_, name) in THUMBNAILS {
        let path = layout.artifact_path(name);
        match &image {
            Some((current, bytes)) if current == name => write_if_changed(&path, bytes)?,
            _ => {
                let _ = std::fs::remove_file(path);
            }
        }
    }
    Ok(())
}

/// The thumbnail saved in an artifact directory, if there is one.
pub fn thumbnail_name(artifact_dir: &Path) -> Option<&'static str> {
    let mut names = THUMBNAILS.iter().map(|(_, name)| *name);
    names.find(|name| artifact_dir.join(name).is_file())
}

fn first_visible_image(record: &Value) -> Option<(&'static str, Vec<u8>)> {
    record["cells"]
        .as_array()?
        .iter()
        .filter(|cell| cell["metadata"]["calepin"]["options"]["results"] != "hide")
        .filter_map(|cell| cell["outputs"].as_array())
        .flatten()
        .find_map(|output| {
            let preferred = &output["metadata"]["calepin_mime"];
            let available = |(mime, _): &&(&str, &str)| output["data"][*mime].is_string();
            let (mime, name) = THUMBNAILS
                .iter()
                .filter(available)
                .find(|(mime, _)| preferred == mime)
                .or_else(|| THUMBNAILS.iter().find(available))?;
            let text = output["data"][*mime].as_str()?;
            let bytes = if *mime == "image/svg+xml" {
                text.as_bytes().to_vec()
            } else {
                let compact: String = text.split_ascii_whitespace().collect();
                STANDARD.decode(compact).ok()?
            };
            Some((*name, bytes))
        })
}

/// Count the cells whose code, results or warnings the document hides, and the stored
/// values. An exported notebook contains all of them.
pub fn hidden_content(record: &[u8]) -> Result<(usize, usize)> {
    let record: Value = serde_json::from_slice(record)?;
    let cells = record["cells"].as_array().map_or(0, |cells| {
        cells
            .iter()
            .map(|cell| &cell["metadata"]["calepin"])
            .filter(|calepin| {
                let options = &calepin["options"];
                let hides_diagnostic = calepin["events"].as_array().is_some_and(|events| {
                    events
                        .iter()
                        .filter_map(|event| event["diagnostic"].as_str())
                        .any(|level| options[level] == false)
                });
                options["echo"] == false || options["results"] == "hide" || hides_diagnostic
            })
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
    write_record(path, &bytes)?;
    Ok(xxh3_64(&bytes))
}

pub fn write_record(path: &Path, bytes: &[u8]) -> Result<()> {
    write_durably_if_changed(path, bytes)
}

/// Apply the chunks' current display options to a verified record.
pub fn updated_record(bytes: Vec<u8>, chunks: &[ChunkSpec]) -> Result<Vec<u8>> {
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
        let mut current = chunk(label, "print(42)", ResultsMode::Render);
        current.display_options.echo = false;
        let saved = serde_json::to_vec(&record).unwrap();
        let bytes = updated_record(saved.clone(), &[current]).unwrap();
        let updated: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(updated["cells"][0]["id"], cell["id"]);
        assert_eq!(updated["cells"][0]["outputs"], cell["outputs"]);
        assert_eq!(
            updated["cells"][0]["metadata"]["calepin"]["options"]["echo"],
            false
        );
        assert!(updated_record(saved, &[]).is_err());
    }

    #[test]
    fn rejects_duplicate_labels() {
        assert!(
            build_results_document(Path::new("paper.typ"), vec![result("one"), result("one")])
                .is_err()
        );
    }
}
