#import "config.typ": _runtime-config

// Load the results contract through one helper so callers share the same
// defaults and schema navigation. Typst caches file reads during compilation.
#let _results-document(config: none) = {
  let results-path = _runtime-config(bound: config).at("results", default: none)
  if results-path == none or results-path == "" {
    none
  } else {
    let document = json(results-path)
    let schema = document.at("schema", default: 1)
    if schema not in (1, 2, 3) {
      panic("unsupported Calepin results schema " + str(schema) + "; this runtime supports schemas 1 through 3")
    }
    document
  }
}

// Look up one chunk's results. Takes the runtime config rather than the loaded
// document: Typst hashes every argument of a function call to memoize it, so
// passing the whole document made each lookup cost time proportional to the
// size of every result in the notebook.
#let _result-chunk(label, config: none, default: none) = {
  let document = _results-document(config: config)
  if document == none {
    default
  } else {
    document.at("chunks", default: (:)).at(label, default: default)
  }
}
