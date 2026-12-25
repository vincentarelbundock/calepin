# Calepin runtime modules

This is the Calepin library. The CLI copies it to `.calepin/runtime/`, and
`make typst-package` assembles the Typst Universe package from the same files.
`lib.typ` is the public API. `active.typ` says where saved results are; the CLI
writes its own version of that file into a project. Modules must import what they
depend on; imports in `lib.typ` do not share scope across modules.

The `reader/` directory holds `calepin.notebook`. Its `record.typ` parses notebooks for
the whole library and `media.typ` chooses and displays images. `codec.typ` wraps
`reader.wasm`, which handles base64 and terminal text.

1. Generated syntax theme prelude
   - Syntax highlighting themes for input/output code blocks, generated from
     `src/syntax_theme.rs`
2. `assets/typst-runtime/core/target.typ`
   - Render/query mode and HTML/paged target predicates.
3. `assets/typst-runtime/core/css.typ`
   - CSS string helpers shared by notebook rendering and elements.
4. `assets/typst-runtime/core/assets.typ`
   - Asset URL resolution, safe inline-JavaScript string quoting, and image
     metadata lookup.
5. `assets/typst-runtime/core/results.typ`
   - Shared loading and lookup helpers for the results document.
6. `assets/typst-runtime/core/pages.typ`
   - Website page index loading and site-relative link resolution.
7. `assets/typst-runtime/core/config.typ`
   - Where the results of the current document are.
8. `assets/typst-runtime/notebook/defaults.typ`
   - Document and call option defaults plus automatic-label counters.
9. `assets/typst-runtime/notebook/chunk-support.typ`
   - Chunk relocation state, raw-node parsing, label derivation, and the
     `_without-raw-chunk-transforms` recursion guard.
10. `assets/typst-runtime/notebook/result-support.typ`
    - Result representation selection, artifact paths, and label attachment.
11. `assets/typst-runtime/notebook/code.typ`
   - Labeled, unstyled input/output carriers (`_input-block`, `_output-block`)
     plus the internal chrome helpers (`code-block`, `_output-block`) and the
     HTML/paged source wrappers. Styling is applied by show rules, not here.
   - `chrome.typ` holds `_default-chunk-chrome`, the show rules for that styling.
     `_entry` in `lib.typ` applies them unless the theme is `typst`.
12. `assets/typst-runtime/notebook/render.typ`
   - Figure and result rendering utilities
     (`_render-results` -> `_render-item` -> `_render-display-item`), with
     compatibility re-exports for the code helpers.
13. `assets/typst-runtime/notebook/options.typ`
    - `setup()` plus internal option resolution, with the historical
      `_resolve-options(engine, args)` wrapper retained for themes.
14. `assets/typst-runtime/notebook/chunk.typ`
    - Public chunking API (`chunk`, `inline`) and `_fenced-chunk`, which decides
      whether a fence runs
    - Query/render dispatch (`_emit-chunk`) and label handling

15. `assets/typst-runtime/elements/mod.typ`
   - Public element namespace and helpers, currently including `elements.gallery`

`runtime.rs` writes the generated syntax theme as
`.calepin/runtime/00_syntax-theme.typ`, copies every other `.typ` file in this
directory, and writes `.calepin/calepin.typ`, which re-exports `lib.typ`.
