#import "../reader/media.typ"
#import "config.typ": _runtime-config

// Normalize only the selected cell. The memoization key for the index is the
// filename, so every lookup avoids hashing the complete embedded notebook.
#let _results-document(config: none) = {
  let path = _runtime-config(bound: config).at("results", default: none)
  if path == none or path == "" { return none }
  let book = json(path)
  assert(book.nbformat == 4 and book.metadata.calepin.schema == 1,
    message: "Unsupported Calepin notebook. Recompile the source with Calepin.")
  book
}

#let _cells(config) = {
  let book = _results-document(config: config)
  if book == none { return (:) }
  book.cells.map(cell => (cell.metadata.calepin.label, cell)).to-dict()
}

#let _item(output, diagnostic: none) = {
  if diagnostic != none {
    return (type: "diagnostic", level: diagnostic, text: output.text)
  }
  if output.output_type == "stream" {
    return (type: "stream", name: output.name, text: output.text)
  }
  if output.output_type == "error" {
    let message = if output.traceback.len() > 0 { output.traceback.join("\n") } else { output.evalue }
    return (type: "error", message: message)
  }
  // A Jupyter expression used to arrive as stdout. Keep its inline and
  // results: "typst" behavior while preserving the full bundle on disk.
  if "text/plain" in output.data and "text/x-typst" not in output.data and media.select(output.data, false) == none {
    return (type: "stream", name: "stdout", text: media.lines(output.data.at("text/plain")))
  }
  let kind = if output.output_type == "execute_result" { "result" } else { "display" }
  (type: kind, data: output.data, metadata: output.metadata)
}

#let _result-chunk(label, config: none, default: none) = {
  let cell = _cells(config).at(label, default: none)
  if cell == none { return default }
  let chunk = cell.metadata.calepin
  let items = if "events" in chunk {
    chunk.events.map(event => {
      if "source" in event {
        (type: "source", text: event.source)
      } else {
        _item(cell.outputs.at(event.output), diagnostic: event.at("diagnostic", default: none))
      }
    })
  } else { cell.outputs.map(_item) }
  chunk + (source: cell.source, items: items)
}
