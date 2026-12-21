#import "../reader/notebook.typ"
#import "config.typ": _runtime-config

#let _results-document(config: none) = {
  let file = _runtime-config(bound: config).at("results", default: none)
  if file == none or file == "" { return none }
  let book = notebook.open(file)
  assert(book.dialect == "calepin",
    message: "Unsupported Calepin notebook. Recompile the source with Calepin.")
  book
}

#let _result-chunk(label, config: none, default: none) = {
  let book = _results-document(config: config)
  if book == none { return default }
  let chunk = notebook.restore(book, label)
  if chunk == none { default } else { chunk }
}
