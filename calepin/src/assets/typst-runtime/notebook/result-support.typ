#import "../reader/media.typ"
#import "../core/target.typ": _is-html

#let _select-representation(data, preferred: none) = {
  let mime = media.select(data, _is-html(), preferred: preferred)
  if mime == none {
    mime = ("application/pdf", "text/x-typst", "text/plain", "application/json").find(key => key in data)
  }
  if mime != none { (mime: mime, value: data.at(mime)) }
}

#let _attach-label(content, id) = [
  #content #label(id)
]

#let _attach-labels(content, ids) = {
  let out = content
  for id in ids {
    out = [#out #label(id)]
  }
  out
}

#let _crossref-labels-for(chunk, kind) = {
  let labels = ()
  for entry in chunk.at("crossref-labels", default: ()) {
    if entry.at("kind", default: "") == kind {
      labels.push(entry.at("name"))
    }
  }
  labels
}
