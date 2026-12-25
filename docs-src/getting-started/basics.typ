#import "/.calepin/calepin.typ" as calepin
#show: calepin.document

#set document(title: [Basics])
#metadata((tags: ("getting started", "notebooks", "overview"))) <website-metadata>

#calepin.setup(
  echo: true,
  eval: true,
  results: "verbatim",
)

#title()

_Calepin_ turns ordinary Typst documents into computational notebooks. You write prose, equations, figures, tables, and page layout in Typst, then place executable code directly in the same `.typ` file. When you run `calepin compile notebook.typ`, _Calepin_ scans the document for chunks, runs them, stores their results, and asks Typst to render the final document with those results inserted in place.

= Standard Typst

A _Calepin_ notebook is still a standard Typst document. Headings, paragraphs, lists, math, links, functions, variables, and layout rules are normal Typst. The notebook behavior comes from a small set of imported helper functions and from fenced code blocks that _Calepin_ sees before Typst renders the document.

That means a notebook can begin like any other Typst file:

````typ
#import "/.calepin/calepin.typ" as calepin
#show: calepin.document

#set document(title: [My analysis])

= Introduction

This is regular Typst prose. The expression #math.equation(alt: "pi r squared", block: false, $pi r^2$) is regular Typst math.
````

During compilation, _Calepin_ creates a regenerable `.calepin` directory beside the document. The generic import above loads the generated Typst runtime and stored results from that directory.

You can also write `#import "@preview/calepin:0.2.0" as calepin`. `calepin compile` treats both imports the same way. With the package, the document also compiles on a computer without Calepin, as explained in #link("../notebooks/code_execution.html#sharing-saved-outputs")[Sharing saved outputs].

= Code chunks

The simplest executable chunk is an ordinary fenced code block named after its language. _Calepin_ runs the block and places the captured output below the source:

````typ
```python
print(40 + 2)
```
````

```python
print(40 + 2)
```

Languages run in persistent sessions, so variables defined in one chunk are available in later chunks:

````typ
```python
x = 41
```

```python
print(x + 1)
```
````

```python
x = 41
```

```python
print(x + 1)
```

Set document-wide defaults with `#calepin.setup(...)`. For example, this page uses `results: "verbatim"` so console output is shown as plain text. Other pages use `results: "render"` when plots, rich values, or Typst output should be rendered more fully.

= Inline results

Inline code is for computed values that belong inside a sentence. The common pattern is to create a short alias once, then call it where the result should appear:

````typ
#let py = calepin.inline.with("python")

The answer is #py[`print(40 + 2)`].
````

#let py = calepin.inline.with("python")

The answer is #py[`print(40 + 2)`].

The #link("../index.html#a-simple-computational-notebook")[simple computational notebook] on the homepage combines these pieces in one complete, copyable file.

= Plain Typst preview

Run Calepin once to generate the runtime and results:

```sh
calepin compile paper.typ
```

Afterward, ordinary Typst tooling can render the original notebook without extra `--input` arguments:

```sh
typst compile paper.typ
```

The generic import uses the artifacts from the most recently compiled or watched notebook when Calepin itself is not driving Typst. The document show rule replaces executable raw fences with their stored results, so ordinary Typst edits refresh normally in the preview.

Typst tooling does not evaluate notebook code. After changing Python, R, Julia, shell, Jupyter, or diagram code, run Calepin again, or keep `calepin watch paper.typ --eval-only` running to refresh the results when the computational fingerprint changes. A stored result is shown only while its chunk's code is unchanged. A chunk you add or edit since the last run shows its source without output until Calepin runs again. Unlabeled chunks are matched to their results by position, so inserting one above existing chunks also blanks the outputs of the unlabeled chunks below it until the next run; giving chunks a `label` keeps their outputs visible.

Compiling another notebook changes the generic import's active fallback. When several notebook previews must remain independent, use the generated notebook-specific facade:

````typ
#import "/.calepin/paper/calepin.typ" as calepin
#show: calepin.document
````

For `chapters/intro.typ`, the corresponding path is `/.calepin/chapters/intro/calepin.typ`. A notebook-specific facade always uses that notebook's artifacts and ignores which notebook is active. Both import forms continue to work when Calepin drives Typst; Calepin's internal inputs take precedence for the generic form.

= Notebooks in subfolders

By default, a notebook's folder is its whole project: `/`-paths resolve from that folder, imports cannot reach above it, `.calepin/` is created there, and code chunks run there. For a project organized in subfolders, such as a book with shared files at the top,

```
myproject/
  template.typ
  refs.bib
  data/survey.csv
  chapters/intro.typ
```

pass the project folder with `--root`:

```sh
calepin compile --root . chapters/intro.typ
```

`chapters/intro.typ` can then `#import "../template.typ"`, `/refs.bib` means `myproject/refs.bib`, and the artifacts live under `myproject/.calepin/chapters/intro/`. The rendered output, and any relative output path you pass, still goes beside the notebook. This matches how plain Typst sees the project with `typst compile --root .`, and how website builds work.

`--root` does not change where code runs. Code chunks still run in `chapters/`, so `read.csv("data/survey.csv")` looks for `chapters/data/survey.csv`. To run code from the project folder instead, add `--execute-dir`:

```sh
calepin compile --root . --execute-dir . chapters/intro.typ
```

The two options are independent, and each keeps its default when omitted. `execute-dir` can also be set in #link("config.html")[`config.toml`]; the flag takes precedence. Both flags work with `calepin watch` too. For a website, the root is always the website source directory, and `execute-dir` comes from its `calepin.toml`.


Avoid wildcard imports such as `#import "/.calepin/calepin.typ": *`: the exported `document` adapter would shadow Typst's built-in `document` element and break rules such as `#set document(...)`.

See #link("../editors.html")[Editor integration] for editor-specific setup. Deleting `.calepin` removes the generated runtime and results; run `calepin compile` again before restarting the preview.
