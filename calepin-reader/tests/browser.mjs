import assert from "node:assert/strict";
import { readFile, readdir } from "node:fs/promises";
import { createReader } from "../reader.mjs";

const read = file => readFile(new URL(file, import.meta.url));
const open = await createReader(await read("../../calepin/src/assets/typst-runtime/reader/reader.wasm"));
const q2 = open(await read("quarto.ipynb"));
assert.equal(q2.dialect, "quarto2");
assert.equal(q2.cells()[1].location, "metadata");
assert.equal(q2.describe("fit").engine, "jupyter");
assert.equal(q2.describe({ id: "abc" }).options.echo, false);
assert.equal(q2.metadata("fit").quarto_future, "retained");
assert.deepEqual(q2.outputs("fit")[1].data["application/json"], [1, 2]);
assert.equal(q2.isStale(0, "x = 42\nx"), false);
assert.equal(q2.isStale(0, "changed"), true);
assert.equal(new TextDecoder().decode(q2.file("assets/data.txt")), "abc");
assert.throws(() => q2.file("unused"), /Missing embedded/);
assert.equal(q2.restore("fit").items[1].type, "result");
assert.equal(q2.restore(1).kind, "inline");

const cell = { cell_type: "code", source: "plot()", metadata: {}, outputs: [
  { output_type: "display_data", metadata: { calepin_mime: "application/pdf" },
    data: { "image/png": ["AQI=", "\n"], "application/pdf": "AwQ=" } },
] };
const doc = { nbformat: 4, metadata: {}, cells: [cell] };
const notebook = open(JSON.stringify(doc));
assert.equal(notebook.dialect, "jupyter");
assert.deepEqual(notebook.image(0), { mime: "image/png", bytes: Uint8Array.of(1, 2) });
assert.equal(notebook.image(0, 0, false).mime, "application/pdf");
assert.throws(() => notebook.image(0, 1), /Invalid index/);
cell.metadata.calepin = { label: "fig-x", engine: "r", options: { echo: false } };
doc.metadata.calepin = { schema: 1, store: { n: 42 } };
const cp = open(JSON.stringify(doc));
assert.equal(cp.value("n"), 42);
assert.equal(cp.value("toString", null), null);
assert.equal(cp.restore("fig-x").items[0].type, "display");
assert.equal(cp.restore("absent"), null);
assert.equal(q2.source(0), "x = 42\nx");
assert.equal(notebook.source(0), "plot()");
assert.throws(() => open("{}"), /Expected an nbformat/);

// Optional interoperability check against a separate Q2 source checkout.
if (process.argv[2]) {
  const dir = process.argv[2] + "/crates/quarto-core/tests/fixtures/records-export";
  const files = (await readdir(dir)).filter(f => f.endsWith(".ipynb"));
  assert.ok(files.length);
  for (const file of files) {
    const bytes = await readFile(dir + "/" + file);
    const book = open(bytes);
    assert.equal(book.dialect, "quarto2");
    const cells = JSON.parse(bytes).cells;
    assert.equal(book.cells().length, cells.length);
    for (const [i, original] of cells.entries()) {
      assert.equal(book.source({ id: original.id }), [original.source].flat().join(""));
      assert.equal(book.outputs(i).length, original.outputs.length);
      assert.equal(book.describe(i).language, original.metadata.quarto_lang);
    }
    console.log(file, cells.length, "cells");
  }
}
