//! Both Typst and the browser adapter use the same byte protocol. Only init
//! writes to memory retained between calls. Typst invokes it via transition.
use super::*;
use std::cell::RefCell;
use wasm_minimal_protocol::{initiate_protocol, wasm_func};

initiate_protocol!();
thread_local! {
    static BOOK: RefCell<Option<Notebook>> = const { RefCell::new(None) };
}

// Apply terminal semantics only for display. Raw notebook queries stay lossless.
#[wasm_func]
fn plain(bytes: &[u8]) -> Result<Vec<u8>> {
    let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
    Ok(plain_text(text).into_owned().into_bytes())
}

#[wasm_func]
fn init(bytes: &[u8]) -> Result<Vec<u8>> {
    let book = Notebook::parse(bytes)?;
    BOOK.with(|b| b.replace(Some(book)));
    Ok(Vec::new())
}

fn with_book(f: impl FnOnce(&Notebook) -> Result<Vec<u8>>) -> Result<Vec<u8>> {
    BOOK.with(|b| f(b.borrow().as_ref().ok_or("Open a notebook first")?))
}

fn parse(bytes: &[u8]) -> Result<Value> {
    serde_json::from_slice(bytes).map_err(|e| e.to_string())
}

#[wasm_func]
fn query(request: &[u8]) -> Result<Vec<u8>> {
    let q = parse(request)?;
    with_book(|book| {
        let key = &q["key"];
        let value = match q["op"].as_str() {
            Some("info") => {
                json!({
                    "dialect": book.dialect.name(),
                    "store": book.store().cloned().unwrap_or_default(),
                    "generation": book.metadata["calepin"]["generation"]
                })
            }
            Some("metadata") => return Ok(book.metadata.to_string().into_bytes()),
            Some("list") => json!(book
                .cells()
                .iter()
                .map(|cell| &cell.descriptor)
                .collect::<Vec<_>>()),
            Some("restore") => book.restore(key)?.unwrap_or(Value::Null),
            Some("thumbnail") => {
                for cell in book.cells() {
                    // A blog listing can publish a thumbnail automatically.
                    // Hidden outputs remain available for explicit reads.
                    if book.dialect == Dialect::Calepin
                        && cell.descriptor["options"]["results"] == "hide"
                    {
                        continue;
                    }
                    for output in &cell.outputs {
                        if let Some(mime) = image_mime(output, true) {
                            return Ok(json!({"mime":mime,"value":output["data"][mime]})
                                .to_string()
                                .into_bytes());
                        }
                    }
                }
                Value::Null
            }
            Some(op) => {
                let cell = book.cell(key)?;
                match op {
                    "describe" => cell.descriptor.clone(),
                    "cell_metadata" => cell.metadata.clone(),
                    "source" => json!(cell.source),
                    "outputs" => {
                        return serde_json::to_vec(&cell.outputs).map_err(|e| e.to_string())
                    }
                    "stale" => {
                        json!(cell.is_stale(q["source"].as_str().ok_or("Expected source text")?))
                    }
                    _ => return Err("Unknown notebook query".into()),
                }
            }
            None => return Err("Missing notebook query".into()),
        };
        Ok(value.to_string().into_bytes())
    })
}

// A length-prefixed MIME string followed by the raw image, with no JSON
// serialization of binary data on the way out.
#[wasm_func]
fn image(request: &[u8]) -> Result<Vec<u8>> {
    let q = parse(request)?;
    let index = q["index"]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or("Invalid index for image")?;
    with_book(|book| {
        let (mime, bytes) = book.cell(&q["key"])?.image(index, q["web"] == true)?;
        let mut result = Vec::with_capacity(mime.len() + 1 + bytes.len());
        result.push(mime.len() as u8);
        result.extend_from_slice(mime.as_bytes());
        result.extend(bytes);
        Ok(result)
    })
}

#[wasm_func]
fn decode64(bytes: &[u8]) -> Result<Vec<u8>> {
    decode(bytes)
}

#[wasm_func]
fn encode64(bytes: &[u8]) -> Result<Vec<u8>> {
    Ok(STANDARD.encode(bytes).into_bytes())
}

#[wasm_func]
fn file(key: &[u8]) -> Result<Vec<u8>> {
    let name = std::str::from_utf8(key).map_err(|e| e.to_string())?;
    with_book(|book| book.file(name))
}
