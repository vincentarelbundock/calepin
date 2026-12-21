# Calepin

Calepin brings executable code into native Typst documents so reports, papers, and slides can compute tables, numbers, and figures during rendering in a reproducible workflow. Learn more at https://vincentarelbundock.github.io/calepin/.

## Share computed outputs

```sh
calepin compile paper.typ
calepin export paper.typ -o analysis.ipynb
```

Export checks the saved computation without running the chunks. The file includes source code, hidden results, figures and store values. Review it before sharing.

Read it in another Calepin document with the existing runtime import.

```typst
#import "/.calepin/calepin.typ" as calepin
#let analysis = calepin.notebook.open(path("analysis.ipynb"))
#calepin.notebook.output(analysis, 0)
```

The [standalone Typst reader](calepin/src/assets/typst-runtime/reader/README.md) also works with Jupyter and Quarto 2 execution records. The [record specification](specs/notebook-runtime.md) covers local installation, compatibility and testing.
