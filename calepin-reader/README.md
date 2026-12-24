# calepin-reader

Read saved nbformat 4 computations from Calepin, Quarto 2 and Jupyter. The native CLI uses this crate to verify the notebook against its execution plan. The [`calepin.notebook` Typst module](../calepin/src/assets/typst-runtime/reader) and [browser adapter](reader.mjs) both use the same compiled WebAssembly module.

## Browser or worker

Copy `reader.mjs` and [reader.wasm](../calepin/src/assets/typst-runtime/reader/reader.wasm) from the same revision. The adapter has no npm dependencies. Supply a compiled WebAssembly module or the bytes of the bundled plugin. Use the application's own trusted copy of the plugin.

```js
import { createReader } from "./reader.mjs";

const open = await createReader(await (await fetch("./reader.wasm")).arrayBuffer());
const book = open(await (await fetch("./paper.ipynb")).arrayBuffer());
const first = book.restore(0);
console.log(book.dialect, first.source, first.items);
```

Compile once. Each call to `open` creates an independent instance. Pass notebook JSON text, an ArrayBuffer or a Uint8Array. Large notebooks can be parsed in a worker. Drop references to the book to let the browser reclaim its memory.

| Method | Result |
|---|---|
| `cells()`, `describe(key)` | Code cell descriptors, including original position, normalized options and output count |
| `source(key)`, `outputs(key)` | Source text and nbformat outputs, including all MIME alternatives |
| `metadata()`, `metadata(key)` | Original notebook or cell metadata, including unknown fields |
| `restore(key)` | Descriptor plus source and ordered presentation items. Missing labels return null. |
| `isStale(key, source)` | Exact comparison with saved source after joining line arrays |
| `image(key, index = 0, web = true)` | An object containing `mime` and a Uint8Array named `bytes`. PDF requires a web alternative unless web is false. |
| `file(name)` | Bytes of a named embedded Q2 supporting file, checked against its declared length |
| `value(name, fallback)` | Calepin store value or fallback |

A key is a zero-based code index, label, or explicit ID such as `{ id: "abc" }`. Duplicate labels require an ID or index. Errors throw. Use `outputs` for the full bundle when `restore` folds a Calepin expression into a text stream.

The reader never starts kernels, loads external resources, or executes notebook markup. Treat returned text, paths, HTML and SVG as untrusted. Render plain text as text and display images through an image element. The caller decides whether to run a document. Source comparison alone cannot detect changes in data, execution environments or dependencies.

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
node calepin-reader/tests/browser.mjs
make build
uv run calepin/tests/notebooks.py
```

The plugin uses the Typst minimal byte protocol. Typst loads each notebook with `plugin.transition`. The browser implements the same two host callbacks. All queries after initialization are read-only. The CLI ships the checked-in binary, so ordinary builds need only a native Rust toolchain.

To check the upstream Q2 export fixtures, pass the checkout directory as an optional argument to `node calepin-reader/tests/browser.mjs ../q2`. To package both Rust crates locally, use `cargo package -p calepin-reader -p calepin`. Publish the reader first if releasing to a Cargo registry.
