# calepin-reader

Source of the small WebAssembly plugin that the Calepin library uses for what Typst cannot do itself: decoding and encoding base64 images, and cleaning up text written for a terminal. The notebooks themselves are read in Typst, by `reader/record.typ`. See the [user reference](../calepin/src/assets/typst-runtime/reader/README.md) and the [data format](../specs/notebook-runtime.md).

This crate is not published. The compiled `reader.wasm` is checked in and ships inside the `calepin` crate and the `calepin` Typst package, so ordinary builds need only a native Rust toolchain. After changing the plugin, install the target once, rebuild the plugin and commit it.

```sh
rustup target add wasm32-unknown-unknown
make reader-wasm
cargo test -p calepin-reader
make build
uv run calepin/tests/notebooks.py
```

The plugin uses the Typst minimal byte protocol. It keeps no state between calls.
