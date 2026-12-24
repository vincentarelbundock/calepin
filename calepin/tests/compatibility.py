"""Compare two Calepin binaries on trusted inputs in isolated directories.

Run with the project's Python environment on PATH, Typst, R and Poppler.
The baseline must write legacy results.json (e.g. 0.0.67).
"""

import argparse
import base64
import hashlib
import json
import shutil
import subprocess
import tempfile
import time
from pathlib import Path
from urllib.parse import unquote_to_bytes

from bs4 import BeautifulSoup

ROOT = Path(__file__).resolve().parents[2]
IGNORE = shutil.ignore_patterns(".calepin", ".git", ".venv", "node_modules")


def run(cwd, *args, failure=None):
    result = subprocess.run(
        args, check=False, cwd=cwd, capture_output=True, timeout=240
    )
    if failure is None:
        if result.returncode:
            raise RuntimeError(f"{args}: {result.stderr.decode()}")
    elif not result.returncode or failure not in result.stderr:
        raise RuntimeError(f"{args}: expected {failure}, got {result.stderr}")
    return result.stdout


def snapshot(path, *, migrated=False):
    if path.suffix == ".pdf":
        text = run(path.parent, "pdftotext", path, "-")
        # Poppler writes all pages as successive PPM images on stdout.
        pixels = run(path.parent, "pdftoppm", "-r", "96", path)
        return text, hashlib.sha256(pixels).digest()
    doc = BeautifulSoup(path.read_bytes(), "html.parser", from_encoding="utf-8")
    if migrated and path.name in ("blog.html", "blogue.html"):
        # The source viewer embeds the deliberately changed listing template.
        source = doc.find(id="calepin-website-source-data")
        if source:
            source.decompose()
    for img in doc.find_all("img", src=True):
        src = img["src"]
        if src.startswith("data:"):
            header, data = src.split(",", 1)
            raw = (
                base64.b64decode(data)
                if ";base64" in header
                else unquote_to_bytes(data)
            )
        elif src.startswith(("http:", "https:", "//", "/")):
            continue
        else:
            raw = (
                path.parent / unquote_to_bytes(src.split("?")[0]).decode()
            ).read_bytes()
        img["src"] = hashlib.sha256(raw).hexdigest()
    return doc.get_text(), str(doc)


def compare(old, new, name):
    if old.keys() != new.keys() or not old:
        raise AssertionError(
            f"{name}: missing or extra outputs {old.keys() ^ new.keys()}"
        )
    for key in old:
        for part, a, b in zip(("text", "render"), old[key], new[key]):
            if a != b:
                i = next(
                    (i for i, (x, y) in enumerate(zip(a, b)) if x != y),
                    min(len(a), len(b)),
                )
                raise AssertionError(
                    f"{name}/{key} {part} differs at {i}: {a[i : i + 100]!r} vs {b[i : i + 100]!r}"
                )


def render(binary, folder, source, options, *, migrated=False):
    if source.is_dir():
        shutil.copytree(source, folder / "src", ignore=IGNORE)
        # The documentation config points to ../.venv/bin/python.
        venv = source.parent / ".venv"
        if venv.is_dir():
            (folder / ".venv").symlink_to(venv, target_is_directory=True)
        args = ["src", "out"]
    else:
        shutil.copytree(source.parent, folder / "src", ignore=IGNORE)
        args = [folder / "src" / source.name, folder / "out" / ("paper." + options[1])]
        (folder / "out").mkdir()
    start = time.monotonic()
    run(folder, binary, "compile", *args, *options)
    duration = time.monotonic() - start
    outputs = {
        p.relative_to(folder): snapshot(p, migrated=migrated)
        for p in (folder / "out").rglob("*")
        if p.suffix in (".pdf", ".html")
    }
    return outputs, duration


def blog(old, new, folder):
    # Upgrade just the localized listing templates as documented, leaving
    # the content, theme and website configuration untouched.
    original = folder / "original"
    fresh = folder / "fresh"
    run(folder, old, "new", "website", original)
    run(folder, new, "new", "website", fresh)
    before, _ = render(old, folder / "before", original, [], migrated=True)
    for listing, page in [("blog.typ", "blog.html"), ("fr/blog.typ", "fr/blogue.html")]:
        shutil.copyfile(fresh / listing, original / listing)
        if Path("out", page) not in before:
            raise AssertionError(f"missing listing {listing}")
    after, _ = render(new, folder / "after", original, [], migrated=True)
    compare(before, after, "blog")
    # Repeat in place with a real legacy thumbnail and change the plotted
    # data. A listing that still reads results.json could silently show it.
    site = folder / "before/src"
    post = site / "posts/code-and-results.typ"
    body = post.read_text() + "\n```r\n#| fig-device-format: png\nplot(1:3)\n```\n"

    def thumbnail(binary, destination):
        run(folder, binary, "compile", site, destination)

        def image(page):
            html = (folder / destination / page).read_text()
            doc = BeautifulSoup(html, "html.parser")
            return {img["src"] for img in doc.select('img[src^="data:image/png"]')}

        shared = image("blog.html") & image("posts/code-and-results.html")
        if len(shared) != 1:
            raise AssertionError("expected one post image in the listing")
        return shared.pop()

    post.write_text(body)
    previous = thumbnail(old, "legacy")
    # Without the documented template change, the build must fail visibly.
    post.write_text(body.replace("plot(1:3)", "plot(2:1)"))
    run(folder, new, "compile", site, "unmigrated", failure=b"results.json")
    for listing in ("blog.typ", "fr/blog.typ"):
        shutil.copyfile(fresh / listing, site / listing)
    post.write_text(body.replace("plot(1:3)", "plot(3:1)"))
    if thumbnail(new, "updated") == previous:
        raise AssertionError("stale thumbnail after migration")
    print(
        f"PASS bilingual blog migration ({len(after)} outputs) and thumbnail refresh",
        flush=True,
    )


def migration(old, new, folder):
    source = folder / "paper.typ"
    cache = folder / ".calepin/paper"
    record = cache / "results.ipynb"
    runs = folder / "runs"
    code = """#import "/.calepin/calepin.typ" as calepin
#show: calepin.document
```python
#| echo: false
with open("runs", "a") as f:
    f.write("x")
print("original")
```
"""
    source.write_text(code)

    def check(binary, count, expected):
        run(folder, binary, "compile", source, "--strict")
        text = run(folder, "pdftotext", "paper.pdf", "-")
        if text.strip() != expected or runs.read_text() != "x" * count:
            raise AssertionError((text, runs.read_text(), count))

    check(old, 1, b"original")
    legacy = (cache / "results.json").read_bytes()
    check(new, 2, b"original")
    check(new, 2, b"original")
    previous = record.read_bytes()
    source.write_text(code.replace("original", "updated"))
    run(folder, new, "export", source, failure=b"stale")
    check(new, 3, b"updated")
    if (cache / "results.json").exists():
        raise AssertionError("outdated results are still readable by old templates")
    if (cache / "results.legacy.json").read_bytes() != legacy:
        raise AssertionError("upgrade lost legacy data")
    # Simulate interrupted publication: old record with a newer fingerprint.
    for count, damaged in enumerate((previous, b'{"cells":'), 4):
        record.write_bytes(damaged)
        run(folder, new, "export", source, failure=b"stale")
        check(new, count, b"updated")
        if json.loads(record.read_bytes())["nbformat"] != 4:
            raise AssertionError("invalid recovered notebook")
    check(old, 6, b"updated")
    check(new, 7, b"updated")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--site", type=Path, action="append", default=[])
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--sites-only", action="store_true")
    group.add_argument(
        "--core",
        action="store_true",
        help="Skip examples requiring external Typst packages",
    )
    args = parser.parse_args()
    old, new = args.baseline.resolve(), args.candidate.resolve()
    cases = []
    if not args.sites_only:
        with tempfile.TemporaryDirectory() as d:
            migration(old, new, Path(d))
            print("PASS migration, cache reuse, recovery and rollback", flush=True)
        with tempfile.TemporaryDirectory() as d:
            blog(old, new, Path(d))
        for fmt in ("pdf", "html"):
            cases.append(
                (
                    ROOT / "tests/fixtures/compatibility.typ",
                    ["--format", fmt, "--strict", "--set", "asset-dir=_assets"],
                )
            )
    if not args.core and not args.sites_only:
        cases.append(
            (
                ROOT / "docs-src/themes/examples/classicthesis/book.typ",
                ["--format", "pdf", "--set", "theme=./theme", "--strict"],
            )
        )
        cases.append(
            (
                ROOT / "docs-src/slides/examples/slides.typ",
                ["--format", "pdf", "--strict"],
            )
        )
        cases.append((ROOT / "docs-src/tips/examples/codly.typ", ["--format", "pdf"]))
        for fmt in ("pdf", "html"):
            cases.append(
                (
                    ROOT / "docs-src/themes/examples/tufte/tufte.typ",
                    ["--format", fmt, "--set", "theme=./theme", "--strict"],
                )
            )
    cases.extend((site.resolve(), []) for site in args.site)
    failures = []
    for source, options in cases:
        name = f"{source} {' '.join(options)}"
        try:
            with tempfile.TemporaryDirectory() as d:
                a, t1 = render(old, Path(d) / "old", source, options)
                b, t2 = render(new, Path(d) / "new", source, options)
                compare(a, b, name)
                print(
                    f"PASS {name} ({len(a)} outputs, {t1:.2f}s -> {t2:.2f}s)",
                    flush=True,
                )
        except (
            AssertionError,
            RuntimeError,
            OSError,
            ValueError,
            subprocess.TimeoutExpired,
        ) as error:
            print(f"FAIL {name}: {error}", flush=True)
            failures.append(name)
    if failures or not cases:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
