# Notebook records and the standalone reader

## Ownership

The native CLI queries a Typst document for executable chunks, runs them, and writes one nbformat 4.5 notebook per document. Typst handles typesetting. The `notebook` module of the `calepin` Typst package reads saved output from Jupyter, Quarto 2 and Calepin. It works with plain Typst and does not start a kernel.

The original Typst document remains authoritative for prose, themes, computation order and references. The saved notebook contains code cells and outputs. An R and Python document can be viewed in Jupyter, but running it in a single kernel will not reproduce the mixed-engine session.

## Before upgrading

The first compile runs the code again. Check for chunks that write files, update databases or call paid services before rebuilding. If results are expensive or impossible to reproduce, keep a copy of the entire project including the hidden `.calepin` directory (or your custom asset directory), external inputs and rendered files. Keep the previous CLI binary with that copy. Git normally excludes the cache.

Try the new CLI on a separate copy. Check tables, figures, references and blog thumbnails. Rebuild once more to check cache reuse. To roll back, use the old CLI with the untouched copy and original templates. Switching binaries in one working directory can rerun the code in either direction.

## Upgrading an existing blog

If your site's `blog.typ` reads `results.json`, update it before rebuilding. The first compile renames each old `results.json` to `results.legacy.json`, so a listing that still reads it stops the build with a missing-file error instead of showing outdated thumbnails. Run `calepin new website fresh-site` in a temporary directory, adding `--theme academic` for an academic site. Copy `fresh-site/blog.typ` and any localized versions such as `fresh-site/fr/blog.typ` to the corresponding locations in your site. If you customized the listing, merge both changes below instead.

1. In `_listing-thumbnail`, replace the old JSON lookup and image loop after the `stem` declaration with the following code.

   ```typ
   let book = calepin.notebook.open("/.calepin/" + stem + "/results.ipynb")
   calepin.notebook.thumbnail(book, width: 1.2cm,
     alt: _meta(page, "title", default: "Post thumbnail"))
   ```

2. In `listing`, handle embedded content before the existing branch for explicit image paths. Keep the final fallback for missing thumbnails.

   ```typ
   if type(thumbnail) == content {
     cells.push(thumbnail)
   } else if thumbnail != none {
     cells.push(image(_listing-asset(thumbnail), width: 1.2cm))
   } else {
     cells.push([])
   }
   ```

Use your configured asset directory in place of `.calepin` if it differs. Recompile the whole website to refresh the posts and their thumbnails. If a failed first build left an incomplete output directory, choose a new empty destination.

## Build and use

Existing documents retain the same Calepin imports, fences, options, references and store syntax. Recompile once to regenerate old caches. The CLI does not read legacy results or figure trees. It renames an old `results.json` to `results.legacy.json` and leaves the figures in place. Use the ordinary clean command if you want to remove them.

```sh
calepin compile paper.typ
calepin export paper.typ --output analysis.ipynb
```

The destination defaults to `paper.ipynb`. Use the same project root, config, execution directory and overrides as the original build. Export reruns the Typst metadata query and checks for a complete, current record. It refuses missing, modified or stale results without running any computation. Export applies display-only changes to the verified snapshot in memory. It leaves the active watch files and cache untouched. Strict export rejects missing engines while allowing chunks with evaluation disabled. Use `--force` to replace an existing destination. Export includes hidden code, outputs and store values, and prints a note when there are any. Review them before sharing.

### Package layout

The [reader directory](../calepin/src/assets/typst-runtime/reader) holds the only copy of the `notebook` module. It ships with the Rust crate, so a packaged crate builds without access to the rest of the repository. The CLI embeds the compiled reader for offline use. It exports `calepin.notebook` from the root and per-document facades.

`calepin` is the only package published to Typst Universe. [Version 0.2.0](../packages/calepin/0.2.0) keeps the static fallback of 0.1.0 and adds the `notebook` module. Its `reader` entry is a symbolic link to the reader directory, so copy the package with `cp -RL` to include the real files. The native CLI rewrites Calepin package imports to the bundled runtime as before.

Version 0.2.0 is not published yet. To try it with plain Typst, run the following from the repository root.

```sh
mkdir -p target/typst-packages/local/calepin
cp -RL packages/calepin/0.2.0 target/typst-packages/local/calepin/
typst compile --package-path target/typst-packages report.typ
```

Place `analysis.ipynb` next to `report.typ` and use the local namespace.

```typst
#import "@local/calepin:0.2.0": notebook as nb
#let analysis = nb.open(path("analysis.ipynb"))
#nb.code(analysis, 0)
#nb.output(analysis, 0)
```

See the [reader reference](../calepin/src/assets/typst-runtime/reader/README.md) for the full API. Use a Typst path value to resolve the file relative to the calling document. Code indices exclude Markdown and raw cells. Explicit IDs and labels are separate selectors. Labels come from Calepin metadata or `quarto_label`. Ambiguous labels require an index or ID. Stored values are available only for records carrying Calepin store metadata.

## Shared reader

When rendering its own results, Calepin uses Typst’s native JSON reader and indexes cells by label. Generation checks, store lookups and source previews share that index. The runtime reconstructs presentation items only for outputs it renders, including results requested elsewhere with `calepin.results`. Hidden outputs stay in the notebook. This avoids retaining another copy of the full notebook in WebAssembly during watch updates.

The [Rust crate](../calepin-reader) supplies the native cache reader and one WebAssembly binary shared by Typst and browser consumers. The plugin indexes each notebook once and returns descriptors, individual outputs, restored chunks and image bytes on demand. Typst owns layout and rendering. The JavaScript adapter uses one instance per notebook. Neither adapter needs to run user code.

| Normalized field | Calepin schema 1 | Quarto 2 record version 1 |
|---|---|---|
| Label | `calepin.label` | `quarto_label` with `label` fallback |
| Language | `calepin.engine` | `quarto_lang` |
| Engine | `calepin.engine` | `quarto_engine` |
| Options | `calepin.options` | Flat keys outside the `quarto_` namespace |
| Inline expression | `options.inline-output` | `quarto_kind` |
| Source | String | Joined array of lines |

Keep Q2's `quarto_cell_id` separate from the Jupyter ID. Keep kernel, location and unknown metadata accessible. A Q2 supporting file can be read by exact key from `quarto_files`. External references, Pandoc transformations and Q2 cache validation stay with Quarto. Unknown extension versions fall back to standard Jupyter display. The managed Calepin runtime requires its own schema.

## Persistence contract

Write [nbformat 4.5](https://nbformat.readthedocs.io/en/latest/format_description.html) with a separately versioned Calepin extension. The standalone reader accepts nbformat 4 notebooks and ignores unknown Calepin extension versions. The managed runtime requires its own schema.

| Location | Contents |
|---|---|
| `metadata.calepin` | Extension schema 1, CLI version, root-relative input, generation token and completed store |
| `cells` | One code cell per resolved chunk in order, including skipped and unavailable chunks |
| `cell.id` | `cp-` and the first 32 lowercase hex digits of SHA-256 of the UTF-8 label. Duplicate IDs fail publication. |
| `cell.source` | Canonical executable source |
| `cell.metadata.calepin` | Label, engine, status, resolved display options, cross-reference labels and optional ordered events |
| `cell.outputs` | Standard streams, errors, display data and expression results |
| `output.metadata.calepin_mime` | Optional preferred image MIME for a rich bundle |
| `execution_count` | Kernel count when available from an expression result, otherwise null |

Source and multiline text are written as strings. The generic reader also joins arrays of lines, preserving newlines. A structured JSON array stays an array. Native plots are read from temporary execution files. SVG is UTF-8 text. PNG, JPEG and PDF are base64 strings. A Jupyter cell may provide multiple representations. The bridge keeps the bundle and original output type. Table chunks still suppress stray plots. Native stdout keeps its line endings in standard streams. The renderer applies the current results mode, including Typst markup.

Calepin saves the final state of Jupyter displays after clears and updates within a chunk. If a later chunk updates a display from an earlier chunk, compilation stops. Keep the display and its updates in the same chunk.

### Statement interleaving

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

The standalone reader renders code in a block containing inline raw text. This keeps imported source outside Calepin's executable fence query. Output text, Typst markup and Quarto Markdown are literal. The reader does not evaluate input code, follow saved paths, inject notebook HTML or run widgets. Use static alternatives for rich displays requiring browser scripts, Pandoc or Q2 supporting files. A supplied notebook is a snapshot and makes no freshness claim about an adjacent source file.

Choose the preferred supported image first, then SVG, PNG, JPEG and paged PDF. HTML uses data URLs and skips PDF. A PDF-only image requires another representation for HTML. Paged output passes SVG bytes directly to Typst and decodes binary formats with the shared reader plugin. Image decoding is lazy. Large notebooks still incur JSON parsing cost.

Automatic blog thumbnails skip Calepin cells with hidden results. The notebook still contains those outputs, and callers can read them explicitly.

### Cache lifecycle

Two local `compile` or `watch` commands with the same input and temporary directory share a build lock. The second command reports a conflict instead of overwriting a running build. Stop the watcher before compiling the same input. Export can run while watching. A site directory and a file within it are distinct inputs, so avoid building a page individually during a site build.

The execution fingerprint covers labels, engines, code, execution options, configuration, the record schema and images referenced by literal paths in the document. The gallery index still includes other project images. Generating a PNG or SVG beside the document therefore leaves the computation reusable. Calepin checks quoted image paths in the initial set of chunks, including chunks in included files, relative to the execution directory. Run `calepin compile --force` after changing inputs outside the project, paths computed at runtime, or files used only in chunks generated from store values. The expansion manifest carries the completed store, generation, stabilized chunks, writers and an xxHash of the serialized notebook. This detects accidental edits. It is not authentication. The CLI verifies the execution fingerprint, generation, digest and chunk correspondence before reuse. Display-only refreshes update options and routed labels while preserving captured outputs. Unchanged records keep their modification time.

The CLI writes the record atomically before the wrapper and manifest. An execution failure before publication preserves the previous record. A mismatched generation prevents the wrapper from combining two builds. A failed cache check leads to recomputation on normal compile and an error on export. The query store remains a separate temporary snapshot for dynamic expansion. There is no persistent computation figure tree.

## Verification

- Run `make test` for engine, runtime, cache, website and integration tests.
- Run `make build` and `uv run calepin/tests/notebooks.py` for official nbformat validation, stale export rejection, inert source, package imports and PDF and HTML rendering.
- Run `uv run sandbox/embedded/run.py 10 7` for a 40-figure comparison with file-backed images. The [benchmark](../sandbox/embedded/README.md) checks PDF pixels and HTML payloads. Timings cover fresh Typst processes, independent of engine execution.
- For Q2 interoperability, test the [records-export fixtures](https://github.com/quarto-dev/q2/tree/8bd346a5abb325a5d88a8bdbc95d34610a3152af/crates/quarto-core/tests/fixtures/records-export) as ordinary notebooks. Q2 provenance and cache reuse remain outside the reader.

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
