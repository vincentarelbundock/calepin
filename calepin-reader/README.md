# calepin-reader

Source of the WebAssembly plugin behind `calepin.notebook`, which reads saved Calepin and Jupyter notebooks in Typst. See the [user reference](../calepin/src/assets/typst-runtime/reader/README.md) and the [data format](../specs/notebook-runtime.md).

This crate is not published. The compiled `reader.wasm` is checked in and ships inside the `calepin` crate and the `calepin` Typst package, so ordinary builds need only a native Rust toolchain. After changing the reader, install the target once, rebuild the plugin and commit it.

```sh
rustup target add wasm32-unknown-unknown
make reader-wasm
cargo test -p calepin-reader
make build
uv run calepin/tests/notebooks.py
```

The plugin uses the Typst minimal byte protocol. Typst loads each notebook with `plugin.transition`. All queries after initialization are read-only.
