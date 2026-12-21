# Embedded notebook figures

Run `uv run sandbox/embedded/run.py 3 7` from the repository root. The arguments
select the number of four-figure sets and the number of timed runs per variant.
Requires Typst with HTML support and Poppler's `pdftoppm`. The first run fetches
Pillow and nbformat. The benchmark uses the production reader and its bundled codec.

The script builds a validated notebook with SVG, PNG, JPEG and PDF outputs.
It compiles the notebook in a separate directory with no figure files, compares
every page to a file-based render at 96 dpi, and checks the HTML data URLs
against the original bytes. PDF outputs include an SVG alternative for HTML.
The script removes its temporary files on exit.

The benchmark times separate Typst PDF compilations in alternating order
after one warmup per variant. It includes JSON loading and rendering, excludes
fixture generation and compares against a simple JSON list of paths. It does
not measure Calepin execution, watch mode or full document builds.
