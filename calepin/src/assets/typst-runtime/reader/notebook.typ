// A read-only view. No notebook content is evaluated as Typst or HTML.
#import "media.typ"

#let _extension(meta) = {
  let cp = meta.at("calepin", default: none)
  if type(cp) == dictionary and cp.at("schema", default: none) == 1 { cp } else { (:) }
}

#let load(document) = {
  assert(type(document) == dictionary and document.at("nbformat", default: none) == 4
    and type(document.at("cells", default: none)) == array, message: "Expected an nbformat 4 notebook")
  let meta = document.metadata
  let ext = _extension(meta)
  let lang = meta.at("language_info", default: (:)).at("name", default:
    meta.at("kernelspec", default: (:)).at("language", default: none))
  let cells = ()
  let labels = (:)
  let ids = (:)
  let descriptors = ()
  for (position, cell) in document.cells.enumerate() {
    if cell.cell_type != "code" { continue }
    let i = cells.len()
    let cp = if ext != (:) { cell.metadata.at("calepin", default: (:)) } else { (:) }
    let id = cell.at("id", default: none)
    let name = cp.at("label", default: cell.metadata.at("quarto_label", default: none))
    if name != none { labels.insert(name, labels.at(name, default: ()) + (i,)) }
    if id != none {
      assert(id not in ids, message: "Duplicate notebook cell ID " + id)
      ids.insert(id, i)
    }
    descriptors.push((index: i, position: position, id: id, label: name,
      language: cp.at("engine", default: cell.metadata.at("quarto_lang", default: lang)),
      status: cp.at("status", default: none), outputs: cell.outputs.len()))
    cells.push(cell)
  }
  (cells: cells, lookup: (ids: ids, labels: labels, count: cells.len()), descriptors: descriptors, store: ext.at("store", default: (:)))
}

#let list(book) = book.descriptors

#let _index(book, key) = {
  if type(key) == int {
    assert(key >= 0 and key < book.count, message: "Invalid code index " + str(key)
      + " for " + str(book.count) + " cells")
    return key
  }
  if type(key) == dictionary and "id" in key {
    assert(key.id in book.ids, message: "Missing notebook cell ID " + key.id)
    return book.ids.at(key.id)
  }
  assert(type(key) == str and key in book.labels, message: "Missing notebook label " + repr(key))
  let matches = book.labels.at(key)
  assert(matches.len() == 1, message: "Ambiguous label " + key + ". Use an index from " + repr(matches))
  matches.first()
}

// Calepin queries raw.where(block: true) as executable fences. Put inline
// raw text in an ordinary block so imported code is always inert.
#let _literal(text, lang: none) = block(raw(text, block: false, lang: lang))

#let code(book, key, lang: auto) = {
  let i = _index(book.lookup, key)
  _literal(media.lines(book.cells.at(i).source),
    lang: if lang == auto { book.descriptors.at(i).language } else { lang })
}

#let value(book, name, ..args) = book.store.at(name, ..args)

#let _at(items, index, key) = {
  assert(type(index) == int and index >= 0 and index < items.len(),
    message: "Invalid index " + repr(index) + " for " + repr(key) + " (" + str(items.len()) + " available)")
  items.at(index)
}

#let _data(bundle, mime) = {
  assert(mime in bundle, message: "Missing " + mime + ". Available formats " + repr(bundle.keys()))
  let v = bundle.at(mime)
  if mime.starts-with("text/") or mime in media.formats { media.lines(v) } else { v }
}

#let data(book, key, index: 0, mime: "application/json") = {
  let item = _at(book.cells.at(_index(book.lookup, key)).outputs, index, key)
  _data(item.at("data", default: (:)), mime)
}

#let image(book, key, index: 0, width: 100%, alt: none) = {
  let images = book.cells.at(_index(book.lookup, key)).outputs.filter(o =>
    media.select(o.at("data", default: (:)), false) != none)
  let item = _at(images, index, key)
  context {
    let web = target() == "html"
    let bundle = item.data
    let mime = media.select(bundle, web, preferred: item.metadata.at("calepin_mime", default: none))
    assert(mime != none, message: "PDF image needs a static HTML fallback for " + repr(key))
    media.render(mime, bundle.at(mime), web, width, alt)
  }
}

// Listings need an image that works in both HTML and paged output.
#let thumbnail(book, width: 100%, alt: none) = {
  for cell in book.cells {
    for item in cell.outputs {
      let bundle = item.at("data", default: (:))
      let mime = media.select(bundle, true)
      if mime != none {
        return context media.render(mime, bundle.at(mime), target() == "html", width, alt)
      }
    }
  }
  none
}

#let _render(items, mime, key, web) = {
  for item in items {
    let kind = item.output_type
    if mime != auto and "data" not in item { panic("MIME selection requires a rich output") }
    if kind == "stream" {
      _literal(media.lines(item.text))
    } else if kind == "error" {
      _literal(item.ename + ": " + item.evalue)
    } else if kind in ("display_data", "execute_result") {
      let bundle = item.data
      let selected = if mime != auto { mime } else { media.select(bundle, web, preferred: item.metadata.at("calepin_mime", default: none)) }
      let safe = ("text/plain", "application/json", "text/x-typst", "text/x-quarto-markdown")
      if selected == none { selected = safe.find(k => k in bundle) }
      assert(selected != none and (selected in safe or selected in media.formats),
        message: "No static representation for " + repr(key) + ". Available formats " + repr(bundle.keys()))
      let v = _data(bundle, selected)
      if selected in media.formats {
        assert(not web or selected != "application/pdf", message: "PDF image cannot render in HTML")
        media.render(selected, v, web, 100%, none)
      } else {
        _literal(if selected == "application/json" { repr(v) } else { v })
      }
    } else { panic("Unknown notebook output " + kind) }
  }
}

#let output(book, key, index: auto, mime: auto) = {
  let items = book.cells.at(_index(book.lookup, key)).outputs
  assert(index != auto or mime == auto, message: "Specify an output index for a MIME override")
  if index != auto { items = (_at(items, index, key),) }
  context _render(items, mime, key, target() == "html")
}
