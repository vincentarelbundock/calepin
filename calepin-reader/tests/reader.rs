use calepin_reader::{Dialect, Notebook};
use serde_json::{json, Value};

fn parse(value: &Value) -> Result<Notebook, String> {
    Notebook::parse(&serde_json::to_vec(value).unwrap())
}

fn record() -> Value {
    json!({
        "nbformat": 4, "nbformat_minor": 5,
        "metadata": {"calepin": {"schema": 1, "store": {"x": 42}}},
        "cells": [
            {"cell_type": "markdown", "metadata": {}, "source": "prose"},
            {"cell_type": "code", "id": "abc", "source": ["x = 42\n", "x"], "execution_count": 1,
             "metadata": {"calepin": {"engine": "python", "label": "fit",
                                      "options": {"echo": false, "inline-output": true}}},
             "outputs": [
                 {"output_type": "stream", "name": "stdout", "text": ["hi\n", "there \n"]},
                 {"output_type": "execute_result", "metadata": {},
                  "data": {"application/json": [1, 2], "text/plain": "42"}}
             ]}
        ]
    })
}

#[test]
fn calepin_records_are_selected_by_index_id_or_label() {
    let book = parse(&record()).unwrap();
    assert_eq!(book.dialect, Dialect::Calepin);
    assert_eq!(book.store().unwrap()["x"], 42);
    for key in [json!(0), json!("fit"), json!({"id": "abc"})] {
        let cell = book.cell(&key).unwrap();
        assert_eq!(cell.source, "x = 42\nx");
        assert_eq!(cell.descriptor["position"], 1);
        assert_eq!(cell.descriptor["kind"], "inline");
        assert_eq!(cell.descriptor["options"]["echo"], false);
        // Saved text is returned as is, and JSON arrays stay arrays.
        assert_eq!(cell.outputs[0]["text"], "hi\nthere \n");
        assert_eq!(cell.outputs[1]["data"]["application/json"], json!([1, 2]));
    }
    assert!(book.cell(&json!("other")).is_err());
    assert!(book.cell(&json!(1)).is_err());
}

#[test]
fn unknown_calepin_schemas_read_as_plain_notebooks() {
    let mut value = record();
    value["metadata"]["calepin"]["schema"] = json!(99);
    let book = parse(&value).unwrap();
    assert_eq!(book.dialect, Dialect::Jupyter);
    assert!(book.store().is_none());
    assert_eq!(
        book.cell(&json!(0)).unwrap().descriptor["options"],
        json!({})
    );
}

#[test]
fn malformed_records_fail_without_panicking() {
    for raw in [
        b"null".as_slice(),
        b"{}",
        b"{",
        br#"{"nbformat":4,"metadata":{},"cells":[null]}"#,
    ] {
        assert!(Notebook::parse(raw).is_err());
    }
    let mut value = record();
    value["cells"][1]["source"] = json!(["hello", 2]);
    assert!(parse(&value).is_err());
}
