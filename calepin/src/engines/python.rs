// Python engine session via a persistent python3 subprocess.
//
// ## Design
//
// A single python3 process runs for the lifetime of the document render. On init,
// the bootstrap script is piped directly to stdin (`python3 -s -u -c ...`). It sets up
// a read-eval loop over stdin/stdout using a sentinel-delimited protocol (see
// subprocess.rs and PROTOCOL.md). All chunks execute in a shared `_globals` dict, so
// variables persist across chunks, notebook semantics by design.
//
// `capture()` exec()s the code one top-level statement at a time, capturing
// stdout, warnings, errors, and matplotlib figures per statement. Two capture
// layers run together: `sys.stdout` is swapped for a StringIO buffer (catches
// ordinary `print()`), and fd 1 is `os.dup2`'d to a temp file for the duration
// of the statement (catches anything that bypasses the Python-level stream,
// such as `subprocess.run([...])`, `os.system()`, or a C extension writing to
// the real file descriptor). Both are merged into one OUTPUT part.
//
// Matplotlib is set to the non-interactive Agg backend at startup. After each
// chunk, every open figure is saved (multiple figures per chunk are supported)
// and `plt.close("all")` always runs, even for a chunk with no figure path (a
// `tbl-*` chunk) -- otherwise a stray plot left open there would be picked up
// and saved by the next chunk that does have one.
//
// ## Functions
//
// - PythonSession::init_with_program(): Spawn python3 with the bootstrap read-eval loop.
// - PythonSession::capture():           Execute a Python code chunk with output/warning/error/plot
//                                        capture using the sentinel protocol.

use anyhow::{Context, Result};
use std::path::Path;

use super::subprocess::SubprocessSession;
use super::{build_payload, make_sentinel};
use crate::utils::process;
use crate::utils::tools;

/// Bootstrap Python script sent once at startup.
/// Sets up a read-eval loop that reads sentinel-delimited code blocks from stdin,
/// executes them with output/warning/error/plot capture, and writes
/// sentinel-delimited results to stdout.
const PYTHON_BOOTSTRAP: &str = r#"
import sys, io, os, json, tempfile, traceback

# Calepin writes and reads UTF-8. Python would use the code page on Windows, and
# would run different text than the document shows.
sys.stdin.reconfigure(encoding="utf-8")
sys.stdout.reconfigure(encoding="utf-8", errors="backslashreplace")

# Force non-interactive matplotlib backend before any user code can import it.
# The env var is checked by matplotlib on first import -- no import needed here.
os.environ["MPLBACKEND"] = "Agg"

def _calepin_matplotlib_in_use():
    # No figure can exist until something has loaded this module; pyplot and
    # everything that plots through it do. Importing matplotlib ourselves just
    # to look for figures would slow down every document that never plots.
    return "matplotlib.figure" in sys.modules

# Shared globals dict gives notebook-style variable persistence across chunks.
# Note: objects accumulate here for the lifetime of the subprocess (by design).
# Requires Python 3.9+ for str.removesuffix().
# __name__ is set so chunk code can use `if __name__ == "__main__":` guards
# the way a real script or notebook cell would.
_globals = {"__builtins__": __import__("builtins"), "__name__": "__main__"}

def _calepin_plot_path(base, index):
    if index <= 1:
        return base
    root, ext = os.path.splitext(base)
    if root.endswith("-1"):
        root = root[:-2]
    return f"{root}-{index}{ext}"

def _calepin_format_exc():
    # Strip the bootstrap's own frame (compiled with filename "<string>" since
    # this script is passed via `python3 -c`) so a chunk's traceback shows
    # only the user's code, not calepin's read-eval loop.
    exc_type, exc_value, tb = sys.exc_info()
    while tb is not None and tb.tb_frame.f_code.co_filename == "<string>":
        tb = tb.tb_next
    return "".join(traceback.format_exception(exc_type, exc_value, tb))

while True:
    header = sys.stdin.readline()
    if not header:
        break
    sentinel = header.strip().removesuffix("_BEGIN")
    end_marker = sentinel + "_END"

    lines = []
    while True:
        line = sys.stdin.readline()
        if not line or line.strip() == end_marker:
            break
        lines.append(line)

    # First line is metadata, rest is code
    meta_line = lines[0].strip() if lines else ""
    code = "".join(lines[1:])

    # Parse metadata: JSON preferred, semicolon format as fallback for legacy callers.
    meta = {}
    if meta_line.startswith("META:"):
        raw_meta = meta_line[5:]
        if raw_meta:
            try:
                meta = json.loads(raw_meta)
            except Exception:
                meta = dict(item.split("=", 1) for item in raw_meta.split(";") if "=" in item)

    fig_path = meta.get("fig_path", "")
    width = float(meta.get("width", "7"))
    height = float(meta.get("height", "5"))
    dpi = float(meta.get("dpi", "150"))

    sep = sentinel + "_SEP"
    parts = []
    if fig_path and os.path.exists(fig_path):
        try:
            os.remove(fig_path)
        except OSError as remove_err:
            parts.append(f"{sentinel}_WARNING:Failed to remove previous figure: {remove_err}")
    err = None
    warn_records = []
    old_stdout = sys.stdout
    old_stderr = sys.stderr
    # Declared up front (rather than after a successful parse) so that even a
    # syntax error still has the raw source available to flush below.
    code_lines = code.split("\n")
    prev_end = 0
    src_buf = []

    try:
        import warnings, ast as _ast
        last_expr_result = None

        def _calepin_is_matplotlib_figure(value):
            if not fig_path or not _calepin_matplotlib_in_use():
                return False
            try:
                from matplotlib.figure import Figure
            except Exception:
                return False
            return isinstance(value, Figure)

        def _calepin_is_matplotlib_display_value(value, seen=None):
            if not fig_path or value is None:
                return False
            if seen is None:
                seen = set()
            value_id = id(value)
            if value_id in seen:
                return False
            seen.add(value_id)
            module = type(value).__module__
            if module == "matplotlib" or module.startswith("matplotlib."):
                return True
            if isinstance(value, (list, tuple, set, frozenset)):
                return any(_calepin_is_matplotlib_display_value(item, seen) for item in value)
            if isinstance(value, dict):
                return any(_calepin_is_matplotlib_display_value(item, seen) for item in value.values())
            return False

        def _calepin_should_print_expr_result(value):
            return value is not None and not _calepin_is_matplotlib_display_value(value)

        with warnings.catch_warnings(record=True) as warn_records:
            warnings.simplefilter("always")
            # Calepin shows the figure itself, so Agg's complaint that it
            # cannot is noise. The override below misses a chunk that loads
            # pyplot and then calls show(). The two messages are matplotlib's
            # own, current and before 3.6, matched closely so that no other
            # warning is lost.
            for _message in (
                r"FigureCanvas\w* is non-interactive, and thus cannot be shown",
                r"Matplotlib is currently using .*, which is a non-GUI backend, so cannot show the figure",
            ):
                warnings.filterwarnings("ignore", message=_message, category=UserWarning)
            if "matplotlib.pyplot" in sys.modules:
                sys.modules["matplotlib.pyplot"].show = lambda *a, **k: None

            tree = _ast.parse(code, "<chunk>")

            open_stdout = None
            for node in tree.body:
                # Accumulate source lines (include gap: comments, blanks)
                end_line = node.end_lineno
                src_buf.extend(code_lines[prev_end:end_line])
                prev_end = end_line

                # Capture stdout per-statement, at two levels: sys.stdout for
                # ordinary print()s, and fd 1 itself (via a real dup2) for
                # anything that bypasses the Python-level stream -- a
                # subprocess.run([...]) call, os.system(), or a C extension
                # writing straight to the file descriptor. Without the fd
                # redirect that text goes straight to calepin's pipe ahead of
                # the tagged protocol frame and gets lost.
                out_buf = io.StringIO()
                err_buf = io.StringIO()
                expr_repr = None
                sys.stdout = out_buf
                sys.stderr = err_buf
                fd_capture = tempfile.TemporaryFile()
                saved_fd1 = os.dup(1)
                os.dup2(fd_capture.fileno(), 1)
                try:
                    if isinstance(node, _ast.Expr):
                        expr_code = compile(_ast.Expression(body=node.value), "<chunk>", "eval")
                        result = eval(expr_code, _globals)
                        last_expr_result = result
                        if _calepin_should_print_expr_result(result):
                            # Held back rather than printed here: the value only
                            # exists once the statement has finished, so it must
                            # trail anything the statement wrote to fd 1 while it
                            # ran (subprocess output, for one). Printing it into
                            # sys.stdout would sort it ahead of that text.
                            expr_repr = repr(result)
                    else:
                        mod = _ast.Module(body=[node], type_ignores=[])
                        _ast.fix_missing_locations(mod)
                        stmt_code = compile(mod, "<chunk>", "exec")
                        exec(stmt_code, _globals)
                except Exception:
                    err = _calepin_format_exc()
                finally:
                    sys.stdout.flush()
                    os.dup2(saved_fd1, 1)
                    os.close(saved_fd1)
                    sys.stdout = old_stdout
                    sys.stderr = old_stderr
                    fd_capture.seek(0)
                    fd_output = fd_capture.read().decode("utf-8", errors="replace")
                    fd_capture.close()

                # Chronological order within one statement: whatever print()
                # wrote, then whatever reached fd 1 underneath it, then the
                # value the statement evaluated to.
                output = out_buf.getvalue() + fd_output
                if expr_repr is not None:
                    # Separate a value from an unfinished print, including
                    # one in an earlier statement. Two writes still concatenate.
                    if output:
                        if not output.endswith("\n"):
                            output += "\n"
                    elif open_stdout is not None:
                        parts[open_stdout] += "\n"
                    output += expr_repr + "\n"
                if output:
                    # Flush accumulated source before output
                    parts.append(f"{sentinel}_SOURCE:" + "\n".join(src_buf))
                    src_buf = []
                    open_stdout = None if output.endswith("\n") else len(parts)
                    parts.append(f"{sentinel}_OUTPUT:{output}")

                diagnostics = err_buf.getvalue()
                if diagnostics:
                    parts.append(f"{sentinel}_WARNING:{diagnostics}")

                if err:
                    break

            # Flush remaining source (trailing statements + comments),
            # unconditionally -- including on error, so the statement that
            # raised is still echoed instead of silently dropped.
            remaining = src_buf + code_lines[prev_end:] if prev_end < len(code_lines) else src_buf
            if remaining and "\n".join(remaining).strip():
                parts.append(f"{sentinel}_SOURCE:" + "\n".join(remaining))
    except Exception:
        sys.stdout = old_stdout
        sys.stderr = old_stderr
        err = _calepin_format_exc()
        remaining = src_buf + code_lines[prev_end:] if prev_end < len(code_lines) else src_buf
        if remaining and "\n".join(remaining).strip():
            parts.append(f"{sentinel}_SOURCE:" + "\n".join(remaining))

    warns_list = [str(x.message) for x in warn_records]

    # Check for matplotlib figures, but only once the document has loaded
    # matplotlib itself. Figures are only saved when fig_path is set (i.e. not
    # a table chunk), but every open figure is always closed below -- a plot
    # left open in a `tbl-*` chunk must not leak into the next chunk that
    # does have a figure path.
    # bbox_inches="tight" recomputes layout, so set_size_inches after user
    # code is fine even if user called tight_layout().
    has_plot = False
    if _calepin_matplotlib_in_use():
        try:
            import matplotlib.pyplot as plt
            if fig_path:
                figs = []
                seen_figs = set()
                if _calepin_is_matplotlib_figure(last_expr_result):
                    figs.append(last_expr_result)
                    seen_figs.add(id(last_expr_result))
                for num in plt.get_fignums():
                    fig = plt.figure(num) if hasattr(plt, "figure") else plt.gcf()
                    if id(fig) not in seen_figs:
                        figs.append(fig)
                        seen_figs.add(id(fig))
                for index, fig in enumerate(figs, start=1):
                    fig.set_size_inches(width, height)
                    path = _calepin_plot_path(fig_path, index)
                    saved_plot = False
                    try:
                        fig.savefig(path, dpi=dpi, bbox_inches="tight")
                        saved_plot = True
                    except Exception as save_err:
                        parts.append(f"{sentinel}_WARNING:Failed to save figure: {save_err}")
                    if saved_plot and os.path.exists(path) and os.path.getsize(path) > 0:
                        has_plot = True
                        parts.append(f"{sentinel}_PLOT:{path}")
            plt.close("all")
        except ImportError:
            pass
        except Exception as plot_err:
            parts.append(f"{sentinel}_WARNING:Failed to capture figure: {plot_err}")

    if err:
        parts.append(f"{sentinel}_ERROR:{err}")

    for ww in warns_list:
        parts.append(f"{sentinel}_WARNING:{ww}")

    result = ("\n" + sep + "\n").join(parts)
    print(result, flush=True)
    print(f"{sentinel}_DONE", flush=True)
"#;

pub struct PythonSession {
    proc: SubprocessSession,
}

impl PythonSession {
    pub fn init_with_program(
        program: &Path,
        cwd: Option<&Path>,
        timeout: Option<std::time::Duration>,
    ) -> Result<Self> {
        process::validate_python_interpreter(program, "start Python", Some(&tools::PYTHON))
            .context("Failed to start Python")?;
        let bootstrap = PYTHON_BOOTSTRAP;
        // No `-s` and no PYTHONNOUSERSITE: both hide the per-user site
        // directory, so a package installed with `pip install --user` (the
        // normal outcome outside a virtualenv) would be importable in the
        // user's own shell but not in their chunks. `-u` keeps the protocol
        // stream unbuffered; PYTHONDONTWRITEBYTECODE only avoids .pyc litter.
        let proc = SubprocessSession::spawn(
            program,
            &["-u", "-c", bootstrap],
            &[("PYTHONDONTWRITEBYTECODE", "1")],
            cwd,
            timeout,
            Some(&tools::PYTHON),
        )
        .context("Failed to start Python")?;
        Ok(PythonSession { proc })
    }

    /// True once the underlying subprocess is known dead (e.g. killed after a
    /// chunk timeout). The pool must respawn rather than reuse it.
    pub fn is_dead(&self) -> bool {
        self.proc.is_dead()
    }

    /// Capture Python code output using the sentinel protocol.
    pub fn capture(
        &mut self,
        code: &str,
        fig_path: &str,
        width: f64,
        height: f64,
        dpi: f64,
    ) -> Result<String> {
        let sentinel = make_sentinel();
        let payload = build_payload(
            serde_json::json!({
                "fig_path": fig_path,
                "dev": "",
                "width": width,
                "height": height,
                "dpi": dpi,
            }),
            code,
        )?;
        self.proc.execute(&sentinel, &payload)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    use crate::utils::testutil::command_available;

    fn session() -> PythonSession {
        PythonSession::init_with_program(Path::new("python3"), None, Some(Duration::from_secs(10)))
            .unwrap()
    }

    #[test]
    fn python_bootstrap_is_valid_python() {
        let bootstrap = PYTHON_BOOTSTRAP;
        let status = std::process::Command::new("python3")
            .args([
                "-c",
                &format!("compile({:?}, '<bootstrap>', 'exec')", bootstrap),
            ])
            .status();
        match status {
            Ok(s) => assert!(s.success(), "PYTHON_BOOTSTRAP has a Python syntax error"),
            Err(_) => eprintln!("python3 not found -- skipping bootstrap syntax check"),
        }
    }

    #[test]
    fn python_session_defines_dunder_name() {
        if !command_available("python3") {
            return;
        }

        let mut session = session();
        let raw = session
            .capture("print(__name__)", "", 6.0, 3.708, 150.0)
            .unwrap();

        assert!(raw.contains("_OUTPUT:__main__"), "{raw}");
    }

    #[test]
    fn python_session_captures_fd_level_stdout() {
        if !command_available("python3") {
            return;
        }

        let mut session = session();
        let raw = session
            .capture(
                "import subprocess\nsubprocess.run(['echo', 'hi'])",
                "",
                6.0,
                3.708,
                150.0,
            )
            .unwrap();

        assert!(raw.contains("_OUTPUT:hi"), "{raw}");
    }

    #[test]
    fn python_session_echoes_the_failing_statement_source_on_error() {
        if !command_available("python3") {
            return;
        }

        let mut session = session();
        let raw = session
            .capture("print(1)\nraise ValueError('boom')", "", 6.0, 3.708, 150.0)
            .unwrap();

        assert!(raw.contains("_ERROR:"), "{raw}");
        assert!(raw.contains("boom"), "{raw}");
        assert!(raw.contains("_SOURCE:"), "{raw}");
        assert!(raw.contains("raise ValueError('boom')"), "{raw}");
        // The bootstrap's own frame (compiled with filename "<string>") must
        // not leak into the traceback shown to the user.
        assert!(!raw.contains("<string>"), "{raw}");
    }

    #[test]
    fn python_session_closes_figures_left_open_in_a_table_chunk() {
        if !command_available("python3") {
            return;
        }

        let dir = tempfile::tempdir().unwrap();
        let fig_path = dir.path().join("fig.svg");
        let fig_path = fig_path.to_string_lossy().replace('\\', "/");
        let mut session = session();

        // A table chunk has no figure path; a stray plot must not survive
        // into the next chunk that does have one.
        let _ = session
            .capture(
                "import matplotlib.pyplot as plt\nplt.plot([1, 2, 3])",
                "",
                6.0,
                3.708,
                150.0,
            )
            .unwrap();

        let raw = session
            .capture("print('table chunk done')", &fig_path, 6.0, 3.708, 150.0)
            .unwrap();

        assert!(raw.contains("_OUTPUT:table chunk done"), "{raw}");
        assert!(!raw.contains("_PLOT:"), "{raw}");
        assert!(!std::path::Path::new(&fig_path).exists());
    }

    /// Writes a minimal `matplotlib` package and returns the directory to put
    /// on `sys.path`. It makes the import possible whether or not the real one
    /// is installed, and its `show()` always warns, which the real one does
    /// only where a display is available.
    fn write_stand_in_matplotlib(site: &Path) -> String {
        let package = site.join("matplotlib");
        std::fs::create_dir(&package).unwrap();
        std::fs::write(package.join("__init__.py"), "").unwrap();
        std::fs::write(package.join("figure.py"), "class Figure: pass\n").unwrap();
        std::fs::write(
            package.join("pyplot.py"),
            r#"import warnings
import matplotlib.figure

def show():
    warnings.warn("FigureCanvasAgg is non-interactive, and thus cannot be shown")

def get_fignums():
    return []

def close(which=None):
    pass
"#,
        )
        .unwrap();
        site.to_string_lossy().replace('\\', "/")
    }

    #[test]
    fn python_session_silences_show_in_the_chunk_that_loads_pyplot() {
        if !command_available("python3") {
            return;
        }

        for chunk in [
            "import matplotlib.pyplot as plt\nplt.show()\nprint('shown')",
            "def draw():\n    import matplotlib.pyplot as plt\n    plt.show()\ndraw()\nprint('shown')",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let site = write_stand_in_matplotlib(dir.path());
            let mut session = session();
            let setup = format!("import sys\nsys.path.insert(0, {site:?})");
            let _ = session.capture(&setup, "", 6.0, 3.708, 150.0).unwrap();

            let raw = session.capture(chunk, "", 6.0, 3.708, 150.0).unwrap();

            assert!(raw.contains("_OUTPUT:shown"), "{raw}");
            assert!(!raw.contains("_WARNING:"), "{raw}");
        }
    }

    #[test]
    fn python_session_keeps_a_show_callback_set_by_the_chunk() {
        if !command_available("python3") {
            return;
        }

        for chunk in [
            "import matplotlib.pyplot as plt\nplt.show = lambda: print('custom show')\nplt.show()",
            "if True:\n    import matplotlib.pyplot as plt\n    plt.show = lambda: print('custom show')\nplt.show()",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let site = write_stand_in_matplotlib(dir.path());
            let mut session = session();
            let setup = format!("import sys\nsys.path.insert(0, {site:?})");
            let _ = session.capture(&setup, "", 6.0, 3.708, 150.0).unwrap();

            // Once loading pyplot, once with it already loaded.
            for _ in 0..2 {
                let raw = session.capture(chunk, "", 6.0, 3.708, 150.0).unwrap();
                assert!(raw.contains("_OUTPUT:custom show"), "{raw}");
            }
        }
    }

    #[test]
    fn python_session_keeps_warnings_that_resemble_matplotlibs() {
        if !command_available("python3") {
            return;
        }

        let mut session = session();
        let raw = session
            .capture(
                "import warnings\nwarnings.warn('Non-interactive preview cannot be shown')",
                "",
                6.0,
                3.708,
                150.0,
            )
            .unwrap();

        assert!(
            raw.contains("_WARNING:Non-interactive preview cannot be shown"),
            "{raw}"
        );
    }

    #[test]
    fn python_session_does_not_import_matplotlib_on_its_own() {
        if !command_available("python3") {
            return;
        }

        let dir = tempfile::tempdir().unwrap();
        let site = write_stand_in_matplotlib(dir.path());
        let fig_path = dir.path().join("fig.svg");
        let fig_path = fig_path.to_string_lossy().replace('\\', "/");
        let mut session = session();

        // The trailing expression also goes through the check for a figure
        // returned as the chunk's value.
        let _ = session
            .capture(
                &format!("import sys\nsys.path.insert(0, {site:?})\n1 + 1"),
                &fig_path,
                6.0,
                3.708,
                150.0,
            )
            .unwrap();
        let raw = session
            .capture(
                "print('loaded:', 'matplotlib' in sys.modules)",
                &fig_path,
                6.0,
                3.708,
                150.0,
            )
            .unwrap();

        assert!(raw.contains("_OUTPUT:loaded: False"), "{raw}");
    }

    #[test]
    fn python_session_captures_stderr_as_warning() {
        if !command_available("python3") {
            return;
        }

        let mut session = session();
        let raw = session
            .capture(
                "import sys\nprint('stderr text', file=sys.stderr)",
                "",
                6.0,
                3.708,
                150.0,
            )
            .unwrap();

        assert!(raw.contains("_WARNING:stderr text"), "{raw}");
    }

    #[test]
    fn python_session_preserves_warnings_before_errors() {
        if !command_available("python3") {
            return;
        }

        let mut session = session();
        let raw = session
            .capture(
                "import warnings\nwarnings.warn('careful')\nraise ValueError('boom')",
                "",
                6.0,
                3.708,
                150.0,
            )
            .unwrap();

        assert!(raw.contains("_ERROR:"), "{raw}");
        assert!(raw.contains("ValueError: boom"), "{raw}");
        assert!(raw.contains("_WARNING:careful"), "{raw}");
    }

    #[test]
    fn python_session_removes_stale_figure_file() {
        if !command_available("python3") {
            return;
        }

        let dir = tempfile::tempdir().unwrap();
        let fig_path = dir.path().join("stale.svg");
        std::fs::write(&fig_path, "<svg>old</svg>").unwrap();
        let fig_path = fig_path.to_string_lossy().replace('\\', "/");

        let mut session = session();
        let raw = session
            .capture("print('fresh')", &fig_path, 6.0, 3.708, 150.0)
            .unwrap();

        assert!(raw.contains("_OUTPUT:fresh"), "{raw}");
        assert!(!raw.contains("_PLOT:"), "{raw}");
        assert!(!std::path::Path::new(&fig_path).exists());
    }

    #[test]
    fn python_session_suppresses_matplotlib_artist_repr() {
        if !command_available("python3") {
            return;
        }

        let dir = tempfile::tempdir().unwrap();
        let fig_path = dir.path().join("plot.svg");
        let fig_path = fig_path.to_string_lossy().replace('\\', "/");
        let mut session = session();
        let raw = session
            .capture(
                r#"import sys, types

matplotlib = types.ModuleType("matplotlib")
figure_mod = types.ModuleType("matplotlib.figure")
artist_mod = types.ModuleType("matplotlib.artist")
axes_mod = types.ModuleType("matplotlib.axes")
colorbar_mod = types.ModuleType("matplotlib.colorbar")
pyplot_mod = types.ModuleType("matplotlib.pyplot")

class Figure:
    def set_size_inches(self, width, height):
        self.size = (width, height)
    def savefig(self, path, dpi=None, bbox_inches=None):
        with open(path, "w") as handle:
            handle.write("<svg><path d='M0 0L1 1'/></svg>")

class Artist:
    pass

class Axes:
    pass

class Colorbar:
    pass

class Line2D(Artist):
    pass

Figure.__module__ = "matplotlib.figure"
Artist.__module__ = "matplotlib.artist"
Axes.__module__ = "matplotlib.axes"
Colorbar.__module__ = "matplotlib.colorbar"
Line2D.__module__ = "matplotlib.lines"

_fig = Figure()

def plot(values):
    return [Line2D()]

def colorbar():
    return Colorbar()

def get_fignums():
    return [1]

def gcf():
    return _fig

def close(target=None):
    pass

pyplot_mod.plot = plot
pyplot_mod.colorbar = colorbar
pyplot_mod.get_fignums = get_fignums
pyplot_mod.gcf = gcf
pyplot_mod.close = close
figure_mod.Figure = Figure
artist_mod.Artist = Artist
axes_mod.Axes = Axes
colorbar_mod.Colorbar = Colorbar
matplotlib.figure = figure_mod
matplotlib.artist = artist_mod
matplotlib.axes = axes_mod
matplotlib.colorbar = colorbar_mod
matplotlib.pyplot = pyplot_mod
sys.modules["matplotlib"] = matplotlib
sys.modules["matplotlib.figure"] = figure_mod
sys.modules["matplotlib.artist"] = artist_mod
sys.modules["matplotlib.axes"] = axes_mod
sys.modules["matplotlib.colorbar"] = colorbar_mod
sys.modules["matplotlib.pyplot"] = pyplot_mod

import matplotlib.pyplot as plt
plt.plot([1, 2, 3])
plt.colorbar()"#,
                &fig_path,
                6.0,
                3.708,
                150.0,
            )
            .unwrap();

        assert!(raw.contains("_PLOT:"), "{raw}");
        assert!(std::path::Path::new(&fig_path).exists());
        assert!(!raw.contains("_OUTPUT:"), "{raw}");
    }
}
