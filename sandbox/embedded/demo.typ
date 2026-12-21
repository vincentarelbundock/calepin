#import "reader/notebook.typ" as notebook
#let record = notebook.load(json("results.ipynb"))
#for cell in notebook.list(record) {
  notebook.image(record, cell.index, alt: cell.id)
}
