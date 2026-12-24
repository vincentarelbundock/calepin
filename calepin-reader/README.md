# calepin-reader

Read saved nbformat 4 computations from Calepin, Quarto 2 and Jupyter. The native CLI uses this crate to verify the notebook against its execution plan. The [`calepin.notebook` Typst module](../calepin/src/assets/typst-runtime/reader) uses it as a compiled WebAssembly module.

## Native Rust

```rust
use calepin_reader::Notebook;
use serde_json::json;

let book = Notebook::parse(include_bytes!("tests/quarto.ipynb"))?;
let cell = book.cell(&json!("fit"))?;
assert_eq!(cell.descriptor["options"]["echo"], false);
# Ok::<(), String>(())
```

The reader detects Calepin schema 1 and Q2 record version 1 from document metadata. Other versions use ordinary Jupyter semantics. The data format and compatibility boundaries are documented in the [specification](../specs/notebook-runtime.md).

## Build and test

From the monorepo root, install the target once and rebuild the plugin when changing the reader.

```sh
rustup target add wasm32-unknown-unknown
make reader-wasm
cargo test -p calepin-reader
make build
uv run calepin/tests/notebooks.py
```

The plugin uses the Typst minimal byte protocol. Typst loads each notebook with `plugin.transition`. All queries after initialization are read-only. The CLI ships the checked-in binary, so ordinary builds need only a native Rust toolchain.

To package both Rust crates locally, use `cargo package -p calepin-reader -p calepin`. Publish the reader first if releasing to a Cargo registry.
