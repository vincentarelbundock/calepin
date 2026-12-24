# `calepin.notebook`

Read a saved Jupyter notebook or a Quarto 2 or Calepin execution record with Typst 0.15 or later. The module is part of the `calepin` Typst package and of the runtime that the Calepin CLI writes. No kernel or Calepin installation is required. Run the notebook in its original environment and save its outputs before importing it.

```typst
#import "@preview/calepin:0.2.0": notebook as nb

#let book = nb.open(path("analysis.ipynb"))
#nb.code(book, 0)
#nb.output(book, 0)
```

Pass a zero-based code cell index, an explicit Jupyter ID such as `(id: "cell-2")`, or a Calepin or Quarto label. Markdown and raw cells do not count. Use `#repr(nb.list(book))` to inspect the available selectors. When two cells share a label, use an index or ID.

- `nb.open(path("analysis.ipynb"))` reads a file relative to the caller. `nb.load` also accepts bytes or an already parsed dictionary.
- `book.dialect` is `"calepin"`, `"quarto2"` or `"jupyter"`.
- `nb.describe(book, key)` returns a cell descriptor with normalized options. `nb.restore(book, key)` includes source and ordered items.
- `nb.source(book, key)` returns source text. `nb.stale(book, key, text)` compares it to the supplied source.
- `nb.metadata(book)` and `nb.metadata(book, key: 0)` return original document and cell metadata.
- `nb.file(book, name)` reads a Q2 embedded supporting file as bytes. External files are never fetched.
- `nb.code(book, key, lang: auto)` shows source code.
- `nb.output(book, key)` renders all stored outputs in order. Use `index: 0` to select the first output and optionally `mime: "text/plain"` to choose a representation.
- `nb.image(book, key, index: 0, width: 100%, alt: none)` selects among images only. Wrap the result in a Typst figure for a caption and reference.
- `nb.thumbnail(book, width: 100%, alt: none)` returns the first SVG, PNG or JPEG in the notebook, or `none` if there is no suitable image.
- `nb.data(book, key, index: 0, mime: "application/json")` returns a value from a rich output. The index counts all outputs. JSON arrays stay arrays.
- `nb.value(book, "n", default: 0)` reads a Calepin store key. The default is optional.

The reader handles SVG, PNG, JPEG and paged PDF images. For HTML, include a second image representation alongside PDF. Text and errors render literally. The reader never evaluates code, markup or scripts from the notebook. Widgets, external assets and engine-specific supporting files require a static representation in the output bundle.

The bundled plugin is built from [calepin-reader](https://github.com/vincentarelbundock/calepin/tree/main/calepin-reader) with `make reader-wasm`.
