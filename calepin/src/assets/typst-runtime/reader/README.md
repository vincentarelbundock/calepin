# ipynb

Read a saved Jupyter notebook or a Quarto 2 or Calepin execution record with Typst 0.15 or later. No kernel or Calepin installation is required. Run the notebook in its original environment and save its outputs before importing it.

```typst
#import "@preview/ipynb:0.1.0" as nb

#let book = nb.load(json("analysis.ipynb"))
#nb.code(book, 0)
#nb.output(book, 0)
```

Pass a zero-based code cell index, an explicit Jupyter ID such as `(id: "cell-2")`, or a Calepin or Quarto label. Markdown and raw cells do not count. Use `#repr(nb.list(book))` to inspect the available selectors. When two cells share a label, use an index or ID.

- `nb.code(book, key, lang: auto)` shows source code.
- `nb.output(book, key)` renders all stored outputs in order. Use `index: 0` to select the first output and optionally `mime: "text/plain"` to choose a representation.
- `nb.image(book, key, index: 0, width: 100%, alt: none)` selects among images only. Wrap the result in a Typst figure for a caption and reference.
- `nb.thumbnail(book, width: 100%, alt: none)` returns the first SVG, PNG or JPEG in the notebook, or `none` if there is no suitable image.
- `nb.data(book, key, index: 0, mime: "application/json")` returns a value from a rich output. The index counts all outputs. JSON arrays stay arrays.
- `nb.value(book, "n", default: 0)` reads a Calepin store key. The default is optional.

The reader handles SVG, PNG, JPEG and paged PDF images. For HTML, include a second image representation alongside PDF. Text and errors render literally. The reader never evaluates code, markup or scripts from the notebook. Widgets, external assets and engine-specific supporting files require a static representation in the output bundle.

The included WebAssembly codec is the unmodified `src/based.wasm` from [based 0.2.0](https://typst.app/universe/package/based/) by Eric Biedert, distributed under the MIT license in LICENSE-based.
