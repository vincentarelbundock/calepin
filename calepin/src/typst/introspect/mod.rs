mod commands;
mod eval;

use anyhow::{anyhow, Result};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::typst::model::LayoutPaths;

const PAGE_META_LABEL: &str = "website-metadata";
const PAGE_SYNC_SELECTOR: &str = "<calepin-page>";

#[derive(Debug, Clone)]
pub struct PreprocessMetadata {
    pub setup_json: String,
    pub page_meta: Option<Value>,
    pub chunk_queries: Vec<String>,
    pub store_initializer_queries: Vec<String>,
}

pub fn preprocess_metadata(
    typst: &Path,
    layout: &LayoutPaths,
    input: &Path,
    results_input: &str,
    store_input: &str,
    forwarded: &[String],
) -> Result<PreprocessMetadata> {
    eval::preprocess_metadata(typst, layout, input, results_input, store_input, forwarded)
}

pub fn page_anchors(
    typst: &Path,
    layout: &LayoutPaths,
    forwarded: &[String],
) -> Result<HashMap<String, usize>> {
    eval::page_anchors(typst, layout, forwarded)
}

fn results_input(layout: &LayoutPaths) -> Result<String> {
    crate::typst::paths::artifact_reference(&layout.root, &layout.results_path)
}

fn parse_page_anchor_entries(root: &Value) -> Result<HashMap<String, usize>> {
    let array = root
        .as_array()
        .ok_or_else(|| anyhow!("typst page sync output must be an array"))?;
    let mut pages = HashMap::new();

    for item in array {
        let Some(label) = item.get("label").and_then(Value::as_str) else {
            continue;
        };
        let Some(page) = item
            .get("page")
            .and_then(Value::as_u64)
            .and_then(|page| usize::try_from(page).ok())
        else {
            continue;
        };
        pages.entry(label.to_string()).or_insert(page);
    }

    Ok(pages)
}

fn root_relative(path: &Path, root: &Path) -> PathBuf {
    path.strip_prefix(root).unwrap_or(path).to_path_buf()
}

fn split_page_meta(items: &[Value]) -> Result<(String, Option<Value>)> {
    let page_meta_label = format!("<{PAGE_META_LABEL}>");
    let mut rest = Vec::new();
    let mut page_meta = None;
    for item in items {
        let label = item.get("label").and_then(Value::as_str);
        if label == Some(page_meta_label.as_str()) {
            if page_meta.is_none() {
                page_meta = item.get("value").cloned().map(flatten_text_fields);
            }
        } else {
            rest.push(item.clone());
        }
    }
    Ok((serde_json::to_string(&rest)?, page_meta))
}

/// Page-metadata keys whose value is prose that every consumer (navigation,
/// HTML `<title>`, feeds, the pages index) reads as a plain string.
const PAGE_META_TEXT_KEYS: [&str; 4] = ["title", "description", "summary", "author"];
/// Page-metadata keys holding a list of prose strings.
const PAGE_META_TEXT_LIST_KEYS: [&str; 1] = ["authors"];

/// Authors naturally write `title: [My page]`, or pass a template's content
/// argument straight into `<website-metadata>`. Typst serializes such values
/// as content trees, not strings, so flatten them to plain text once here
/// rather than in every reader.
fn flatten_text_fields(mut value: Value) -> Value {
    let Some(object) = value.as_object_mut() else {
        return value;
    };
    for key in PAGE_META_TEXT_KEYS {
        if let Some(field) = object.get_mut(key) {
            flatten_content_value(field);
        }
    }
    for key in PAGE_META_TEXT_LIST_KEYS {
        if let Some(Value::Array(items)) = object.get_mut(key) {
            items.iter_mut().for_each(flatten_content_value);
        }
    }
    value
}

fn flatten_content_value(value: &mut Value) {
    if value.get("func").is_some() {
        let mut text = String::new();
        content_plain_text(value, &mut text);
        *value = Value::String(text.split_whitespace().collect::<Vec<_>>().join(" "));
    }
}

/// Appends the visible text of a serialized Typst content tree. Elements with
/// no inline textual rendering (math, footnotes, spacing, images) contribute
/// nothing.
fn content_plain_text(value: &Value, out: &mut String) {
    match value.get("func").and_then(Value::as_str) {
        Some("space" | "linebreak" | "parbreak") => out.push(' '),
        Some("smartquote") => {
            let double = value.get("double").and_then(Value::as_bool).unwrap_or(true);
            out.push(if double { '"' } else { '\'' });
        }
        Some("equation" | "footnote") => {}
        _ => {
            if let Some(text) = value.get("text").and_then(Value::as_str) {
                out.push_str(text);
            } else if let Some(children) = value.get("children").and_then(Value::as_array) {
                children
                    .iter()
                    .for_each(|child| content_plain_text(child, out));
            } else if let Some(inner) = value.get("body").or_else(|| value.get("child")) {
                content_plain_text(inner, out);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_page_anchor_entries() {
        let pages = parse_page_anchor_entries(&serde_json::json!([
            {"label": "chunk-1", "page": 3}
        ]))
        .unwrap();

        assert_eq!(pages.get("chunk-1"), Some(&3));
    }

    #[test]
    fn split_page_meta_separates_setup_entries_from_page_metadata() {
        let setup = serde_json::json!([
            {"func":"metadata","value":{"echo":true},"label":"<calepin-config>"},
            {"func":"metadata","value":{"title":"T","pdf":false},"label":"<website-metadata>"}
        ]);

        let (setup_json, page_meta) = split_page_meta(setup.as_array().unwrap()).unwrap();

        let setup: Value = serde_json::from_str(&setup_json).unwrap();
        assert_eq!(setup.as_array().unwrap().len(), 1);
        assert_eq!(setup[0]["label"], "<calepin-config>");
        assert_eq!(
            page_meta,
            Some(serde_json::json!({"title": "T", "pdf": false}))
        );
    }

    fn page_meta_of(value: Value) -> Value {
        let items = serde_json::json!([
            {"func": "metadata", "value": value, "label": "<website-metadata>"}
        ]);
        split_page_meta(items.as_array().unwrap())
            .unwrap()
            .1
            .unwrap()
    }

    #[test]
    fn page_meta_content_title_becomes_plain_text() {
        let meta = page_meta_of(serde_json::json!({
            "title": {"func": "text", "text": "Using the template"},
            "translation_key": "template"
        }));

        assert_eq!(meta["title"], "Using the template");
        assert_eq!(meta["translation_key"], "template");
    }

    #[test]
    fn page_meta_rich_content_flattens_markup_and_drops_math() {
        // Shape Typst emits for `[It's _the_ #link("u")[guide] $x$ \ now]`.
        let meta = page_meta_of(serde_json::json!({
            "title": {"func": "sequence", "children": [
                {"func": "text", "text": "It"},
                {"func": "smartquote", "double": false},
                {"func": "text", "text": "s"},
                {"func": "space"},
                {"func": "emph", "body": {"func": "text", "text": "the"}},
                {"func": "space"},
                {"func": "link", "dest": "u", "body": {"func": "text", "text": "guide"}},
                {"func": "space"},
                {"func": "equation", "block": false, "body": {"func": "symbol", "text": "x"}},
                {"func": "space"},
                {"func": "linebreak"},
                {"func": "styled", "child": {"func": "text", "text": "now"}, "styles": "styles(..)"}
            ]},
            "description": {"func": "strong", "body": {"func": "text", "text": "Bold"}},
            "authors": [{"func": "text", "text": "Ada"}, "Grace"]
        }));

        assert_eq!(meta["title"], "It's the guide now");
        assert_eq!(meta["description"], "Bold");
        assert_eq!(meta["authors"], serde_json::json!(["Ada", "Grace"]));
    }

    #[test]
    fn page_meta_leaves_non_prose_dictionaries_alone() {
        let toc = serde_json::json!({"enabled": true, "depth": 2});
        let meta = page_meta_of(serde_json::json!({"title": "T", "toc": toc.clone()}));

        assert_eq!(meta["toc"], toc);
    }

    #[test]
    fn page_meta_title_omits_footnote_text() {
        // Shape Typst emits for `[Guide#footnote[Editorial note]]`.
        let meta = page_meta_of(serde_json::json!({
            "title": {"func": "sequence", "children": [
                {"func": "text", "text": "Guide"},
                {"func": "footnote", "body": {"func": "text", "text": "Editorial note"}}
            ]}
        }));

        assert_eq!(meta["title"], "Guide");
    }
}
