"""End-to-end tests for the CLI and calepin Typst package. Run after cargo build."""

# /// script
# dependencies = ["nbformat>=5.10", "matplotlib", "ipykernel"]
# ///
import base64
import contextlib
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

import nbformat

ROOT = Path(__file__).resolve().parents[2]
CLI = ROOT / "target/debug/calepin"
IMPORT = (
    '#import "@preview/calepin:0.2.0": notebook as nb\n'
    '#let b = nb.load(json("shared.ipynb"))\n'
)


class NotebookTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        temp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(temp.cleanup)
        cls.package = Path(temp.name) / "calepin"
        script = ROOT / "scripts/make-typst-package.sh"
        subprocess.run(["sh", script, CLI, cls.package], check=True)

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.record = self.root / ".calepin/paper/results.ipynb"
        self.shared = self.root / "shared.ipynb"
        self.packages = self.root / "packages"
        for version, source in [
            ("0.1.0", ROOT / "packages/calepin/0.1.0"),
            ("0.2.0", self.package),
        ]:
            shutil.copytree(source, self.packages / "preview/calepin" / version)

    def command(self, *args, error=None, **variables):
        env = dict(
            os.environ,
            **variables,
            JUPYTER_PATH=str(self.root / "jupyter"),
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
        self.stderr = result.stderr
        if error is None:
            self.assertEqual(result.returncode, 0, result.stderr)
        else:
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(error, result.stderr)
        return result.stdout

    def test_website_rebuild_applies_changed_visibility(self):
        site = self.root / "site"
        site.mkdir()
        (site / "calepin.toml").write_text('title = "Site"\n')
        page = site / "index.typ"
        source = """#import "/.calepin/calepin.typ"
= Home

#calepin.chunk("python", label: "a", echo: true)[```
print(6 * 7000, "SECRET" + "CODE")
```]
"""
        page.write_text(source)

        def body():
            # The head carries the page source for the source viewer.
            self.command(CLI, "compile", "-q", "site", "out")
            return (self.root / "out/index.html").read_text().split("<body", 1)[1]

        first = body()
        self.assertIn("7000", first)
        self.assertIn("SECRETCODE", first)
        for options, hidden in [
            ("echo: false", "7000"),
            ('echo: false, results: "hide"', "SECRETCODE"),
        ]:
            page.write_text(source.replace("echo: true", options))
            self.assertNotIn(hidden, body())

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
        self.assertIn(
            "hidden code, results or warnings: 1, stored values: 1", self.stderr
        )
        self.assertEqual(original, self.shared.read_bytes())
        self.shared.write_text("keep")
        self.command(*export, error="--force")
        self.assertEqual(self.shared.read_text(), "keep")
        source.write_text(code.replace("echo: false", "echo: true"))
        self.command(*export, "--force")
        self.command(
            CLI,
            "export",
            "paper.typ",
            "-o",
            self.record,
            "--force",
            error="cannot overwrite the managed notebook",
        )
        self.assertEqual(self.record.read_bytes(), original)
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

    def test_package_example_compiles_with_and_without_calepin(self):
        example = ROOT / "packages/calepin/0.2.0/tests/direct-typst.typ"
        shutil.copyfile(example, self.root / "paper.typ")
        self.command("typst", "compile", "paper.typ")
        text = self.command("pdftotext", "paper.pdf", "-")
        self.assertIn("shown unevaluated", " ".join(text.split()))
        self.assertIn("print(42)", text)

    def test_plain_typst_shows_saved_results(self):
        header = '#import "@preview/calepin:0.2.0"\n'
        source = """#show: calepin.document.with(results: path("paper.ipynb"))
#calepin.setup(echo: false)
See @fig-plot.
```python
#| label: fig-plot
#| fig-caption: A plot
import matplotlib.pyplot as plt
_ = plt.plot([1, 3, 2])
```
#calepin.chunk("python", store-set: "n")[```
n = 6 * 7
print("computed", n)
```]
Stored #context calepin.store.get("n"), inline #calepin.inline("python", `n + 1`).
#include "chapter.typ"
"""
        chapter = '#calepin.chunk("python")[```\nprint("in a", "chapter")\n```]\n'
        paper = self.root / "paper.typ"
        paper.write_text(header + source)
        (self.root / "chapter.typ").write_text(header + chapter)

        def words(name):
            return self.command("pdftotext", name, "-").split()

        self.command(CLI, "compile", "paper.typ", "calepin.pdf")
        self.command(CLI, "export", "paper.typ")
        shutil.rmtree(self.root / ".calepin")
        self.command("typst", "compile", "paper.typ", "typst.pdf")
        self.assertIn("computed 42", " ".join(words("typst.pdf")))
        self.assertIn("in a chapter", " ".join(words("typst.pdf")))
        self.assertEqual(words("typst.pdf"), words("calepin.pdf"))
        # A result that belongs to other code is not shown.
        paper.write_text(paper.read_text().replace("6 * 7", "6 * 8"))
        # A stored value can be used in arithmetic, so a notice cannot replace it.
        self.command("typst", "compile", "paper.typ", error="Outdated Calepin store")
        # Without saved results the document still compiles and says why.
        plain = source.replace('.with(results: path("paper.ipynb"))', "")
        plain = plain.replace('#context calepin.store.get("n")', "nothing")
        paper.write_text(header + plain)
        self.command("typst", "compile", "paper.typ", "typst.pdf")
        self.assertIn("shown unevaluated", " ".join(words("typst.pdf")))

    def words(self, name="paper.pdf"):
        return self.command("pdftotext", name, "-").split()

    def test_shared_document_marks_results_that_a_change_could_affect(self):
        paper = self.root / "paper.typ"
        source = """#import "@preview/calepin:0.2.0"
#show: calepin.document.with(results: path("paper.ipynb"))
#calepin.setup(echo: false)
```python
x = "before"
```
```python
y = "silent"
```
```python
#| label: fig-x
#| results: hide
print(x, "python")
```
```python
#| eval: false
never
```
```python3
print("another", "engine")
```
Moved: #calepin.results("fig-x")
Inline: #calepin.inline("python", `len(x)`)
"""
        paper.write_text(source)
        self.command(CLI, "compile", "paper.typ")
        self.command(CLI, "export", "paper.typ")
        shutil.rmtree(self.root / ".calepin")

        def text():
            self.command("typst", "compile", "paper.typ")
            return " ".join(self.words())

        self.assertEqual(text(), "another engine Moved: before python Inline: 6")
        edited = source.replace('x = "before"', 'x = "after"')
        paper.write_text(edited)
        notice = "Outdated: .*? --force."
        self.assertRegex(
            text(), f"^{notice} {notice} Moved: {notice} Inline: outdated$"
        )
        # The notices are optional. The outdated results stay hidden.
        paper.write_text(
            edited.replace("echo: false", "echo: false, fallback-warning: false")
        )
        self.assertEqual(text(), "Moved: Inline:")
        # Code that does not run has no results to miss.
        paper.write_text(source.replace("never", "ever"))
        self.assertNotIn("utdated", text())

    def test_shared_results_require_the_entire_execution_sequence(self):
        paper = self.root / "paper.typ"
        header = """#import "@preview/calepin:0.2.0"
#show: calepin.document.with(results: path("paper.ipynb"))
#calepin.setup(echo: false)
"""
        setup = "```python\n#| label: setup\nx = 1\nprint(123)\n```\n"
        adjust = "```python\n#| label: adjust\nx += 41\n```\n"
        answer = "```python\n#| label: answer\nprint(x)\n```\n"
        original = setup + adjust + answer
        paper.write_text(header + original)
        self.command(CLI, "compile", "paper.typ")
        self.command(CLI, "export", "paper.typ")
        shutil.rmtree(self.root / ".calepin")
        paper.write_text(header + "Prose\n" + original)
        self.command("typst", "compile", "paper.typ")
        self.assertEqual(self.words(), ["Prose", "123", "42"])
        for body in [
            setup + answer,
            setup + adjust,
            setup + answer + adjust,
            setup + adjust.replace("python", "r") + answer,
            setup + adjust.replace("x +=", "#| eval: false\nx +=") + answer,
            original + '#calepin.inline("python", `x`)',
        ]:
            with self.subTest(body=body):
                paper.write_text(header + body)
                self.command("typst", "compile", "paper.typ")
                words = self.words()
                self.assertIn("Outdated:", words)
                self.assertNotIn("123", words)
                self.assertNotIn("42", words)

    def test_plain_typst_makes_html(self):
        (self.root / "paper.typ").write_text("""#import "@preview/calepin:0.2.0"
#show: calepin.document.with(results: path("paper.ipynb"))
```python
#| fig-caption: A plot
#| fig-alt-text: A line
import matplotlib.pyplot as plt
_ = plt.plot([1, 3, 2])
```
#calepin.elements.columns(columns: 2)[left][right]
#calepin.elements.target(html: [for the web], paged: [for print])
""")
        self.command(CLI, "compile", "paper.typ")
        self.command(CLI, "export", "paper.typ")
        shutil.rmtree(self.root / ".calepin")
        self.command("typst", "compile", "paper.typ")
        self.assertIn("for print", " ".join(self.words()))
        self.command("typst", "compile", "--features=html", "paper.typ", "paper.html")
        page = (self.root / "paper.html").read_text()
        for expected in ["<img", 'alt="A line"', "A plot", "left", "for the web"]:
            self.assertIn(expected, page)
        # Calepin replaces these stand-ins for colors, but it is not here.
        self.assertNotIn("color: #0000", page)
        # A later addition also invalidates an earlier figure in HTML.
        paper = self.root / "paper.typ"
        paper.write_text(paper.read_text() + "```python\nx = 1\n```\n")
        self.command("typst", "compile", "--features=html", "paper.typ", "paper.html")
        page = (self.root / "paper.html").read_text()
        self.assertIn("Outdated:", page)
        self.assertNotIn("<img", page)

    def test_text_path_gives_a_clear_error(self):
        for call in [
            '#show: calepin.document.with(results: "paper.ipynb")',
            '#calepin.notebook.open("paper.ipynb")',
        ]:
            (self.root / "paper.typ").write_text(
                f'#import "@preview/calepin:0.2.0"\n{call}\n'
            )
            error = 'path("paper.ipynb")'
            self.command("typst", "compile", "paper.typ", error=error)

    def test_stored_values_set_in_the_document_can_be_shared(self):
        paper = self.root / "paper.typ"
        source = """#import "@preview/calepin:0.2.0"
#show: calepin.document.with(results: path("paper.ipynb"))
#calepin.store.set("x", 3)
Value #context calepin.store.get("x")
"""
        paper.write_text(source)
        self.command(CLI, "compile", "paper.typ")
        self.command(CLI, "export", "paper.typ")
        self.assertIn("calepin.store.set_", self.stderr)
        paper.write_text(source.replace("store.set(", "store.set_("))
        self.command(CLI, "compile", "paper.typ")
        self.command(CLI, "export", "paper.typ", "--force")
        self.assertNotIn("calepin.store.set_", self.stderr)
        shutil.rmtree(self.root / ".calepin")
        self.command("typst", "compile", "paper.typ")
        self.assertEqual(self.words(), ["Value", "3"])

        for change in [
            'set_("x", 4)',
            'set_("y", 3)',
            'set_("x", 3)\n#calepin.store.set_("y", 4)',
        ]:
            with self.subTest(change=change):
                paper.write_text(source.replace('set("x", 3)', change))
                self.command("typst", "compile", "paper.typ", error="Outdated Calepin store")
        paper.write_text(source.replace('#calepin.store.set("x", 3)', ''))
        self.command("typst", "compile", "paper.typ", error="Outdated Calepin store")

    def test_shared_store_checks_siblings_of_overridden_values(self):
        paper = self.root / "paper.typ"
        source = """#import "@preview/calepin:0.2.0"
#show: calepin.document.with(results: path("paper.ipynb"))
#calepin.store.set_("params", (x: 3, y: "replaced"))
Value #context calepin.store.get("params").at("x", default: none)
"""
        paper.write_text(source)
        for command in ("compile", "export"):
            self.command(CLI, command, "paper.typ", "--set", "store.params.y=5")
        self.assertNotIn("replaced", (self.root / "paper.ipynb").read_text())
        self.command("typst", "compile", "paper.typ")
        self.assertEqual(self.words(), ["Value", "3"])
        paper.write_text(source.replace("x: 3", "x: 4"))
        self.command("typst", "compile", "paper.typ", error="Outdated Calepin store")

    def test_shared_outputs_track_store_inputs_and_execution_options(self):
        paper = self.root / "paper.typ"
        source = """#import "@preview/calepin:0.2.0"
#show: calepin.document.with(results: path("paper.ipynb"))
#calepin.setup(echo: false, fig-device-dpi: 150)
#calepin.store.set_("x", 3)
```python
#| store-get: x
#| fig-format: svg
print(2*x)
```
#calepin.chunk("python", store-set: "n", error: false, raw("n = 7"))
"""
        paper.write_text(source)
        self.command(CLI, "compile", "paper.typ")
        self.command(CLI, "export", "paper.typ")

        def preview(text):
            paper.write_text(text)
            self.command("typst", "compile", "paper.typ")
            return self.words()

        self.assertEqual(preview(source), ["6"])
        self.assertIn("6", preview(source.replace("echo: false", "echo: true")))
        for old, new in [
            ('"x", 3', '"x", 4'),
            ("store-get: x", "store-get: y"),
            ('store-set: "n"', 'store-set: "other"'),
            ("error: false", "error: true"),
            ("fig-format: svg", "fig-format: png"),
            ("fig-device-dpi: 150", "fig-device-dpi: 300"),
        ]:
            with self.subTest(option=old):
                words = preview(source.replace(old, new))
                self.assertIn("Outdated:", words)
                self.assertNotIn("6", words)

        # An equivalent spelling reuses the cached outputs. Export must still
        # refresh the header information that plain Typst compares.
        renamed = source.replace("fig-format:", "fig-device-format:")
        paper.write_text(renamed)
        self.command(CLI, "export", "paper.typ", "--force")
        self.assertEqual(preview(renamed), ["6"])

        changed = source.replace('"x", 3', '"x", 4')
        paper.write_text(changed)
        self.command(CLI, "compile", "paper.typ")
        self.command(CLI, "export", "paper.typ", "--force")
        self.assertEqual(preview(changed), ["8"])

    def test_document_with_its_own_import_reads_its_own_store(self):
        for name in ["first", "second"]:
            (self.root / f"{name}.typ").write_text(
                f"""#import "/.calepin/{name}/calepin.typ"
#calepin.chunk("python", store-set: "x", echo: false, raw("x = '{name}'"))
#calepin.store.get("x")
"""
            )
            self.command(CLI, "compile", f"{name}.typ")
        for name in ["first", "second"]:
            self.command("typst", "compile", f"{name}.typ")
            self.assertEqual(self.words(f"{name}.pdf"), [name])

    def test_upgrade_keeps_the_results_of_other_documents(self):
        nested = self.root / "paper/figures"
        nested.mkdir(parents=True)
        for path in [self.root / "paper.typ", nested / "data.typ"]:
            path.write_text('#import "/.calepin/calepin.typ"\n```python\n1 + 1\n```\n')
        self.command(CLI, "compile", "paper/figures/data.typ", "--root", ".")
        figures = self.root / ".calepin/paper/figures"
        (figures / "plot.svg").write_text("<svg/>")
        items = [
            {"data": {"image/svg+xml": {"path": "/.calepin/paper/figures/plot.svg"}}}
        ]
        (self.root / ".calepin/paper/results.json").write_text(
            json.dumps(
                {"calepin_version": "0.0.67", "chunks": {"plot": {"items": items}}}
            )
        )
        self.command(CLI, "compile", "paper.typ")
        self.assertFalse((figures / "plot.svg").exists())
        self.assertTrue((figures / "data/results.ipynb").is_file())

    def test_entry_file_never_shows_the_results_of_other_code(self):
        paper = self.root / "paper.typ"
        source = """#import "/.calepin/calepin.typ"
#calepin.chunk("python", store-set: "x", raw("x = 5"))
#if calepin.store.get("x") == 5 [#calepin.chunk("python", raw("print(123)"))]
"""
        paper.write_text(source)
        compile = [CLI, "compile", "paper.typ", "--keep-intermediates"]
        self.command(*compile)
        entry = self.root / ".calepin-entry.paper.wrapper.typ"
        old = self.root / "old.typ"
        old.write_text(entry.read_text())
        render = ["typst", "compile", "--input", "calepin-mode=render"]
        render += [
            "--input",
            "calepin-results=/.calepin/paper/results.ipynb",
            "old.typ",
        ]
        self.command(*render)
        paper.write_text(source.replace("123", "456"))
        self.command(*compile)
        self.command(*render, error="results changed")

    def test_first_build_uses_the_final_display_options(self):
        (self.root / "paper.typ").write_text("""#import "/.calepin/calepin.typ"
#let known = calepin.store.get("x") != none
#calepin.chunk("python", store-set: "x", echo: not known, raw("x = 5; print('output')"))
""")
        for _ in range(2):
            self.command(CLI, "compile", "paper.typ")
            self.assertEqual(self.words(), ["output"])

    def test_shown_code_is_the_code_that_ran(self):
        # The page of the second chunk is known only once the first has output.
        (self.root / "paper.typ").write_text("""#import "/.calepin/calepin.typ"
#calepin.chunk("python", echo: false, raw("print(*['line'] * 200, sep=chr(10))"))
#context calepin.chunk("python", raw("print(" + str(here().page()) + ")"))
""")
        self.command(CLI, "compile", "paper.typ")
        words = [word for word in self.words() if word != "line"]
        self.assertEqual(words, [f"print({words[-1]})", words[-1]])

    def test_forwarded_inputs_reach_the_code(self):
        (self.root / "paper.typ").write_text("""#import "/.calepin/calepin.typ"
#let n = sys.inputs.at("n", default: "1")
#calepin.chunk("python", raw("print(" + n + ")"))
""")
        inputs = ["--", "--input", "n=99"]
        self.command(CLI, "compile", "paper.typ", *inputs)
        self.assertEqual(self.words(), ["print(99)", "99"])
        self.command(CLI, "export", "paper.typ", error="stale")
        self.command(CLI, "export", "paper.typ", *inputs)
        self.command(CLI, "compile", "paper.typ")
        self.assertEqual(self.words(), ["print(1)", "1"])

    def test_code_is_utf8_whatever_the_system_uses(self):
        paper = self.root / "paper.typ"
        for engine in ["python", "python3"]:
            with self.subTest(engine):
                paper.write_text(
                    '#import "/.calepin/calepin.typ"\n#calepin.setup(echo: false)\n'
                    f'```{engine}\nprint(len("café"), "naïve ☃")\n```\n'
                )
                self.command(CLI, "compile", "paper.typ", PYTHONIOENCODING="cp1252")
                self.assertEqual(self.words(), ["4", "naïve", "☃"])

    def test_measured_text_uses_the_fonts_of_the_document(self):
        def fonts(*args):
            return set(self.command("typst", "fonts", *args).splitlines())

        installed = sorted(fonts() - fonts("--ignore-system-fonts"))
        if not installed:
            self.skipTest("no system fonts")
        font = next((f for f in installed if "Sans" in f), installed[0])
        measure = "calc.round(measure[A piece of text].width.pt(), digits: 1)"
        (self.root / "part.typ").write_text(
            f"""#import "/.calepin/calepin.typ" as calepin
#context calepin.chunk("python", echo: false, raw(
  "print('chunk', " + str({measure}) + ")"))
#context [page #{measure}]
"""
        )
        paper = self.root / "paper.typ"
        for include in ['#include "part.typ"', '#let part = "part.typ"\n#include part']:
            with self.subTest(include):
                paper.write_text(f'#set text(font: "{font}")\n{include}\n')
                self.command(CLI, "compile", "paper.typ", "--force")
                words = self.words()
                self.assertEqual(
                    words[words.index("chunk") + 1], words[words.index("page") + 1]
                )

    def test_image_outputs_are_not_execution_inputs(self):
        (
            self.root / "paper.typ"
        ).write_text("""#import "/.calepin/calepin.typ" as calepin
#image("input.svg")
#calepin.chunk("python")[```
from pathlib import Path
with Path("runs").open("a") as f:
    f.write("x")
```]
""")
        image = self.root / "input.svg"
        svg = '<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>'
        image.write_text(svg)
        for args in [("--format", "png"), ("custom.svg",), ("--format", "png")]:
            self.command(CLI, "compile", "paper.typ", *args)
            self.command(CLI, "export", "paper.typ", "--force")
            self.assertEqual(
                self.record.read_bytes(), (self.root / "paper.ipynb").read_bytes()
            )
        self.assertEqual((self.root / "runs").read_text(), "x")
        image.write_text(svg.replace("10", "125"))
        self.command(CLI, "export", "paper.typ", "--force", error="stale")

    def test_edited_images_rerun_chunks_that_can_read_them(self):
        svg = '<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>'
        photo = self.root / "photos/a.svg"
        photo.parent.mkdir()
        other = self.root / "other.svg"
        runs = self.root / "runs"
        for code, rerun_for_other in [
            ("# don't stop\nopen('photos/a.svg').read()", False),
            ("[open(p).read() for p in Path('photos').glob('*')]", True),
            ("open('photos/' + 'a' + '.svg').read()", True),
            ("open('photos/a.' + 'svg').read()", True),
        ]:
            with self.subTest(code=code):
                photo.write_text(svg)
                other.write_text(svg)
                runs.write_text("")
                (
                    self.root / "paper.typ"
                ).write_text(f"""#import "/.calepin/calepin.typ" as calepin
#calepin.chunk("python")[```
from pathlib import Path
{code}
with Path("runs").open("a") as f:
    f.write("x")
```]
""")
                expected = "x"
                for image, reruns in [(photo, True), (other, rerun_for_other)]:
                    self.command(CLI, "compile", "paper.typ")
                    self.command(CLI, "compile", "paper.typ")
                    self.assertEqual(runs.read_text(), expected)
                    image.write_text(svg.replace("10", "12"))
                    self.command(CLI, "compile", "paper.typ")
                    expected += "x" * reruns
                    self.assertEqual(runs.read_text(), expected)

    def test_images_written_by_a_chunk_are_not_changes(self):
        (
            self.root / "paper.typ"
        ).write_text("""#import "/.calepin/calepin.typ" as calepin
#calepin.chunk("python")[```
import glob, time
glob.glob("*.svg")
svg = '<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>'
_ = open("plot.svg", "w").write(svg + f"<!-- {time.time_ns()} -->")
_ = open("runs", "a").write("x")
```]
""")
        # Rendering to images must not count as a change to the inputs either.
        for args in [(), ("--format", "svg"), ("page-{p}.png",), ("--format", "png")]:
            self.command(CLI, "compile", "paper.typ", *args)
            self.command(CLI, "export", "paper.typ", "--force")
        self.assertEqual((self.root / "runs").read_text(), "x")
        (self.root / "plot.svg").write_text("<svg/>")
        self.command(CLI, "export", "paper.typ", "--force", error="stale")

    @unittest.skipUnless(os.name == "posix", "Unix file permissions")
    def test_export_permissions(self):
        (self.root / "paper.typ").write_text("Hello")
        self.command(CLI, "compile", "paper.typ")
        output = self.root / "paper.ipynb"
        old = os.umask(0o027)
        try:
            self.command(CLI, "export", "paper.typ")
            self.assertEqual(output.stat().st_mode & 0o777, 0o640)
            output.chmod(0o604)
            self.command(CLI, "export", "paper.typ", "--force")
            self.assertEqual(output.stat().st_mode & 0o777, 0o604)
        finally:
            os.umask(old)

    def test_print_and_value_separation_and_blank_outputs(self):
        (
            self.root / "paper.typ"
        ).write_text("""#import "/.calepin/calepin.typ" as calepin
#calepin.chunk("python", echo: false)[```
print("progress", end="") or 5
print("done") or 6
print("next", end="")
7
print()
```]
""")
        self.command(CLI, "compile", "paper.typ", "--format", "html")
        outputs = json.loads(self.record.read_bytes())["cells"][0]["outputs"]
        self.assertEqual(
            [o["text"] for o in outputs],
            ["progress\n5\n", "done\n6\n", "next\n", "7\n", "\n"],
        )
        html = (self.root / "paper.html").read_text()
        self.assertEqual(html.count('class="cell-output cell-output-stdout"'), 4)

    def test_existing_documents_can_set_the_size_of_code(self):
        # Not documented, but slides use it.
        source = """#import "/.calepin/calepin.typ" as calepin
#calepin.chrome._calepin-body-size.update(SIZE)
```python
print("output")
```
"""
        sizes = []
        for size in ["10pt", "30pt"]:
            (self.root / "paper.typ").write_text(source.replace("SIZE", size))
            self.command(CLI, "compile", "paper.typ")
            boxes = self.command("pdftotext", "-bbox", "paper.pdf", "-")
            box = re.search(r'yMin="([\d.]+)".*yMax="([\d.]+)">output<', boxes)
            sizes.append(float(box[2]) - float(box[1]))
        self.assertAlmostEqual(sizes[1] / sizes[0], 3, places=1)

    @unittest.skipUnless(shutil.which("Rscript"), "Rscript")
    def test_a_space_at_the_end_of_a_line_keeps_output_below_its_statement(self):
        (self.root / "paper.typ").write_text(
            "```r\nfirst = 41\nfirst + 1 \n\nfirst + 2\n```\n"
        )
        self.command(CLI, "compile", "paper.typ")
        text = self.command("pdftotext", "-layout", "paper.pdf", "-")
        order = [text.index(part) for part in ("+ 1", "[1] 42", "+ 2", "[1] 43")]
        self.assertEqual(order, sorted(order))

    def test_blank_print_keeps_echo_together(self):
        (
            self.root / "paper.typ"
        ).write_text("""#import "/.calepin/calepin.typ" as calepin
#show: calepin.document
```python
a = 5
print()
b = 6
print(a+b)
```
""")
        self.command(CLI, "compile", "paper.typ", "--format", "html")
        html = (self.root / "paper.html").read_text()
        self.assertEqual(html.count('class="sourceCode"'), 1)
        self.assertEqual(html.count('class="cell-output cell-output-stdout"'), 1)

    def test_html_uses_text_fallback_for_kernel_pdf(self):
        (self.root / "figure.typ").write_text("Vector figure")
        self.command("typst", "compile", "figure.typ")
        (
            self.root / "paper.typ"
        ).write_text("""#import "/.calepin/calepin.typ" as calepin
#calepin.chunk("python3", echo: false)[```
import base64
from pathlib import Path
from IPython.display import display
pdf = base64.b64encode(Path("figure.pdf").read_bytes()).decode()
display({"application/pdf": pdf, "text/plain": "PDF fallback"}, raw=True)
```]
""")
        self.command(CLI, "compile", "paper.typ", "--format", "html", "--strict")
        self.assertIn("PDF fallback", (self.root / "paper.html").read_text())
        self.command(CLI, "compile", "paper.typ", "--format", "pdf", "--strict")
        text = self.command("pdftotext", "paper.pdf", "-")
        self.assertNotIn("PDF fallback", text)

    def test_verbatim_rich_typst_is_inert(self):
        (
            self.root / "paper.typ"
        ).write_text("""#import "/.calepin/calepin.typ" as calepin
#calepin.chunk("python3", echo: false, results: "verbatim")[```
from IPython.display import display
display({"text/x-typst": '#panic("literal")'}, raw=True)
```]
""")
        self.command(CLI, "compile", "paper.typ")
        self.assertIn('#panic("literal")', self.command("pdftotext", "paper.pdf", "-"))

    def test_external_ansi_is_displayed_as_plain_text(self):
        v4 = nbformat.v4
        text = "\x1b[31mcolored\x1b[0m\x07"
        cell = v4.new_code_cell(
            outputs=[
                v4.new_output("stream", name="stdout", text=text),
                v4.new_output("error", ename="Error", evalue=text, traceback=[]),
                v4.new_output("display_data", data={"text/plain": text}),
            ]
        )
        nbformat.write(v4.new_notebook(cells=[cell]), self.shared)
        self.read("#nb.output(b, 0)")
        self.command("typst", "compile", "--features", "html", "read.typ", "read.html")
        for rendered in [
            (self.root / "read.html").read_text(),
            self.command("pdftotext", "read.pdf", "-"),
        ]:
            self.assertEqual(rendered.count("colored"), 3)
            self.assertNotIn("[31m", rendered)

    def test_modes_share_stdout_without_rerunning(self):
        source = self.root / "paper.typ"
        code = """#import "/.calepin/calepin.typ" as calepin
#calepin.chunk("python", echo: false, results: "MODE")[```
from pathlib import Path
with Path("runs").open("a") as f:
    f.write("x")
print("#str(6*7)")
```]
"""
        for mode in ("typst", "verbatim", "typst"):
            source.write_text(code.replace("MODE", mode))
            self.command(CLI, "compile", "paper.typ")
            rendered = self.command("pdftotext", "paper.pdf", "-").strip()
            self.assertIn("42" if mode == "typst" else "#str(6*7)", rendered)
            cell = json.loads(self.record.read_bytes())["cells"][0]
            self.assertEqual(cell["outputs"][0]["text"], "#str(6*7)\n")
        self.assertEqual((self.root / "runs").read_text(), "x")

    def test_stream_boundaries(self):
        py = """print("a")
print("b")
print("c ", end="")
print("d", end="")"""
        cases = [("python", py), ("python3", py)]
        if shutil.which("Rscript"):
            cases.append(("r", 'cat("a\\n")\ncat("b\\n")\ncat("c ")\ncat("d")'))
        source = '#import "/.calepin/calepin.typ" as calepin\n'
        for lang, code in cases:
            source += f'#calepin.chunk("{lang}")[```\n{code}\n```]\n'
        (self.root / "paper.typ").write_text(source)
        self.command(CLI, "compile", "paper.typ")
        self.command(CLI, "export", "paper.typ")
        record = json.loads((self.root / "paper.ipynb").read_bytes())
        nbformat.validate(record)
        self.assertEqual(len(record["cells"]), len(cases))
        for cell in record["cells"]:
            self.assertEqual(
                "".join(o["text"] for o in cell["outputs"]), "a\nb\nc d", cell["source"]
            )

    def test_strict_export_distinguishes_disabled_and_missing_engines(self):
        source = self.root / "paper.typ"
        for engine, enabled in [
            ("missingkernel", True),
            ("julia-missingkernel", True),
            ("missingkernel", False),
        ]:
            source.write_text(f'''#import "/.calepin/calepin.typ" as calepin
#calepin.chunk("{engine}",eval: {str(enabled).lower()})[```
1
```]
''')
            self.command(CLI, "compile", "paper.typ")
            self.command(
                CLI,
                "export",
                "paper.typ",
                "--strict",
                error="did not run" if enabled else None,
            )
            self.assertEqual((self.root / "paper.ipynb").exists(), not enabled)

    def install_kernel(self, name):
        kernel = self.root / "jupyter/kernels" / name
        kernel.mkdir(parents=True)
        command = [sys.executable, "-m", "ipykernel_launcher", "-f"]
        spec = {
            "argv": [*command, "{connection_file}"],
            "display_name": "Test recovery",
            "language": "python",
        }
        (kernel / "kernel.json").write_text(json.dumps(spec))

    def test_missing_tools_are_noticed_once_installed(self):
        (self.root / "calepin.toml").write_text(
            'title = "Site"\n[executables]\npython = "bin/python"\n'
        )
        code = """#import "/.calepin/calepin.typ" as calepin
#calepin.setup(echo: false)
```python
_ = open("runs", "a").write("x")
print("ran")
```
```recovery
print("kernel", "ran")
```
"""
        # The site is in a folder of its own, away from what is built here.
        (self.root / "pages").mkdir()
        (self.root / "pages/index.typ").write_text(code)
        (self.root / "paper.typ").write_text(code)
        site = [CLI, "compile", "pages", "out", "--config", "calepin.toml"]
        page = [CLI, "compile", "paper.typ", "--config", "calepin.toml"]
        for warning in ["executable not found", "no results for `chunk-1`"]:
            self.command(*page)
            self.assertIn(warning, self.stderr)
            self.assertNotIn("ran", self.words())
        self.command(*site)

        python = self.root / "bin/python"
        python.parent.mkdir()
        python.write_text(f'#!/bin/sh\nexec "{sys.executable}" "$@"\n')
        python.chmod(0o755)
        # The fence without a kernel does not make the code run every time.
        for _ in range(2):
            self.command(*page)
            self.assertEqual(self.words().count("ran"), 1)
            self.assertNotIn("no results", self.stderr)
            self.assertEqual((self.root / "runs").read_text(), "x")
        self.command(*site)
        self.assertIn("<code>ran", (self.root / "out/index.html").read_text())

        self.install_kernel("recovery-1.2")
        self.command(CLI, "export", "paper.typ", *page[3:], error="stale")
        for _ in range(2):
            self.command(*page)
            self.assertIn("kernel ran", " ".join(self.words()))
            self.assertEqual((self.root / "runs").read_text(), "xx")

    def test_strict_compile_retries_newly_installed_kernel(self):
        (
            self.root / "paper.typ"
        ).write_text("""#import "/.calepin/calepin.typ" as calepin
#calepin.chunk("calepinrecovery")[```
print(42)
```]
""")
        self.command(CLI, "compile", "paper.typ")
        self.command(CLI, "export", "paper.typ", "--strict", error="did not run")
        self.install_kernel("calepinrecovery")
        self.command(CLI, "compile", "paper.typ", "--strict")
        self.command(CLI, "export", "paper.typ", "--strict")
        output = json.loads((self.root / "paper.ipynb").read_bytes())["cells"][0][
            "outputs"
        ]
        self.assertEqual(output[0]["text"], "42\n")

    def test_unusual_kernel_messages_do_not_stop_the_build(self):
        chunks = [
            # What a shell kernel sends after `grep` finds nothing.
            'send("error", ename="", evalue="1", traceback=[])\nprint("after status")',
            'send("display_data", data={"text/plain": "no metadata"}, metadata=None)',
            'send("display_data", data={"image/png": "", "text/plain": "empty png"}, metadata={})',
            'send("display_data", data={"image/png": "@@"}, metadata={})\nprint("bad png")',
            # Three valid bytes that are no image, and a value that nbformat forbids.
            'send("display_data", data={"image/png": "AAAA", "text/plain": "no png"}, metadata={})',
            'send("display_data", data={"a/b": {"c": 1}, "text/plain": "other type"}, metadata={})',
            'display("first use", display_id="same")',
            'display("second use", display_id="same")',
        ]
        setup = """from IPython.display import display
def send(kind, **content):
    kernel = get_ipython().kernel
    kernel.send_response(kernel.iopub_socket, kind, content)"""
        (self.root / "paper.typ").write_text(
            '#import "/.calepin/calepin.typ" as calepin\n'
            + "\n".join(
                f'#calepin.chunk("python3", echo: false)[```\n{code}\n```]'
                for code in [setup, *chunks]
            )
        )
        self.command(CLI, "compile", "paper.typ")
        text = self.command("pdftotext", "paper.pdf", "-")
        for expected in [
            "after status",
            "no metadata",
            "empty png",
            "bad png",
            "empty or invalid image",
            "no png",
            "other type",
            "first use",
            "second use",
        ]:
            self.assertIn(expected, text)
        nbformat.validate(nbformat.read(self.record, 4))

    def test_kernel_that_cannot_answer_stops_the_build(self):
        lost = """print("partial")
session = get_ipython().kernel.session
send = session.send
def without_idle(stream, kind, content=None, *args, **kwargs):
    if kind != "status" or content != {"execution_state": "idle"}:
        return send(stream, kind, content, *args, **kwargs)
session.send = without_idle"""
        for code, error in [
            ("import os\nos._exit(1)", "kernel stopped before the chunk finished"),
            (lost, "some of its output was lost"),
        ]:
            with self.subTest(error):
                (self.root / "paper.typ").write_text(
                    '#import "/.calepin/calepin.typ" as calepin\n'
                    f'#calepin.chunk("python3", error: true)[```\n{code}\n```]\n'
                )
                self.command(CLI, "compile", "paper.typ", error=error)
                self.assertFalse(self.record.exists())

    def test_kernel_may_run_silently_and_fail_its_first_start(self):
        started = self.root / "started"
        launcher = self.root / "launcher.py"
        launcher.write_text(f"""import pathlib, runpy, sys
marker = pathlib.Path({str(started)!r})
if not marker.exists():
    marker.touch()
    sys.exit(1)
runpy.run_module("ipykernel_launcher", run_name="__main__")
""")
        kernel = self.root / "jupyter/kernels/calepinflaky"
        kernel.mkdir(parents=True)
        (kernel / "kernel.json").write_text(
            json.dumps(
                {
                    "argv": [sys.executable, str(launcher), "-f", "{connection_file}"],
                    "display_name": "Fails once",
                    "language": "python",
                }
            )
        )
        (
            self.root / "paper.typ"
        ).write_text("""#import "/.calepin/calepin.typ" as calepin
#calepin.chunk("calepinflaky")[```
import time
time.sleep(4)
print("finished")
```]
""")
        self.command(CLI, "compile", "paper.typ", "--strict")
        self.assertTrue(started.exists())
        self.assertIn("finished", self.command("pdftotext", "paper.pdf", "-"))

    def test_kernel_failure_reports_traceback(self):
        (
            self.root / "paper.typ"
        ).write_text("""#import "/.calepin/calepin.typ" as calepin
#calepin.chunk("python3")[```
def failed_computation():
    raise ValueError("broken")
failed_computation()
```]
""")
        self.command(CLI, "compile", "paper.typ", error="failed_computation")

    @unittest.skipUnless(os.name == "posix", "watch shutdown uses SIGTERM")
    def test_export_preserves_live_watch(self):
        source = self.root / "paper.typ"
        source.write_text("""#import "/.calepin/calepin.typ" as calepin
#calepin.chunk("python",store-set:"x")[```
x = 42
print(x)
```]
""")

        pdf = self.root / "paper.pdf"

        def entries(pattern="*.typ"):
            return {
                p.name: p.read_bytes()
                for p in self.root.glob(".calepin-entry." + pattern)
            }

        with self.background("watch", "paper.typ") as wait_for:
            wait_for(pdf.exists)
            before = entries()
            self.assertTrue(any(name.endswith(".wrapper.typ") for name in before))
            self.command(CLI, "export", "paper.typ")
            self.command(CLI, "export", "paper.typ", error="--force")
            self.command(CLI, "compile", "paper.typ", "other.pdf")
            self.command(CLI, "compile", "paper.typ", "--format", "script")
            self.assertEqual(entries(), before)
            source.write_text(source.read_text().replace("42", "43"))

            def updated():
                # Typst may be halfway through writing the PDF.
                text = subprocess.run(["pdftotext", pdf, "-"], capture_output=True)
                return b"43" in text.stdout

            wait_for(updated)
        self.assertEqual(entries("*"), {})
        # An editor restarts the watcher without waiting for the old one.
        with self.background("watch", "--eval-only", "paper.typ"):
            with self.background("watch", "--eval-only", "paper.typ") as wait_for:
                source.write_text(source.read_text().replace("43", "44"))
                wait_for(lambda: b"44" in self.record.read_bytes())

    @contextlib.contextmanager
    def background(self, *args, stop=signal.SIGTERM):
        with subprocess.Popen(
            [CLI, *args],
            cwd=self.root,
            start_new_session=True,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        ) as proc:

            def wait_for(check):
                deadline = time.monotonic() + 30
                while time.monotonic() < deadline:
                    self.assertIsNone(proc.poll(), "the process stopped early")
                    if check():
                        return
                    time.sleep(0.1)
                self.fail("the process did not produce the expected result")

            try:
                yield wait_for
                if stop == signal.SIGTERM:
                    proc.send_signal(stop)
                    proc.wait(timeout=10)
            finally:
                if proc.poll() is None:
                    os.killpg(proc.pid, signal.SIGKILL)

    def test_kernel_display_state_reaches_pdf_and_export(self):
        source = self.root / "paper.typ"
        source.write_text("""#import "/.calepin/calepin.typ" as calepin
#calepin.chunk("python3", echo: false)[```
from IPython.display import display, clear_output
display("discarded")
clear_output(wait=True)
h = display("obsolete", display_id=True)
h.update("current")
```]
""")
        self.command(CLI, "compile", "paper.typ", "--strict")
        self.command(CLI, "export", "paper.typ")
        book = json.loads((self.root / "paper.ipynb").read_bytes())
        nbformat.validate(book)
        outputs = book["cells"][0]["outputs"]
        self.assertEqual(len(outputs), 1)
        self.assertIn("current", outputs[0]["data"]["text/plain"])
        text = self.command("pdftotext", "paper.pdf", "-")
        self.assertIn("current", text)
        self.assertNotIn("discarded", text)
        self.assertNotIn("obsolete", text)
        previous = self.record.read_bytes()
        source.write_text(
            source.read_text()
            + """
#calepin.chunk("python3", error: true)[```
h.update("new value")
```]
"""
        )
        self.command(CLI, "compile", "paper.typ", error="display updates across chunks")
        self.assertEqual(self.record.read_bytes(), previous)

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

    @unittest.skipUnless(os.name == "posix", "kill the whole engine process group")
    def test_interrupted_writer_and_overlapping_compile(self):
        source = self.root / "paper.typ"
        source.write_text("""#import "@preview/calepin:0.1.0" as calepin
#calepin.chunk("python", echo: false)[```
print("original")
```]
""")
        self.command(CLI, "compile", "paper.typ")
        previous = self.record.read_bytes()
        source.write_text(
            source.read_text().replace(
                'print("original")',
                'import time, pathlib\npathlib.Path("started").touch()\ntime.sleep(60)',
            )
        )
        with self.background("compile", "paper.typ", stop=signal.SIGKILL) as wait_for:
            wait_for((self.root / "started").exists)
        self.assertEqual(self.record.read_bytes(), previous)
        self.command(CLI, "export", "paper.typ", error="stale")
        source.write_text(
            source.read_text().replace("time.sleep(60)", 'print("recovered")')
        )
        self.command(CLI, "compile", "paper.typ")
        self.assertIn("recovered", self.command("pdftotext", "paper.pdf", "-"))
        self.assertEqual(list(self.root.glob(".calepin-entry.*")), [])

    def test_overlapping_compiles_run_the_code_once(self):
        (
            self.root / "paper.typ"
        ).write_text("""#import "/.calepin/calepin.typ" as calepin
#calepin.chunk("python")[```
import time
_ = open("runs", "a").write("x")
time.sleep(2)
print("finished")
```]
""")
        runs = self.root / "runs"
        with self.background("compile", "paper.typ") as wait_for:
            wait_for(runs.exists)
            self.command(CLI, "compile", "paper.typ", "second.pdf")
            self.assertIn("waiting for another build", self.stderr)
        self.assertEqual(runs.read_text(), "x")
        self.assertIn("finished", self.command("pdftotext", "second.pdf", "-"))

    def test_builds_with_different_artifacts_run_side_by_side(self):
        # The two builds wait for each other, so that they render together.
        (
            self.root / "paper.typ"
        ).write_text("""#import "/.calepin/calepin.typ" as calepin
#calepin.chunk("python", echo: false)[```
import os, pathlib, time
pathlib.Path(f"run-{os.getpid()}").touch()
while len(list(pathlib.Path().glob("run-*"))) < 2:
    time.sleep(0.01)
print("finished")
```]
""")
        command = [CLI, "compile", "paper.typ"]
        with subprocess.Popen(
            [*command, "--timeout", "30"], cwd=self.root, stderr=subprocess.PIPE
        ) as other:
            self.command(
                *command, "b.pdf", "--timeout", "30", "--set", "asset-dir=other"
            )
            error = other.communicate(timeout=60)[1]
        self.assertEqual(other.returncode, 0, error)
        self.assertEqual(self.words(), ["finished"])
        self.assertEqual(self.words("b.pdf"), ["finished"])
        self.assertEqual(list(self.root.glob(".calepin-entry*")), [])

    def test_killed_export_leaves_nothing_after_the_next_run(self):
        (self.root / "paper.typ").write_text("Hello\n")
        self.command(CLI, "compile", "paper.typ")
        # A typst that never answers keeps the export alive until it is killed.
        slow = self.root / "slow-typst"
        slow.write_text(
            '#!/bin/sh\n[ "$1" = --version ] && exec typst --version\n'
            "touch started\nexec sleep 60\n"
        )
        slow.chmod(0o755)
        (self.root / "slow.toml").write_text('[executables]\ntypst = "./slow-typst"\n')
        entries = lambda: list(self.root.glob(".calepin-entry.*"))
        with self.background(
            "export", "paper.typ", "--config", "slow.toml", stop=signal.SIGKILL
        ) as wait_for:
            wait_for((self.root / "started").exists)
        self.assertNotEqual(entries(), [])
        self.command(CLI, "compile", "paper.typ")
        self.assertEqual(entries(), [])

    def test_listing_shows_the_first_visible_figure(self):
        site = self.root / "site"
        site.mkdir()
        (site / "calepin.toml").write_text('title = "Site"\nasset-dir = "_assets"\n')
        (site / "index.typ").write_text("""#import "/_assets/calepin.typ"
#for page in calepin.pages() [
  #let figure = page.thumbnail
  #if figure != none { image(figure, alt: page.path) }
]
""")
        chunk = """#calepin.chunk("python3", label: "%s", results: "%s")[```
from IPython.display import SVG
SVG('<svg xmlns="http://www.w3.org/2000/svg" width="%d" height="10"/>')
```]
"""
        header = '#import "/_assets/calepin.typ"\n'

        def listed():
            self.command(CLI, "compile", "-q", "site", "out")
            html = (self.root / "out/index.html").read_text().split("<body", 1)[1]
            images = re.findall(r'<img[^>]*src="data:image/svg[^,]*,([^"]*)"', html)
            return [base64.b64decode(image).decode() for image in images]

        post = site / "post.typ"
        post.write_text(
            header + chunk % ("a", "hide", 71) + chunk % ("b", "render", 72)
        )
        (site / "plain.typ").write_text("No figure here.\n")
        images = listed()
        self.assertEqual(len(images), 1)
        self.assertIn('width="72"', images[0])
        # Hiding the figure later removes it from the listing as well.
        post.write_text(post.read_text().replace("render", "hide"))
        self.assertEqual(listed(), [])

    def test_multiline_media(self):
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
        self.read('#nb.image(b, 0, index: 1, width: 1cm, alt: "Preview")')
        self.command("typst", "compile", "--features", "html", "read.typ", "read.html")
        html = (self.root / "read.html").read_text()
        self.assertIn("data:image/svg+xml;base64,", html)
        self.assertIn("Preview", html)
        self.assertRegex(html, r"width:\s*28\.3\d*pt")
        cell.outputs[1].data = {"image/png": "invalid!"}
        self.shared.write_text(json.dumps(book))
        self.read("#nb.image(b, 0, index: 1)", "Invalid base64 image")

    def test_open_notebooks_are_independent(self):
        v4 = nbformat.v4
        for name, code in [("shared", "first"), ("other", "second")]:
            nbformat.write(
                v4.new_notebook(cells=[v4.new_code_cell(code)]),
                self.root / f"{name}.ipynb",
            )
        self.read("""#let other = nb.open(path("other.ipynb"))
#assert.eq(b.dialect, "jupyter")
#assert.eq(nb.source(other, 0), "second")
#assert.eq(nb.source(b, 0), "first")""")

    def test_external_cells_are_data(self):
        v4 = nbformat.v4
        cell = v4.new_code_cell(
            'print("source")',
            id="alpha",
            metadata={"calepin": {"label": "fit", "engine": "python"}},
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
        book = v4.new_notebook(
            cells=[v4.new_markdown_cell("skip"), cell],
            metadata={"calepin": {"schema": 1, "store": {}}},
        )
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
        book.cells.append(
            v4.new_code_cell(id="beta", metadata={"calepin": {"label": "fit"}})
        )
        nbformat.write(book, self.shared)
        self.read('#nb.code(b, "fit")', "Ambiguous label")
        self.read('#nb.code(b, (id: "beta"))')
        book.cells[-1].id = "alpha"
        self.shared.write_text(json.dumps(book))
        self.read("#nb.code(b, 0)", "Duplicate notebook cell ID")
        book.nbformat = 5
        self.shared.write_text(json.dumps(book))
        self.read("#nb.code(b, 0)", "Expected an nbformat 4 notebook")

    def test_reader_describes_calepin_cells(self):
        cell = nbformat.v4.new_code_cell(
            "x = 42\nx",
            id="abc",
            metadata={
                "calepin": {
                    "engine": "python",
                    "label": "fit",
                    "options": {"echo": False, "inline-output": True},
                }
            },
        )
        cell.source = cell.source.splitlines(keepends=True)
        metadata = {"calepin": {"schema": 1, "store": {"x": 42}}}
        book = {"nbformat": 4, "nbformat_minor": 5, "metadata": metadata}
        book["cells"] = [cell]
        self.shared.write_text(json.dumps(book))
        self.read("""#for key in (0, "fit", (id: "abc")) {
  let cell = nb.describe(b, key)
  assert.eq((cell.label, cell.kind, cell.language), ("fit", "inline", "python"))
  assert.eq(cell.options.echo, false)
  assert.eq(nb.source(b, key), "x = 42\\nx")
}
#assert.eq((b.dialect, nb.value(b, "x")), ("calepin", 42))""")
        # A record from an unknown future version is an ordinary notebook.
        metadata["calepin"]["schema"] = 99
        self.shared.write_text(json.dumps(book))
        self.read("""#assert.eq((b.dialect, b.store), ("jupyter", (:)))
#assert.eq(nb.describe(b, 0).label, none)""")

    def test_malformed_notebooks_give_a_clear_error(self):
        source = ["hello", 2]
        cell = {"cell_type": "code", "metadata": {}, "source": source, "outputs": []}
        for cells, error in [
            ([None], "Unknown cell type"),
            ([cell], "Expected text or an array of lines"),
            ([{**cell, "source": "", "outputs": None}], "Missing outputs"),
            (None, "Expected an nbformat 4 notebook"),
        ]:
            with self.subTest(error=error):
                book = {"nbformat": 4, "metadata": {}, "cells": cells}
                self.shared.write_text(json.dumps(book))
                self.read("#nb.code(b, 0)", error)


if __name__ == "__main__":
    unittest.main()
