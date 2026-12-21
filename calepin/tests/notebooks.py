"""End-to-end tests for the CLI and standalone package. Run after cargo build."""

# /// script
# dependencies = ["nbformat>=5.10", "matplotlib", "ipykernel"]
# ///
import base64
import json
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

import nbformat

ROOT = Path(__file__).resolve().parents[2]
CLI = ROOT / "target/debug/calepin"
READER = ROOT / "calepin/src/assets/typst-runtime/reader"
IMPORT = (
    '#import "@preview/ipynb:0.1.0" as nb\n#let b = nb.load(json("shared.ipynb"))\n'
)


class NotebookTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.record = self.root / ".calepin/paper/results.ipynb"
        self.shared = self.root / "shared.ipynb"
        self.packages = self.root / "packages"
        for name, source in [
            ("ipynb/0.1.0", READER),
            ("calepin/0.1.0", ROOT / "packages/calepin/0.1.0"),
            ("calepin/0.2.0", ROOT / "packages/calepin/0.2.0"),
        ]:
            shutil.copytree(source, self.packages / "preview" / name)

    def command(self, *args, error=None):
        env = dict(
            os.environ,
            TYPST_PACKAGE_PATH=str(self.packages),
            TYPST_PACKAGE_CACHE_PATH=str(self.root / "cache"),
        )
        result = subprocess.run(
            args,
            check=False,
            cwd=self.root,
            env=env,
            capture_output=True,
            text=True,
            timeout=90,
        )
        if error is None:
            self.assertEqual(result.returncode, 0, result.stderr)
        else:
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(error, result.stderr)
        return result.stdout

    def read(self, body, error=None):
        (self.root / "read.typ").write_text(IMPORT + body)
        self.command("typst", "compile", "read.typ", error=error)

    def test_export_is_current_atomic_and_never_executes(self):
        source = self.root / "paper.typ"
        code = """#import "@preview/calepin:0.1.0" as calepin
#calepin.chunk("python", label: "fit", store-set: "n", echo: false)[```
from pathlib import Path
with Path("runs").open("a") as f:
    f.write("x")
n = 42
print("ESTIMATE")
```]
#calepin.chunk("python", label: "fig-fit", fig-device-format: "png")[```
import matplotlib.pyplot as plt
plt.plot([1,2,3])
plt.show()
```]
"""
        source.write_text(code)
        export = (CLI, "export", "paper.typ", "-o", "shared.ipynb")
        self.command(*export, error="stale")
        self.command(CLI, "compile", "paper.typ")
        original = self.record.read_bytes()
        book = json.loads(original)
        nbformat.validate(book)
        self.assertEqual(book["metadata"]["calepin"]["store"]["n"], 42)
        self.assertFalse((self.record.parent / "figures").exists())
        png = book["cells"][1]["outputs"][0]["data"]["image/png"]
        self.assertTrue(base64.b64decode(png, validate=True).startswith(b"\x89PNG"))
        self.command(*export)
        self.assertEqual(original, self.shared.read_bytes())
        self.shared.write_text("keep")
        self.command(*export, error="--force")
        self.assertEqual(self.shared.read_text(), "keep")
        source.write_text(code.replace("echo: false", "echo: true"))
        self.command(*export, "--force")
        updated = json.loads(self.shared.read_bytes())
        self.assertTrue(updated["cells"][0]["metadata"]["calepin"]["options"]["echo"])
        self.assertEqual(book["cells"][1]["outputs"], updated["cells"][1]["outputs"])
        self.command(*export, "--force")
        source.write_text(code.replace("42", "43"))
        self.command(*export, "--force", error="stale")
        source.write_text(code)
        self.record.write_bytes(original.replace(b"ESTIMATE", b"modified"))
        self.command(*export, "--force", error="modified")
        self.assertEqual((self.root / "runs").read_text(), "x")
        shutil.rmtree(self.root / ".calepin")
        body = """#import "@preview/calepin:0.2.0": notebook
#let b = notebook.load(json("shared.ipynb"))
#notebook.code(b, "fit")
#notebook.output(b, 0)
#notebook.image(b, "fig-fit", alt: "fit")
#assert.eq(notebook.value(b, "n"), 42)
"""
        (self.root / "read.typ").write_text(body)
        self.command("typst", "compile", "read.typ")
        self.command("typst", "compile", "--features", "html", "read.typ", "read.html")
        self.assertIn(
            "data:image/png;base64," + png, (self.root / "read.html").read_text()
        )
        self.command(CLI, "compile", "read.typ")
        self.assertEqual((self.root / "runs").read_text(), "x")
        self.assertEqual(
            json.loads((self.root / ".calepin/read/results.ipynb").read_text())[
                "cells"
            ],
            [],
        )

    def test_kernel_preserves_bundles_and_inline_expressions(self):
        (
            self.root / "paper.typ"
        ).write_text("""#import "@preview/calepin:0.1.0" as calepin
#calepin.chunk("python3", label: "fit", echo: false)[```
from IPython.display import display
display({"text/plain":"summary", "application/json":[1,2]}, raw=True)
```]
Estimate #calepin.inline("python3", raw("6*7")) points.
""")
        self.command(CLI, "compile", "paper.typ")
        book = json.loads(self.record.read_bytes())
        nbformat.validate(book)
        first, second = book["cells"]
        self.assertEqual(
            first["outputs"][0]["data"],
            {"text/plain": "summary", "application/json": [1, 2]},
        )
        self.assertTrue(second["metadata"]["calepin"]["options"]["inline-output"])
        result = second["outputs"][0]
        self.assertEqual(result["output_type"], "execute_result")
        self.assertEqual(result["execution_count"], second["execution_count"])
        self.assertGreater(result["execution_count"], 0)
        text = self.command("pdftotext", "paper.pdf", "-")
        self.assertIn("Estimate 42 points.", text)

    def test_multiline_media_and_web_thumbnail(self):
        cell = nbformat.v4.new_code_cell()
        del cell["id"]
        cell.outputs = [
            nbformat.v4.new_output(
                "display_data", data={"application/pdf": "JVBERg=="}
            ),
            nbformat.v4.new_output(
                "display_data",
                data={
                    "image/svg+xml": [
                        '<svg xmlns="http://www.w3.org/2000/svg" width="1" ',
                        'height="1"></svg>',
                    ]
                },
            ),
        ]
        book = {"nbformat": 4, "nbformat_minor": 4, "metadata": {}, "cells": [cell]}
        self.shared.write_text(json.dumps(book))
        self.read('#nb.thumbnail(b, width: 1cm, alt: "Preview")')
        self.command("typst", "compile", "--features", "html", "read.typ", "read.html")
        html = (self.root / "read.html").read_text()
        self.assertIn("data:image/svg+xml;base64,", html)
        self.assertIn("Preview", html)
        self.assertIn("pt", html.split("height:auto;width:")[1].split('"')[0])
        cell.outputs[1].data = {"image/png": "invalid!"}
        self.shared.write_text(json.dumps(book))
        self.read("#nb.image(b, 0, index: 1)", "Invalid base64 image")

    def test_q2_and_jupyter_snapshots_are_independent(self):
        fixture = ROOT / "calepin-reader/tests/quarto.ipynb"
        nbformat.validate(json.loads(fixture.read_bytes()))
        shutil.copyfile(fixture, self.shared)
        notebook = nbformat.v4.new_notebook(cells=[nbformat.v4.new_code_cell("other")])
        nbformat.write(notebook, self.root / "other.ipynb")
        self.read("""#let q = nb.open(path("shared.ipynb"))
#let other = nb.open(path("other.ipynb"))
#assert.eq(q.dialect, "quarto2")
#assert.eq(other.dialect, "jupyter")
#assert.eq(nb.source(other, 0), "other")
#assert.eq(nb.source(q, "fit"), nb.source(b, (id: "abc")))
#assert.eq(nb.describe(q, 0).options.echo, false)
#assert.eq(nb.describe(q, 1).kind, "inline")
#assert.eq(nb.restore(q, "fit").items.at(1).type, "result")
#assert.eq(nb.metadata(q, key: 0).quarto_future, "retained")
#assert.eq(nb.data(q, "fit", index: 1), (1, 2))
#assert.eq(str(nb.file(q, "assets/data.txt")), "abc")
#assert(nb.stale(q, "fit", "different"))
#assert(not nb.stale(q, "fit", nb.source(q, 0)))
#nb.output(q, 0)
#nb.output(q, 1)""")
        self.command("typst", "compile", "--features", "html", "read.typ", "read.html")
        self.assertIn("*hello*", (self.root / "read.html").read_text())

    def test_external_cells_are_data(self):
        v4 = nbformat.v4
        cell = v4.new_code_cell(
            'print("source")',
            id="alpha",
            metadata={"quarto_label": "fit", "quarto_lang": "python"},
            outputs=[
                v4.new_output("stream", name="stdout", text="output\n"),
                v4.new_output(
                    "execute_result",
                    data={
                        "application/json": [1, 2],
                        "text/x-typst": '#panic("executed")',
                        "text/html": "<script>unsafe()</script>",
                    },
                ),
            ],
        )
        book = v4.new_notebook(cells=[v4.new_markdown_cell("skip"), cell])
        nbformat.write(book, self.shared)
        self.read("""#assert.eq(nb.list(b).first().position, 1)
#assert.eq(nb.data(b, (id: "alpha"), index: 1), (1, 2))
#assert.eq(nb.value(b, "missing", default: 7), 7)
#nb.output(b, "fit", index: 1, mime: "text/x-typst")
#nb.code(b, 0)
#nb.output(b, 0)""")
        self.command("typst", "compile", "--features", "html", "read.typ", "read.html")
        html = (self.root / "read.html").read_text()
        self.assertIn("output", html)
        self.assertNotIn("unsafe()", html)
        self.read(
            '#nb.output(b, 0, index: 1, mime: "text/html")', "No static representation"
        )
        self.read("#nb.output(b, -1)", "Invalid code index")
        self.read('#nb.output(b, "missing")', "Missing notebook label")
        book.cells.append(v4.new_code_cell(id="beta", metadata={"quarto_label": "fit"}))
        nbformat.write(book, self.shared)
        self.read('#nb.code(b, "fit")', "Ambiguous label")
        self.read('#nb.code(b, (id: "beta"))')
        book.cells[-1].id = "alpha"
        self.shared.write_text(json.dumps(book))
        self.read("#nb.code(b, 0)", "Duplicate notebook cell ID")
        book.nbformat = 5
        self.shared.write_text(json.dumps(book))
        self.read("#nb.code(b, 0)", "Expected an nbformat 4 notebook")


if __name__ == "__main__":
    unittest.main()
