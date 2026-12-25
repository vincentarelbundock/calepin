// The Calepin library. The CLI copies these files into a project's `.calepin`
// directory, and the `calepin` package on Typst Universe contains the same
// files. Only `active.typ`, which says where to find results, differs.

#import "reader/notebook.typ"
#import "core/assets.typ" as assets
#import "core/config.typ" as runtimeconfig
#import "core/results.typ": _read-results
#import "core/pages.typ" as pagesmod
#import "core/target.typ" as target
#import "core/store.typ" as storemod
#import "notebook/chunk-support.typ" as chunksupport
#import "notebook/chrome.typ" as chrome
#import "notebook/code.typ" as code
#import "notebook/defaults.typ" as defaults
#import "notebook/render.typ" as render
#import "notebook/options.typ" as options
#import "notebook/chunk.typ" as chunks
#import "elements/mod.typ" as elementmod

#let pages = pagesmod.pages
#let url = pagesmod.url
#let setup = options.setup
#let chunk = chunks.chunk
#let inline = chunks.inline
#let results = chunks.results
#let store = storemod
// The staged source rewrite calls the runtime in place of the fence it
// replaced, and a block this document does not run takes `_fenced-chunk`'s
// default fallback: Calepin renders it itself, with Calepin's palette.
//
// It used to be handed back as the untouched raw element instead, so that a
// package such as codly claimed it and styled it. Keeping Calepin's own rules
// off that element needed a flag flipped around where the element sits, not
// around the call that emits it, because a show rule runs at layout time. A
// flag read by position cannot settle: the position is what the layout is
// still deciding, so the document never converged and Typst fell back to
// whatever its fifth attempt held. Rendering the block here costs the codly
// hand-off and buys a document that converges.
#let _fenced-chunk = (engine, it) => chunks._fenced-chunk(
  none,
  engine,
  it,
)
#let elements = elementmod

// A reference to a panel reports both numbers: `@fig-x-2` reads "Figure 1b",
// the form Quarto and LaTeX subcaption use. The panel caption itself is
// rendered by a rule the grid installs.
// A panel's own supplement is suppressed so its caption reads "(a) ...", so a
// reference borrows the enclosing figure's. Typst resolves the localized default
// for `auto` at layout and does not expose it, hence the literal fallback.
#let _subfigure-supplement(it, location) = {
  if it.supplement != auto and it.supplement != none {
    return it.supplement
  }
  let parents = query(figure.where(kind: image).before(location))
  if parents.len() > 0 and parents.last().supplement not in (auto, none) {
    return parents.last().supplement
  }
  [Figure]
}

#let _subfigure-ref = it => {
  let el = it.element
  if el == none or el.func() != figure or el.kind != render._subfigure-kind {
    return it
  }
  context {
    let parent = counter(figure.where(kind: image)).at(el.location()).first()
    let sub = render._subfigure-number(el.location())
    link(el.location())[#_subfigure-supplement(it, el.location()) #parent#sub]
  }
}

// `results` names a saved notebook, so that plain Typst can show it. Under
// Calepin the results of the current build always win.
#let _document(config, results: none, body) = {
  if results != none and not target._is-managed() {
    runtimeconfig._document-config.update((results: results))
  }
  show ref: _subfigure-ref
  // Which languages run is decided by `_fenced-chunk` alone, from the
  // document's own `fenced-chunks` setting. Gating here on a language list
  // instead would make the decision depend on data that differs between the
  // query and render passes, which is what desynchronises the `chunk-N`
  // counter (issue #108).
  show raw.where(block: true, theme: auto): it => {
    let lang = if it.has("lang") { it.lang } else { none }
    if chunks._disable-raw-chunk-transforms.get() {
      code._html-themed-raw-block(it)
    } else if lang in ("typ", "typst") {
      chunksupport._without-raw-chunk-transforms(() => code._html-themed-raw-block(it))
    } else if lang != none {
      chunksupport._outside-raw(() => chunks._fenced-chunk(config, lang, it))
    } else {
      code._html-themed-raw-block(it)
    }
  }
  chunksupport._recording-style(body)
}

#let document(results: none, body) = _document(none, results: results, body)

// Used by the entry file that Calepin compiles. It makes the current results
// available to chapters that import the Typst package instead of this copy.
#let _publish-config(body) = {
  let config = runtimeconfig._runtime-config()
  for (key, value) in config {
    if key != "source-dir" and type(value) == str and value != "" { config.insert(key, path(value)) }
  }
  runtimeconfig._document-config.update(config)
  body
}

#let _bind(config) = {
  let config = runtimeconfig._runtime-config(bound: config)
  (
    pages: pagesmod.pages,
    setup: options.setup,
    chunk: (..args) => chunks._chunk(config, ..args),
    inline: (engine, body, ..args) => chunks._inline(config, engine, body, ..args),
    results: (..args) => chunks._results(config, ..args),
    store: storemod,
    elements: elementmod._bind(config),
    _resolve-asset-href: (path) => assets._resolve-asset-href(path, config: config),
    _resolve-asset-path: (path) => assets._resolve-asset-path(path, config: config),
    document: (results: none, body) => _document(config, results: results, body),
  )
}

#let _mode = target._mode
#let _is-html = target._is-html
#let _is-paged = target._is-paged
#let _is-query = target._is-query
#let _is-render = target._is-render
#let _call-defaults = defaults._call-defaults
#let _disable-raw-chunk-transforms = chunksupport._disable-raw-chunk-transforms
#let _resolve-options = options._resolve-options
#let _html-themed-raw-block = code._html-themed-raw-block
#let _default-chunk-chrome = chrome._default-chunk-chrome
#let _without-raw-chunk-transforms = chunksupport._without-raw-chunk-transforms
#let _outside-raw = chunksupport._outside-raw
#let _fenced-chunks-runs = chunks._fenced-chunks-runs
#let _resolve-asset-href = assets._resolve-asset-href
#let _resolve-asset-path = assets._resolve-asset-path
