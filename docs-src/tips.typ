#set document(title: [Tips & tricks])
#metadata((
  tags: ("tips", "notebooks", "websites"),
  summary: "Short recipes for common Calepin tasks: varying content between HTML and paged output, calling your own functions from printed Typst, and using the codly package with executed chunks.",
)) <website-metadata>

#title()

= Conditional output

Use `calepin-target` when a small piece of Typst should change between HTML and paged output:

```typ
#let target = sys.inputs.at("calepin-target", default: "paged")

#if target == "html" [
  This appears only in HTML.
] else [
  This appears in PDF, SVG, and PNG output.
]
```

= Using your own functions in printed Typst

With `results: "typst"`, the text a chunk prints is evaluated on its own, so it cannot see functions defined in your document. Calling one stops with an error such as `unknown variable: greet`.

Put the function in its own file:

```typ
// helpers.typ
#let greet(name) = [Hello, *#name*!]
```

Then import it in the same `print` that calls it:

````typ
```python
#| results: typst
print('''
#import "/helpers.typ": greet
#greet("Ada")
''')
```
````

The path must start with `/`, which stands for the project root. Each `print` is evaluated separately, so every one that calls the function needs the import. Your document can import the same file, so the function is only defined once.

= Using codly with executed chunks

#link("https://typst.app/universe/package/codly")[codly] installs its own `show raw:` rules. Calepin wraps echoed source in a labeled block *around* that `raw`, so without an override you get codly's frame nested inside Calepin's box.

One show rule fixes it. This is a complete document, using the default Calepin theme:

````typ
#import "/.calepin/calepin.typ" as calepin
#import "@preview/codly:1.3.0": *
#import "@preview/codly-languages:0.1.1": *

#show: calepin.document
#show: codly-init
#codly(languages: codly-languages)

// Hand the code to codly, and drop Calepin's own box from around it.
#show <calepin-input>: it => it.body

#calepin.setup(echo: true)

```python
import math
print(f"circumference: {2 * math.pi:.4f}")
```
````

Rendered result:

#let target = sys.inputs.at("calepin-target", default: "paged")

#if target == "html" [
  #html.elem("iframe", attrs: (
    src: "assets/codly.pdf",
    title: "Calepin chunk styled by codly",
    style: "display: block; width: 100%; height: min(40vh, 20rem); border: 1px solid var(--pico-muted-border-color); border-radius: var(--pico-border-radius);",
  ))[]
] else [
  #link("assets/codly.pdf")[Open the rendered PDF.]
]

Chunk output is untouched: it is not a `raw` element on the paged target, so codly never reaches it. The override reconstructs from `it.body` rather than re-emitting `it`; re-emitting would nest your rule around Calepin's default instead of replacing it. See #link("themes/styling.html")[Styling chunks] for the other labels and the full explanation.

Setting `theme = "typst"` removes Calepin's chrome everywhere at once, with no show rules at all. Chunks still execute either way.

== Palettes

A document that mixes executed chunks with ordinary fenced blocks shows one set of syntax colors:

````typ
```python
x = 41       # executed chunk: Calepin's palette
```

```rust
let x = 41;  // plain fence: Calepin's palette too
```
````

Calepin paints every fenced block it recognises, including one in a language it does not run, so the two already match. A package such as codly still reshapes the block, since its `show raw:` rules are installed after Calepin's, but the colors underneath are Calepin's either way.

Inline raw is the exception: Calepin's rules select block-level raw, so `` `x = 41` `` in a sentence keeps Typst's built-in palette. Calepin writes its own palette to `.calepin/syntax.tmTheme` on every build, so point Typst at that file when you want inline raw to match:

```typ
#set raw(theme: "/.calepin/syntax.tmTheme")
```

The file is regenerated from `highlight-light` on every build, so it follows your configured colors without being kept in sync by hand. Use `asset-dir`/`syntax.tmTheme` if you moved the asset directory.

This applies to any package that renders `raw` itself, not just codly.
