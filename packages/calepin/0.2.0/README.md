# Calepin

Compile existing Calepin documents with the [native CLI](https://vincentarelbundock.github.io/calepin) to execute code. Plain Typst still displays code as static listings. To display saved computations without running the original code, use the new `notebook` module.

```typst
#import "@preview/calepin:0.2.0": notebook

#let book = notebook.load(json("analysis.ipynb"))
#notebook.output(book, 0)
```

The module re-exports [ipynb](https://typst.app/universe/package/ipynb/). It accepts nbformat 4 notebooks and reads embedded outputs only. Existing listings and setup calls keep the behavior of Calepin 0.1.0.
