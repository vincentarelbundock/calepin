# Calepin

**Documentation, installation, and tutorials: <https://vincentarelbundock.github.io/calepin>**

Calepin turns standard Typst documents into computational notebooks and static websites. Write prose, executable code chunks, and inline computations in a single `.typ` file; figures, tables, and numbers are computed at render time instead of pasted in by hand. Calepin supports Python, R, Julia, and shell code, along with diagram tools such as Mermaid, Graphviz, TikZ, and D2. It renders single documents to PDF or HTML, and builds entire websites, from a simple blog to a multi-section documentation site with themes, layouts, and navigation.

## This package is a compatibility shim

Typst deliberately sandboxes packages, so no Typst package can run Python, R, or any other external program by itself. Code execution requires the `calepin` command-line application, which is what users will want in most cases:

```sh
calepin compile paper.typ
```

This package exists so that the *same document* also degrades gracefully when compiled with the plain `typst` application (the CLI, the web app, or a collaborator's machine without Calepin). In that case, nothing is executed: code chunks render as static highlighted listings, cross-references and page listings resolve to placeholders instead of breaking the compile, and a one-time banner explains that results are missing.

When you compile with the `calepin` application, this shim is never loaded: the CLI transparently swaps the import below for its own generated runtime, and chunks execute for real.

## Minimal example

````typst
#import "@preview/calepin:0.2.0" as calepin
#show: calepin.document

= My analysis

```python
x = 21
print(x * 2)
```
````

The same import line works with both `typst compile` (static fallback) and `calepin compile` (executed results).

To suppress the fallback banner under plain `typst`:

```typst
#calepin.setup(fallback-warning: false)
```

## Reading saved results

The `notebook` module works under plain `typst` too. It displays the code and outputs saved in a Jupyter notebook, including one written by `calepin export`, and never runs any code:

```typst
#import "@preview/calepin:0.2.0" as calepin

#let book = calepin.notebook.open(path("analysis.ipynb"))
#calepin.notebook.code(book, 0)
#calepin.notebook.output(book, 0)
```

See the [module reference](https://github.com/vincentarelbundock/calepin/blob/main/calepin/src/assets/typst-runtime/reader/README.md).

## Versioning

This package tracks Calepin's public Typst API (`document`, `setup`, `chunk`, `inline`, `results`, `store`, `pages`, `elements`, `notebook`), not the CLI release cadence. New versions are published only when that API surface changes.
