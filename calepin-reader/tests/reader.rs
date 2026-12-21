use calepin_reader::{Dialect, Notebook};
use serde_json::{json, Value};

const Q2: &[u8] = include_bytes!("quarto.ipynb");

fn parse(value: Value) -> Notebook {
    Notebook::parse(&serde_json::to_vec(&value).unwrap()).unwrap()
}

#[test]
fn quarto_flat_options_ids_and_assets() {
    let book = Notebook::parse(Q2).unwrap();
    assert_eq!(book.dialect, Dialect::Quarto2);
    assert_eq!(book.metadata["quarto_future"], json!([1, 2]));
    let cell = book.cell(&json!("fit")).unwrap();
    assert_eq!(cell.source, "x = 42\nx");
    assert!(!cell.is_stale("x = 42\nx"));
    assert_eq!(
        cell.descriptor["options"],
        json!({"fig-width":7,"echo":false})
    );
    assert_eq!(cell.metadata["quarto_future"], "retained");
    assert_eq!(cell.descriptor["quarto_cell_id"], "0-abc-fit");
    assert_eq!(cell.outputs[0]["text"], "hi\nthere");
    assert_eq!(cell.outputs[1]["data"]["application/json"], json!([1, 2]));
    assert_eq!(
        book.cell(&json!({"id":"xyz"})).unwrap().descriptor["kind"],
        "inline"
    );
    assert_eq!(book.file("assets/data.txt").unwrap(), b"abc");
    assert!(book.file("../assets/data.txt").is_err());
    assert_eq!(
        book.restore(&json!("fit")).unwrap().unwrap()["items"][1]["data"]["application/json"],
        json!([1, 2])
    );
}

#[test]
fn managed_events_restore_diagnostics_and_output_order() {
    let mut record: Value = serde_json::from_slice(Q2).unwrap();
    record["metadata"] = json!({"calepin":{"schema":1,"store":{"x":42}}});
    record["cells"].as_array_mut().unwrap().truncate(1);
    record["cells"][0]["metadata"] = json!({"calepin":{"engine":"python","label":"fit","options":{"echo":false,"inline-output":true},"events":[{"source":"x = 42"},{"output":0,"diagnostic":"warning"},{"source":"x"},{"output":1}]}});
    record["cells"][0]["outputs"][0]["text"] = json!("hi\nthere \n");
    let book = parse(record.clone());
    assert_eq!(book.cells()[0].outputs[0]["text"], "hi\nthere \n");
    assert_eq!(book.dialect, Dialect::Calepin);
    assert_eq!(book.store().unwrap()["x"], 42);
    assert_eq!(book.cells()[0].descriptor["kind"], "inline");
    let chunk = book.restore(&json!("fit")).unwrap().unwrap();
    assert_eq!(
        chunk["items"][1],
        json!({"type":"diagnostic","level":"warning","text":"hi\nthere"})
    );
    assert_eq!(chunk["items"][3]["text"], "42");
    assert!(book.restore(&json!("other")).unwrap().is_none());
    record["cells"][0]["metadata"]["calepin"]["events"][1]["output"] = json!(1);
    assert!(parse(record).restore(&json!("fit")).is_err());
}

#[test]
fn unsupported_extension_versions_remain_plain_notebooks() {
    let mut record: Value = serde_json::from_slice(Q2).unwrap();
    record["metadata"]["quarto_record_version"] = json!(2);
    record["metadata"]["calepin"] = json!({"schema":99,"store":{"x":1}});
    let book = parse(record);
    assert_eq!(book.dialect, Dialect::Jupyter);
    assert!(book.store().is_none());
    assert!(book.file("assets/data.txt").is_err());
    assert_eq!(book.cells()[0].descriptor["options"], json!({}));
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
    let mut record: Value = serde_json::from_slice(Q2).unwrap();
    record["metadata"]["quarto_files"]["assets/data.txt"]["size"] = json!(5);
    assert!(parse(record.clone()).file("assets/data.txt").is_err());
    record["cells"][0]["source"] = json!(["hello", 2]);
    assert!(Notebook::parse(&serde_json::to_vec(&record).unwrap()).is_err());
}
