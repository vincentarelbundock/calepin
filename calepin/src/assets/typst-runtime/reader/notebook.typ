// A read-only view. No notebook content is evaluated as Typst or HTML.
#import "media.typ"
#import "codec.typ": reader

#let _query(book, op, key, ..extra) = json(book.module.query(
  bytes(json.encode((op: op, key: key, ..extra.named()))),
))

// The transition owns a private snapshot. Ordinary queries never mutate it.
#let load(document) = {
  let raw = if type(document) == bytes { document } else { bytes(json.encode(document)) }
  let book = (module: plugin.transition(reader.init, raw))
  book + _query(book, "info", none)
}

// Call with path("file.ipynb") for paths relative to the importing document.
#let open(file) = load(read(file, encoding: none))
#let file(book, name) = book.module.file(bytes(name))
#let metadata(book, key: none) = if key == none { _query(book, "metadata", none) } else { _query(book, "cell_metadata", key) }
#let list(book) = _query(book, "list", none)
#let restore(book, key) = _query(book, "restore", key)
#let describe(book, key) = _query(book, "describe", key)
#let source(book, key) = _query(book, "source", key)
#let stale(book, key, text) = _query(book, "stale", key, source: text)

// Calepin queries raw.where(block: true) as executable fences. Put inline
// raw text in an ordinary block so imported code is always inert.
#let _literal(text, lang: none) = {
  let clean = str(reader.plain(bytes(text)))
  if clean.trim() != "" { block(raw(clean, block: false, lang: lang)) }
}

#let code(book, key, lang: auto) = {
  _literal(source(book, key),
    lang: if lang == auto { describe(book, key).language } else { lang })
}

#let value(book, name, ..args) = book.store.at(name, ..args)

#let _at(items, index, key) = {
  assert(type(index) == int and index >= 0 and index < items.len(),
    message: "Invalid index " + repr(index) + " for " + repr(key) + " (" + str(items.len()) + " available)")
  items.at(index)
}

#let _data(bundle, mime) = {
  assert(mime in bundle, message: "Missing " + mime + ". Available formats " + repr(bundle.keys()))
  bundle.at(mime)
}

#let data(book, key, index: 0, mime: "application/json") = {
  let item = _at(_query(book, "outputs", key), index, key)
  _data(item.at("data", default: (:)), mime)
}

#let image(book, key, index: 0, width: 100%, alt: none) = {
  context {
    let web = target() == "html"
    let frame = book.module.image(bytes(json.encode((key: key, index: index, web: web))))
    let split = 1 + frame.at(0)
    let mime = str(frame.slice(1, split))
    media.render-bytes(mime, frame.slice(split), web, width, alt)
  }
}

#let thumbnail(book, width: 100%, alt: none) = {
  let item = _query(book, "thumbnail", none)
  if item != none {
    context media.render(item.mime, item.value, target() == "html", width, alt)
  }
}

#let _render(items, mime, key, web) = {
  for item in items {
    let kind = item.output_type
    if mime != auto and "data" not in item { panic("MIME selection requires a rich output") }
    if kind == "stream" {
      _literal(item.text)
    } else if kind == "error" {
      _literal(item.ename + ": " + item.evalue)
    } else if kind in ("display_data", "execute_result") {
      let bundle = item.data
      let selected = if mime != auto { mime } else { media.select(bundle, web, preferred: item.metadata.at("calepin_mime", default: none)) }
      let safe = ("text/plain", "application/json", "text/x-typst", "text/x-quarto-markdown", "text/markdown")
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
  let items = _query(book, "outputs", key)
  assert(index != auto or mime == auto, message: "Specify an output index for a MIME override")
  if index != auto { items = (_at(items, index, key),) }
  context _render(items, mime, key, target() == "html")
}
