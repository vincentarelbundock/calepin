# /// script
# dependencies = ["nbformat>=5.10", "pillow"]
# ///
"""Run with uv run sandbox/embedded/run.py [number of sets] [repetitions]."""

import base64
import json
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from html.parser import HTMLParser
from pathlib import Path

import nbformat
from PIL import Image

HERE = Path(__file__).resolve().parent
SETS = int(sys.argv[1]) if len(sys.argv) > 1 else 1
RUNS = int(sys.argv[2]) if len(sys.argv) > 2 else 5


class Images(HTMLParser):
    def __init__(self):
        super().__init__()
        self.images = []

    def handle_starttag(self, tag, attrs):
        if tag == "img":
            header, body = dict(attrs)["src"].split(",", 1)
            self.images.append((header, base64.b64decode(body, validate=True)))


def run(directory, *args):
    return subprocess.run(
        args, cwd=directory, check=True, stdout=subprocess.PIPE
    ).stdout


def fixture(files, embedded):
    cells, paths, expected = [], [], []
    photo = Image.open(HERE.parent / "revealjs/images/flowers_02.jpg").convert("RGB")
    for i in range(SETS):
        stem = f"plot-{i}"
        chart = f"""<svg xmlns="http://www.w3.org/2000/svg" width="420" height="110">
<rect width="420" height="110" fill="#eff6ff"/>
<path d="M0 100 L90 50 L180 65 L300 20 L420 {35 + i % 60}" stroke="#166784"
 stroke-width="5" fill="none"/></svg>"""
        (files / f"{stem}.svg").write_text(chart)
        (files / "chart.typ").write_text(
            f"#set page(width: 420pt, height: 110pt, margin: 0pt)\n"
            f'#image("{stem}.svg", width: 100%)'
        )
        run(files, "typst", "compile", "chart.typ", f"{stem}.pdf")
        # Vary the crop to avoid benchmarking repeated cache hits.
        crop = photo.crop((i, 0, i + 800, 500))
        crop.save(files / f"{stem}.png")
        crop.save(files / f"{stem}.jpg", quality=90)
        for ext, mime in [
            ("svg", "image/svg+xml"),
            ("png", "image/png"),
            ("jpg", "image/jpeg"),
            ("pdf", "application/pdf"),
        ]:
            path = files / f"{stem}.{ext}"
            paths.append(path.name)
            raw = path.read_bytes()
            value = raw.decode() if ext == "svg" else base64.b64encode(raw).decode()
            if (
                ext == "jpg" and i == 0
            ):  # Exercise wrapped input as well as compact base64.
                value = base64.encodebytes(raw).decode()
            data = {mime: value}
            if ext == "pdf":
                # Standard MIME bundle with a web-compatible fallback.
                data["image/svg+xml"] = chart
                expected.append(("data:image/svg+xml;base64", chart.encode()))
            else:
                expected.append((f"data:{mime};base64", raw))
            cell = nbformat.v4.new_code_cell(id=f"{stem}-{ext}")
            cell.outputs = [
                nbformat.v4.new_output(
                    "display_data", data=data, metadata={"calepin_mime": mime}
                )
            ]
            cells.append(cell)

    notebook = nbformat.v4.new_notebook(cells=cells)
    nbformat.validate(notebook)
    nbformat.write(notebook, embedded / "results.ipynb")
    (files / "paths.json").write_text(json.dumps(paths))
    (files / "demo.typ").write_text(
        '#for path in json("paths.json") { image(path, width: 100%) }'
    )
    return expected, sum((files / p).stat().st_size for p in paths)


def main():
    with tempfile.TemporaryDirectory() as tmp:
        files, embedded = Path(tmp) / "files", Path(tmp) / "embedded"
        files.mkdir()
        embedded.mkdir()
        shutil.copy(HERE / "demo.typ", embedded)
        shutil.copytree(
            HERE.parents[1] / "calepin/src/assets/typst-runtime/reader",
            embedded / "reader",
        )
        expected, size = fixture(files, embedded)
        print(
            f"{len(expected)} figures, {size:,} bytes external, "
            f"{(embedded / 'results.ipynb').stat().st_size:,} bytes notebook"
        )
        timings = {files: [], embedded: []}
        for i in range(RUNS + 1):
            for directory in [files, embedded] if i % 2 == 0 else [embedded, files]:
                start = time.perf_counter()
                run(directory, "typst", "compile", "demo.typ")
                if i:
                    timings[directory].append((time.perf_counter() - start) * 1000)
        for directory, samples in timings.items():
            print(
                f"{directory.name} median of {RUNS}: {statistics.median(samples):.1f} ms"
            )

        def pixels(directory):
            return run(directory, "pdftoppm", "-r", "96", "demo.pdf")

        assert pixels(files) == pixels(embedded), "PDF raster mismatch"
        run(embedded, "typst", "compile", "--features", "html", "demo.typ", "demo.html")
        parser = Images()
        parser.feed((embedded / "demo.html").read_text())
        assert parser.images == expected, "HTML image mismatch"
        print("PDF pixels and HTML bytes match.")


if __name__ == "__main__":
    main()
