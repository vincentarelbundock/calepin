#import "config.typ": _runtime-config
#import "../reader/media.typ"

// Only the CLI's own schema is used here. Keep the full record in Typst's
// memoized JSON reader instead of copying it into a plugin on every revision.
// Key this function by path so every chunk shares the same label index.
#let _read-results(file) = {
  let book = json(file)
  let meta = book.metadata.at("calepin", default: (:))
  assert(book.nbformat == 4 and meta.at("schema", default: none) == 1,
    message: "Unsupported Calepin notebook. Recompile the source with Calepin.")
  let cells = (:)
  for cell in book.cells {
    if cell.cell_type != "code" { continue }
    let name = cell.metadata.calepin.label
    assert(name not in cells, message: "Duplicate Calepin label: " + name)
    cells.insert(name, cell)
  }
  (generation: meta.at("generation", default: none), store: meta.at("store", default: (:)), cells: cells)
}

#let _results-document(config: none) = {
  let file = _runtime-config(bound: config).at("results", default: none)
  if file == none or file == "" { return none }
  _read-results(file)
}

// The managed writer emits strings. Accept line arrays on editor round trips.
#let _lines(value) = {
  if type(value) != array { return value }
  if value.len() == 0 { "" } else { value.join("") }
}

// Mirror the managed presentation rules in calepin-reader::restore_item.
// Do not transform structured JSON arrays or trim the saved notebook itself.
#let _output-item(output, diagnostic: none) = {
  let kind = output.output_type
  if diagnostic != none {
    assert(kind == "stream", message: "Invalid Calepin diagnostic")
    return (type: "diagnostic", level: diagnostic, text: _lines(output.text).trim(at: end))
  }
  if kind == "stream" {
    return (type: "stream", name: output.name, text: _lines(output.text).trim(at: end))
  }
  if kind == "error" {
    let trace = output.at("traceback", default: ()).join("\n")
    return (type: "error", message: if trace in (none, "") { output.evalue } else { trace })
  }
  assert(kind in ("display_data", "execute_result"), message: "Invalid Calepin output")
  let data = output.data
  for (mime, value) in data {
    if type(value) == array and (mime.starts-with("text/") or mime in media.formats) {
      data.insert(mime, _lines(value))
    }
  }
  if "text/plain" in data and "text/x-typst" not in data and media.select(data, false) == none {
    return (type: "stream", name: "stdout", text: data.at("text/plain"))
  }
  (type: if kind == "execute_result" { "result" } else { "display" },
    metadata: output.at("metadata", default: (:)), data: data)
}

#let _items(cell) = {
  let events = cell.metadata.calepin.at("events", default: none)
  if events == none { return cell.outputs.map(_output-item) }
  let next = 0
  let items = ()
  for event in events {
    if "source" in event {
      items.push((type: "source", text: event.source))
    } else {
      assert(event.output == next, message: "Invalid Calepin output order")
      items.push(_output-item(cell.outputs.at(next), diagnostic: event.at("diagnostic", default: none)))
      next += 1
    }
  }
  assert(next == cell.outputs.len(), message: "Incomplete Calepin output order")
  items
}

// Preview and echo need source and options even for hidden chunks. Only
// materialize presentation items when a renderer actually requests them.
#let _result-chunk(label, config: none, render: false) = {
  let book = _results-document(config: config)
  if book == none { return none }
  let cell = book.cells.at(label, default: none)
  if cell == none { return none }
  let chunk = cell.metadata.calepin + (source: _lines(cell.source),)
  if render { chunk.insert("items", _items(cell)) }
  chunk
}
