#import "reader/notebook.typ" as notebook
#let record = notebook.open(path("results.ipynb"))
#for cell in notebook.list(record) {
  notebook.image(record, cell.index, alt: cell.id)
}
