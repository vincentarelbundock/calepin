# Notebook records and the standalone reader

## Ownership

The native CLI queries a Typst document for executable chunks, runs them, and writes one nbformat 4.5 notebook per document. Typst handles typesetting. The `notebook` module of the `calepin` Typst package reads saved output from Jupyter and Calepin. It works with plain Typst and does not start a kernel.

The original Typst document remains authoritative for prose, themes, computation order and references. The saved notebook contains code cells and outputs. An R and Python document can be viewed in Jupyter, but running it in a single kernel will not reproduce the mixed-engine session.

## Before upgrading

The first compile runs the code again. Check for chunks that write files, update databases or call paid services before rebuilding. If results are expensive or impossible to reproduce, keep a copy of the entire project including the hidden `.calepin` directory (or your custom asset directory), external inputs and rendered files. Keep the previous CLI binary with that copy. Git normally excludes the cache.

Old `.typ` files work without changes. Everything in `.calepin` is generated, and the CLI rebuilds it after an upgrade. Switching binaries in one working directory can rerun the code in either direction.

## Build and use

Existing documents retain the same Calepin imports, fences, options, references and store syntax. Recompile once to regenerate old caches. The CLI does not read old results. It replaces an old `results.json` and deletes its `figures` directory, so a document cannot show an outdated figure.

```sh
calepin compile paper.typ
calepin export paper.typ --output analysis.ipynb
```

The destination defaults to `paper.ipynb`. Use the same project root, config, execution directory and overrides as the original build. Export reruns the Typst metadata query and checks for a complete, current record. It refuses missing, modified or stale results without running any computation. Export applies display-only changes to the verified snapshot in memory. It leaves the active watch files and cache untouched. Strict export rejects missing engines while allowing chunks with evaluation disabled. Use `--force` to replace an existing destination. Export includes hidden code, outputs and store values, and prints a note when there are any. Review them before sharing.

### One library

The [library](../calepin/src/assets/typst-runtime) is a single set of Typst files. The CLI embeds it and copies it to `.calepin/runtime`. The `calepin` package on Typst Universe contains the same files. Only `active.typ`, which says where to find saved results, differs between the two.

- In a project, the CLI passes the location of the current results through `sys.inputs`. Editor previews use the notebook that was rendered last.
- With plain Typst, a document names its own results. A package can only open project files through a `path` value.

```typst
#import "@preview/calepin:0.2.0"
#show: calepin.document.with(results: path("paper.ipynb"))
```

Write that file with `calepin export paper.typ`. The document then shows the same figures, outputs and stored values with `typst compile paper.typ`, on a computer without Calepin, Python or R. Plain Typst checks the ordered chunk labels, execution options, document store initializers, and the engine and source of enabled chunks against the export. It compares execution directives as text, so an equivalent change of spelling can also require a fresh export. It cannot check external files or changes to CLI arguments. A mismatch hides all saved outputs, including inline and relocated results, and makes store reads fail. Without `results`, chunks appear as listings with a notice, and references to their figures still resolve. In plain Typst, `calepin.store.get` needs a `context`. Under Calepin, the results of the current build always win over `results`.

`calepin` is the only package published to Typst Universe. Version 0.2.0 is not published yet. The CLI uses its own copy of the library whatever version a document imports, so a fix in the library reaches CLI users without a new package version. To try the package with plain Typst, run the following from the repository root.

```sh
make typst-package
typst compile --package-path dist/typst report.typ
```

The `notebook` module reads any saved notebook. Place `analysis.ipynb` next to `report.typ`.

```typst
#import "@preview/calepin:0.2.0": notebook as nb
#let analysis = nb.open(path("analysis.ipynb"))
#nb.code(analysis, 0)
#nb.output(analysis, 0)
```

See the [reader reference](../calepin/src/assets/typst-runtime/reader/README.md) for the full API. Use a Typst path value to resolve the file relative to the calling document. Code indices exclude Markdown and raw cells. Explicit IDs and labels are separate selectors. Labels come from Calepin metadata. Ambiguous labels require an index or ID. Stored values are available only for records carrying Calepin store metadata.

## Shared reader

One Typst file, `reader/record.typ`, parses every notebook, both for `calepin.notebook` and for the results of the document itself. It uses Typst's native JSON reader and indexes the code cells by ID and label. It takes the notebook as bytes, because Typst remembers their hash: all chunks, generation checks, store lookups and source previews share one parsed copy. Outputs are checked and prepared only when they are displayed, including results requested elsewhere with `calepin.results`. Hidden outputs stay in the notebook.

A small WebAssembly plugin does what Typst cannot: it decodes and encodes base64, and cleans up text written for a terminal. Its source is the [reader crate](../calepin-reader), which is not published on its own. The CLI does not link to it.

Labels, engines and options come from `metadata.calepin`. Kernel, location and unknown metadata stay accessible. Unknown extension versions fall back to standard Jupyter display. The managed Calepin runtime requires its own schema.

## Persistence contract

Write [nbformat 4.5](https://nbformat.readthedocs.io/en/latest/format_description.html) with a separately versioned Calepin extension. The standalone reader accepts nbformat 4 notebooks and ignores unknown Calepin extension versions. The managed runtime requires its own schema.

| Location | Contents |
|---|---|
| `metadata.calepin` | Extension schema 1, CLI version, root-relative input, generation (a hash of the record), completed store and initializer checks |
| `cells` | One code cell per resolved chunk in order, including skipped and unavailable chunks |
| `cell.id` | `cp-` and the first 32 lowercase hex digits of SHA-256 of the UTF-8 label. Duplicate IDs fail publication. |
| `cell.source` | Canonical executable source |
| `cell.metadata.calepin` | Label, engine, evaluation flag, preview inputs, status, resolved display options, cross-reference labels and optional ordered events |
| `cell.outputs` | Standard streams, errors, display data and expression results |
| `output.metadata.calepin_mime` | Optional preferred image MIME for a rich bundle |
| `execution_count` | Kernel count when available from an expression result, otherwise null |

Source and multiline text are written as strings. The generic reader also joins arrays of lines, preserving newlines. A structured JSON array stays an array. Native plots are read from temporary execution files. SVG is UTF-8 text. PNG, JPEG and PDF are base64 strings. A Jupyter cell may provide multiple representations. The bridge keeps the bundle and original output type. Table chunks still suppress stray plots. Native stdout keeps its line endings in standard streams. The renderer applies the current results mode, including Typst markup.

Calepin saves the final state of Jupyter displays after clears and updates within a chunk. If a later chunk updates a display from an earlier chunk, compilation stops. Keep the display and its updates in the same chunk.

### Statement interleaving

For shared documents, `metadata.calepin.initializers` lists keys declared by the document. A true value means the declaration must match the saved store. A false value marks a value replaced by a command line override. A dictionary applies the same checks to individual fields. Each cell's `preview-inputs` records execution settings and the relevant fence directives. Plain Typst treats exports missing these checks as outdated. Repeating `calepin export` refreshes the checks on a valid cache hit.

A cell with source segments or diagnostics has `metadata.calepin.events`. Each source segment carries exact text. Other events refer to zero-based output positions in order. A warning or message is stored as a standard stderr stream with its severity on the referring event.

```json
[
  {"source": "x <- 1\n"},
  {"output": 0, "diagnostic": "warning"},
  {"source": "print(x)"},
  {"output": 1}
]
```

The managed runtime reconstructs statement ordering and relocation from this map. Generic readers can ignore it. No output data is duplicated in the map.

### Rendering and trust

The standalone reader renders code in a block containing inline raw text. This keeps imported source outside Calepin's executable fence query. Output text, Typst markup and Markdown are literal. The reader does not evaluate input code, follow saved paths, inject notebook HTML or run widgets. Use static alternatives for rich displays requiring browser scripts. A supplied notebook is a snapshot and makes no freshness claim about an adjacent source file.

Choose the preferred supported image first, then SVG, PNG, JPEG and paged PDF. HTML uses data URLs and skips PDF. A PDF-only image requires another representation for HTML. Paged output passes SVG bytes directly to Typst and decodes binary formats with the plugin. Image decoding is lazy. Large notebooks still incur JSON parsing cost.

Calepin saves the first visible figure of each document as `thumbnail.svg`, `.png` or `.jpg` and lists it as `thumbnail` in `calepin.pages()`. It also names the file in a small `results.json`, because every `blog.typ` created by 0.0.67 or earlier looks for a figure there. That file holds no results. Listing thumbnails skip cells with hidden results. The notebook still contains those outputs.

### Cache lifecycle

Builds of the same document take turns. A second `compile` waits for the first, then reuses its results, so the code runs once. A `watch` command holds the lock only while it checks or runs code, so you can compile while it waits for changes. The lock is `build.lock` in the document's artifact directory, and the operating system releases it if the process dies. Filesystems without locks skip this protection.

Typst entry files live beside the source. `watch`, `export` and script extraction use names of their own, so no command deletes files another one needs. The next run removes what a killed process left behind. A website build takes one lock for the whole site. It does not coordinate with commands that build a single page of that site, so avoid running both at once.

The execution fingerprint covers labels, engines, code, execution options, configuration and the record schema. Images are checked separately. A chunk that names an image in full depends on that file, relative to the execution directory. A chunk that searches for images or assembles their paths depends on every image in the project. Images named by a string in the document count too. Calepin records these images after the chunks have run, so an image written by a chunk is not a change. Neither is a PNG or SVG rendered from the document, nor anything in a site's output directory. Editing an image while its chunk runs is not detected. Run `calepin compile --force` after changing any other input, such as a data file. When a chunk could not run because a tool was missing, the manifest records which tools of its engine were found, and the document runs again once another one appears. The expansion manifest carries the fingerprint, completed store, generation, stabilized chunks, writers, image hashes and an xxHash of the serialized notebook. This detects accidental edits. It is not authentication. The CLI checks the fingerprint, the images and the digest before reuse. Display-only refreshes update options and routed labels while preserving captured outputs. Unchanged records keep their modification time.

The CLI writes the record atomically before the wrapper and manifest. An execution failure before publication preserves the previous record. A mismatched generation prevents the wrapper from combining two builds. A failed cache check leads to recomputation on normal compile and an error on export. The query store remains a separate temporary snapshot for dynamic expansion. There is no persistent computation figure tree.

## Verification

- Run `make test` for engine, runtime, cache, website and integration tests.
- Run `make build` and `uv run calepin/tests/notebooks.py` for official nbformat validation, stale export rejection, inert source, package imports and PDF and HTML rendering.

### Compare a candidate with 0.0.67

Run the following from the repository root with Typst, R, Poppler and a Python 3 Jupyter kernel available. The examples also use Typst packages from the preview registry. Use `--core` to run the CI subset without those examples.

```sh
legacy=$(mktemp -d)
git archive v0.0.67 | tar -x -C "$legacy"
cargo build --locked --manifest-path "$legacy/calepin/Cargo.toml"
make build
uv run --with beautifulsoup4 python calepin/tests/compatibility.py \
  "$legacy/target/debug/calepin" target/debug/calepin
```

The check compares extracted PDF text and all pages at 96 dpi, HTML structure and text, and the bytes of embedded and relative images. For the bilingual blog it replaces both listing templates and excludes their intentionally changed source viewer payloads. It also changes a plot with the old cache present and checks that the listing shows the new image.

Append `--site PATH` for each additional self-contained website. Only use trusted inputs. Each binary compiles a separate temporary copy, but the code can still access files and services outside it. Use `--sites-only` to skip the built-in cases. The reported times are single cold builds.
