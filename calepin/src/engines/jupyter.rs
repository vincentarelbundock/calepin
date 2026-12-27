// Jupyter kernel bridge session via a persistent python3 subprocess.
//
// A single Python process manages one jupyter_client.KernelManager per
// named kernel (e.g. "octave", "ruby"). Code is sent via the sentinel
// protocol (see subprocess.rs and PROTOCOL.md); the bridge translates
// Jupyter message types to sentinel tags and writes them back.
//
// Timeout follows the same rule as every other engine: whatever duration
// SubprocessSession was given (unbounded by default) limits both the kernel's
// start and the wait for its messages -- there is no separate hard-coded
// fallback here. The bridge gives up earlier only when the kernel process is
// gone, or has replied without its last messages arriving. On a Rust-side chunk timeout, subprocess.rs sends SIGTERM before
// SIGKILL; the bridge installs a SIGTERM handler that shuts down every
// kernel it started, so a slow-starting kernel does not get orphaned.

use anyhow::{bail, Context, Result};
use std::path::Path;

use super::subprocess::SubprocessSession;
use super::{build_payload, make_sentinel};
use crate::utils::process;
use crate::utils::tools;

const JUPYTER_BRIDGE: &str = r#"
import sys, traceback, re, json, signal, subprocess, time
from queue import Empty

# Calepin writes and reads UTF-8. Python would use the code page on Windows.
sys.stdin.reconfigure(encoding="utf-8")
sys.stdout.reconfigure(encoding="utf-8", errors="backslashreplace")

try:
    from jupyter_client import KernelManager
    from jupyter_client.kernelspec import KernelSpecManager, NoSuchKernel
except ImportError:
    sys.stderr.write(
        "calepin: jupyter_client not found - "
        "install with: pip install jupyter_client\n"
    )
    sys.exit(1)

_managers = {}  # kernel_name -> (km, kc)
_resolved = {}  # requested name -> actual installed kernel name
_published_displays = {}  # kernel client -> display IDs in completed cells

def _shutdown_all():
    # Each step is independently guarded: a failure stopping channels must
    # not skip shutting down the kernel process itself, or vice versa.
    for km, kc in list(_managers.values()):
        try:
            kc.stop_channels()
        except Exception:
            pass
        try:
            km.shutdown_kernel(now=True)
        except Exception:
            pass
    _managers.clear()
    _published_displays.clear()

def _handle_sigterm(signum, frame):
    # Give a graceful Rust-side timeout (subprocess.rs sends SIGTERM before
    # SIGKILL) a chance to shut every kernel this bridge started down cleanly,
    # instead of leaving them orphaned when the process is killed outright.
    _shutdown_all()
    sys.exit(0)

signal.signal(signal.SIGTERM, _handle_sigterm)

def _version_sort_key(spec):
    """Order version-suffixed kernel names numerically, not lexicographically.

    Plain sorting puts "julia-1.9" above "julia-1.11" because it compares "9"
    against "1" as text. Comparing the runs of digits as integers picks the
    genuinely highest version.
    """
    return [int(part) for part in re.split(r"[^0-9]+", spec) if part]

def _resolve_kernel_name(name):
    """Return the best matching installed kernel name for `name`.

    Tries an exact match first. If that fails, looks for installed kernels
    whose name starts with `name` followed by a version separator, either a
    period or a hyphen (e.g. "julia" -> "julia-1.11", which is how IJulia
    registers itself, and "python3.12"). When multiple candidates exist the
    highest version wins.
    """
    if name in _resolved:
        return _resolved[name]
    ksm = KernelSpecManager()
    all_specs = list(ksm.get_all_specs().keys())
    if name in all_specs:
        _resolved[name] = name
        return name
    prefixes = (name + ".", name + "-")
    candidates = [k for k in all_specs if k.startswith(prefixes)]
    if candidates:
        best = sorted(candidates, key=_version_sort_key)[-1]
        _resolved[name] = best
        return best
    # No match found; let KernelManager raise NoSuchKernel with the original name
    _resolved[name] = name
    return name

def _kernel_stdout():
    """Where a launched kernel's process stdout goes: never this bridge's own.

    The bridge's stderr when it is backed by a real file descriptor (the
    terminal, normally); `sys.stderr` can be None or a descriptor-less object
    when Calepin runs without a usable stderr, and then the output is dropped.
    """
    try:
        sys.stderr.flush()
        return sys.stderr.fileno()
    except Exception:
        return subprocess.DEVNULL

def _get_kernel(kernel_name, timeout, retry=True):
    actual = _resolve_kernel_name(kernel_name)
    if actual not in _managers:
        km = KernelManager(kernel_name=actual)
        # The kernel would otherwise inherit this bridge's stdout, which is
        # the sentinel channel back to Calepin. Anything a kernel writes to
        # its process stdout rather than over iopub (IJulia prints "Starting
        # kernel event loops." that way) then lands in whichever chunk is
        # running as untagged output. Send it to the terminal instead, as
        # Jupyter does with kernel process output: chunk output is what the
        # kernel reports over iopub (ipykernel and IJulia forward subprocess
        # and C-level writes there too), and a separate process's raw stdout
        # has no defined order relative to the bridge's replies, so it cannot
        # be attributed to a chunk reliably.
        km.start_kernel(stdout=_kernel_stdout())
        kc = km.client()
        kc.start_channels()
        # Store before wait_for_ready: if it raises (e.g. a slow-starting
        # kernel exceeding the timeout), the kernel is already running and
        # must still be reachable for cleanup instead of leaking silently.
        _managers[actual] = (km, kc)
        try:
            kc.wait_for_ready(timeout=timeout)
        except Exception:
            died = not km.is_alive()
            del _managers[actual]
            try:
                kc.stop_channels()
            except Exception:
                pass
            try:
                km.shutdown_kernel(now=True)
            except Exception:
                pass
            if died and retry:
                # Jupyter picks free ports before the kernel opens them, so
                # another program can take one in between.
                return _get_kernel(kernel_name, timeout, retry=False)
            raise
    return _managers[actual]

class _Lost(Exception):
    """The results of a chunk are unknown or incomplete.

    Unlike an error in the code, `error: true` does not allow it.
    """

def _replied(kc, msg_id):
    """Whether the kernel has answered this request on the shell channel."""
    try:
        while True:
            if kc.get_shell_msg(timeout=0)["parent_header"].get("msg_id") == msg_id:
                return True
    except Empty:
        return False

def _execute(km, kc, code, sentinel, timeout):
    sep = sentinel + "_SEP"
    parts = [sentinel + "_SOURCE:" + code]
    published = _published_displays.setdefault(kc, set())
    displays = {}
    pending_clear = False
    msg_id = kc.execute(code, store_history=True)
    replied = False
    last_message = time.monotonic()

    # A chunk may run silently for as long as it likes. Only stop waiting when
    # the kernel can no longer send the message that ends the chunk.
    while True:
        try:
            msg = kc.get_iopub_msg(timeout=5 if replied else 1)
        except Empty:
            if replied:
                raise _Lost("the Jupyter kernel finished, but some of its output was lost")
            replied = _replied(kc, msg_id)
            if not replied and not km.is_alive():
                raise _Lost("the Jupyter kernel stopped before the chunk finished")
            if timeout is not None and time.monotonic() - last_message > timeout:
                raise _Lost(f"kernel timeout: no message for {timeout:g} seconds")
            continue
        last_message = time.monotonic()

        if msg["parent_header"].get("msg_id") != msg_id:
            continue

        mtype = msg["msg_type"]
        content = msg.get("content", {})

        if mtype == "clear_output":
            pending_clear = content.get("wait", False)
            if not pending_clear:
                del parts[1:]
                displays.clear()
            continue

        # A deferred clear only fires when a new output is appended.
        # Status messages and in-place display updates don't append one.
        if pending_clear and mtype in ("stream", "display_data", "execute_result", "error"):
            del parts[1:]
            displays.clear()
            pending_clear = False

        if mtype == "stream":
            text = content.get("text", "")
            if text:
                tag = "OUTPUT" if content["name"] == "stdout" else "WARNING"
                parts.append(f"{sentinel}_{tag}:{text}")

        elif mtype in ("execute_result", "display_data", "update_display_data"):
            # Kernels may send null for any of these fields.
            data = content.get("data") or {}
            metadata = content.get("metadata") or {}
            display_id = (content.get("transient") or {}).get("display_id")
            if mtype == "update_display_data" and display_id in published - displays.keys():
                # Earlier cells are already owned by Rust. Never silently
                # publish an obsolete value.
                raise _Lost("Jupyter display updates across chunks are unsupported. "
                            "Create and update the display in the same chunk.")
            for index in displays.get(display_id, ()):
                parts[index]["data"] = data
                parts[index]["metadata"] = metadata
            if mtype == "update_display_data":
                continue
            if display_id:
                displays.setdefault(display_id, []).append(len(parts))
            parts.append(dict(output_type=mtype, data=data, metadata=metadata,
                              execution_count=content.get("execution_count")))

        elif mtype == "error":
            trace = content.get("traceback") or []
            if not trace and not content.get("ename"):
                # Shell kernels report the exit status of the last command
                # this way. `grep` finding nothing is not a failed chunk.
                continue
            parts.append(dict(output_type="error", ename=str(content.get("ename") or "Error"),
                              evalue=str(content.get("evalue") or ""),
                              traceback=[trace] if isinstance(trace, str) else [str(line) for line in trace]))

        elif mtype == "status" and content.get("execution_state") == "idle":
            break

    published.update(displays)
    return ("\n" + sep + "\n").join(
        # ASCII only: a pipe on Windows may not accept anything else.
        f"{sentinel}_RICH:" + json.dumps(part)
        if isinstance(part, dict) else part for part in parts
    )

def _main():
    while True:
        header = sys.stdin.readline()
        if not header:
            break
        _h = header.strip()
        sentinel = _h[:-len("_BEGIN")] if _h.endswith("_BEGIN") else _h
        end_marker = sentinel + "_END"

        lines = []
        while True:
            line = sys.stdin.readline()
            if not line or line.strip() == end_marker:
                break
            lines.append(line)

        if not lines:
            print(sentinel + "_DONE", flush=True)
            continue

        meta_line = lines[0].strip()
        code = "".join(lines[1:])

        # META:{"kernel":"python3","timeout":30}
        # JSON avoids corrupting paths that contain ';' or '='.
        meta = {}
        if meta_line.startswith("META:"):
            meta = json.loads(meta_line[5:])

        command = meta.get("command", "execute")
        if command == "ping":
            print(sentinel + "_DONE", flush=True)
            continue
        if command == "shutdown":
            print(sentinel + "_DONE", flush=True)
            break

        kernel_name = meta.get("kernel", "python3")
        # Same timeout rule as every other engine: unbounded (None -> block
        # indefinitely) unless the caller configured one. No engine-specific
        # fallback here.
        timeout = meta.get("timeout")
        if timeout is not None:
            timeout = float(timeout)

        try:
            km, kc = _get_kernel(kernel_name, timeout)
            result = _execute(km, kc, code, sentinel, timeout)
        except NoSuchKernel:
            sep = sentinel + "_SEP"
            result = (sentinel + "_SOURCE:" + code + "\n" + sep + "\n"
                      + sentinel + "_UNAVAILABLE:"
                      + f"Jupyter kernel `{kernel_name}` is not installed")
        except _Lost as lost:
            result = sentinel + "_LOST:" + str(lost)
        except Exception:
            result = sentinel + "_LOST:" + traceback.format_exc()

        print(result, flush=True)
        print(sentinel + "_DONE", flush=True)
# The loop lives in a function so its kernel manager and client locals are
# released when it returns. As module globals they would survive until
# interpreter teardown, where jupyter_client's KernelClient.__del__ runs after
# its dependencies are gone and prints a spurious traceback.
try:
    _main()
finally:
    # Guaranteed even if the loop above exits through an unexpected path, not
    # just the normal "shutdown" command or stdin EOF.
    _shutdown_all()
"#;

pub struct JupyterBridgeSession {
    proc: SubprocessSession,
}

pub struct JupyterCapture<'a> {
    pub kernel: &'a str,
    pub code: &'a str,
}

impl JupyterBridgeSession {
    pub fn init_with_program(
        program: &Path,
        cwd: Option<&Path>,
        timeout: Option<std::time::Duration>,
    ) -> Result<Self> {
        process::validate_python_interpreter(program, "start Jupyter bridge", Some(&tools::PYTHON))
            .context("failed to start Jupyter bridge")?;
        // No `-s` and no PYTHONNOUSERSITE. The install docs tell users to run
        // `pip install jupyter_client`, which outside a virtualenv lands in
        // the per-user site directory; suppressing that directory made the
        // bridge fail to import the very package it just asked for.
        let env: Vec<(&str, &str)> = vec![("PYTHONDONTWRITEBYTECODE", "1")];
        let bootstrap = JUPYTER_BRIDGE;
        let mut proc = SubprocessSession::spawn(
            program,
            &["-u", "-c", bootstrap],
            &env,
            cwd,
            timeout,
            Some(&tools::JUPYTER_CLIENT),
        )
        .context("failed to start Jupyter bridge")?;
        let sentinel = make_sentinel();
        proc.execute(
            &sentinel,
            &build_payload(
                serde_json::json!({
                    "command": "ping",
                }),
                "",
            )?,
        )
        .context(
            "jupyter_client Python package not found: install with pip install jupyter_client",
        )?;
        Ok(Self { proc })
    }

    /// True once the underlying subprocess is known dead (e.g. killed after a
    /// chunk timeout). The pool must respawn rather than reuse it: a fresh
    /// bridge process means every kernel it manages is respawned too.
    pub fn is_dead(&self) -> bool {
        self.proc.is_dead()
    }

    pub fn capture(&mut self, request: JupyterCapture<'_>) -> Result<String> {
        let sentinel = make_sentinel();
        // Same timeout as every other engine: unbounded (JSON null, which
        // the bridge treats as "block indefinitely") unless the caller
        // configured one. No Jupyter-specific fallback.
        let timeout_secs = self.proc.timeout().map(|d| d.as_secs_f64());
        let payload = build_payload(
            serde_json::json!({
                "kernel": request.kernel,
                "timeout": timeout_secs,
            }),
            request.code,
        )?;
        let captured = self.proc.execute(&sentinel, &payload)?;
        if let Some(reason) = captured.strip_prefix(&format!("{sentinel}\n{sentinel}_LOST:")) {
            bail!("{}", reason.trim_end());
        }
        Ok(captured)
    }

    fn shutdown(&mut self) -> Result<()> {
        let sentinel = make_sentinel();
        self.proc
            .execute(
                &sentinel,
                &build_payload(
                    serde_json::json!({
                        "command": "shutdown",
                    }),
                    "",
                )?,
            )
            .map(|_| ())
    }
}

impl Drop for JupyterBridgeSession {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use std::time::Duration;

    #[test]
    fn jupyter_bridge_bootstrap_is_valid_python() {
        let bootstrap = JUPYTER_BRIDGE;
        let status = Command::new("python3")
            .args([
                "-c",
                &format!("compile({:?}, '<bootstrap>', 'exec')", bootstrap),
            ])
            .status();
        match status {
            Ok(s) => assert!(s.success(), "JUPYTER_BRIDGE has a Python syntax error"),
            Err(_) => eprintln!("python3 not found, skipping bootstrap syntax check"),
        }
    }

    /// Runs the real bootstrap's `_resolve_kernel_name` against a stubbed
    /// kernel list, so the matching rules can be checked without installing
    /// IJulia (or any other kernel) on the machine running the tests.
    fn resolve_kernel_name_with_specs(requested: &str, installed: &[&str]) -> Option<String> {
        if !crate::utils::testtools::command_available("python3") {
            return None;
        }
        let specs: Vec<String> = installed.iter().map(|name| format!("{name:?}")).collect();
        let harness = format!(
            "import sys, types\n\
             fake = types.ModuleType('jupyter_client')\n\
             ks = types.ModuleType('jupyter_client.kernelspec')\n\
             class KernelSpecManager:\n\
             \x20   def get_all_specs(self):\n\
             \x20       return {{name: {{}} for name in [{}]}}\n\
             ks.KernelSpecManager = KernelSpecManager\n\
             ks.NoSuchKernel = type('NoSuchKernel', (Exception,), {{}})\n\
             fake.KernelManager = object\n\
             fake.kernelspec = ks\n\
             sys.modules['jupyter_client'] = fake\n\
             sys.modules['jupyter_client.kernelspec'] = ks\n\
             ns = {{'__name__': 'bridge'}}\n\
             exec(compile(BOOTSTRAP, '<bootstrap>', 'exec'), ns)\n\
             print(ns['_resolve_kernel_name']({requested:?}))\n",
            specs.join(", ")
        );
        let program = format!("BOOTSTRAP = {:?}\n{harness}", JUPYTER_BRIDGE);
        let output = Command::new("python3")
            .args(["-c", &program])
            .output()
            .ok()?;
        assert!(
            output.status.success(),
            "resolver harness failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
    }

    #[test]
    fn julia_resolves_to_a_hyphenated_ijulia_kernel() {
        // IJulia registers itself as `julia-1.11`, so a bare `julia` fence has
        // to match across the hyphen or it never finds an installed kernel.
        let Some(resolved) = resolve_kernel_name_with_specs("julia", &["python3", "julia-1.11"])
        else {
            return;
        };
        assert_eq!(resolved, "julia-1.11");
    }

    #[test]
    fn a_version_suffixed_kernel_picks_the_highest_version() {
        let Some(resolved) =
            resolve_kernel_name_with_specs("julia", &["julia-1.9", "julia-1.11", "julia-1.10"])
        else {
            return;
        };
        // Lexicographic ordering would pick 1.9 here.
        assert_eq!(resolved, "julia-1.11");
    }

    #[test]
    fn an_exact_kernel_name_still_wins_over_a_version_suffixed_one() {
        let Some(resolved) = resolve_kernel_name_with_specs("python3", &["python3", "python3.12"])
        else {
            return;
        };
        assert_eq!(resolved, "python3");
    }

    #[test]
    fn an_unknown_kernel_resolves_to_itself_so_the_caller_reports_it() {
        let Some(resolved) = resolve_kernel_name_with_specs("nosuch", &["python3"]) else {
            return;
        };
        assert_eq!(resolved, "nosuch");
    }

    fn has_python_jupyter_kernel() -> bool {
        Command::new("python3")
            .args([
                "-c",
                "import jupyter_client; from jupyter_client.kernelspec import KernelSpecManager; KernelSpecManager().get_kernel_spec('python3')",
            ])
            .output()
            .map(|output| output.status.success())
            .unwrap_or(false)
    }

    #[test]
    fn jupyter_bridge_captures_final_display_state() {
        if !has_python_jupyter_kernel() {
            return;
        }
        let mut session = JupyterBridgeSession::init_with_program(
            Path::new("python3"),
            None,
            Some(Duration::from_secs(30)),
        )
        .unwrap();
        let mut capture = |code| {
            session.capture(JupyterCapture {
                kernel: "python3",
                code,
            })
        };
        let raw = capture(
            r#"from IPython.display import clear_output, display
display("removed")
clear_output(wait=True)
h = display("obsolete", display_id=True)
h.display("also obsolete")
h.update("current")
clear_output(wait=True)"#,
        )
        .unwrap();
        // The source still contains the old strings, only inspect rich outputs.
        let outputs: Vec<_> = raw.lines().filter(|line| line.contains("_RICH:")).collect();
        assert_eq!(outputs.len(), 2, "{raw}");
        assert!(outputs.iter().all(|line| line.contains("current")), "{raw}");

        let cleared = capture("display('removed')\nclear_output()").unwrap();
        assert!(!cleared.contains("_RICH:"), "{cleared}");

        // Reusing an identifier starts a new display. It is not an update.
        let reused = capture("h = display('again', display_id=h.display_id)").unwrap();
        assert!(reused.contains("again"), "{reused}");
        capture("1").unwrap();
        let error = capture("h.update('later')").unwrap_err();
        assert!(error.to_string().contains("display updates across chunks"));
    }

    #[test]
    fn jupyter_bridge_keeps_the_entire_image_bundle() {
        if !has_python_jupyter_kernel() {
            return;
        }

        let mut session = JupyterBridgeSession::init_with_program(
            Path::new("python3"),
            None,
            Some(Duration::from_secs(10)),
        )
        .unwrap();

        let raw = session
            .capture(JupyterCapture {
                kernel: "python3",
                code: r#"from IPython.display import display
display({
    "image/svg+xml": "<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'><circle cx='5' cy='5' r='4'/></svg>",
    "text/plain": "fallback text",
}, raw=True)"#,
            })
            .unwrap();

        assert!(raw.contains("_RICH:"), "{raw}");
        assert!(
            raw.contains("fallback text") && raw.contains("image/svg+xml"),
            "{raw}"
        );
    }

    #[test]
    fn jupyter_bridge_keeps_a_result_matching_earlier_printed_text() {
        if !has_python_jupyter_kernel() {
            return;
        }

        let mut session = JupyterBridgeSession::init_with_program(
            Path::new("python3"),
            None,
            Some(Duration::from_secs(30)),
        )
        .unwrap();

        // Two separate outputs that happen to render the same text: stdout
        // from the print, then the chunk's own result. Both have to survive.
        let raw = session
            .capture(JupyterCapture {
                kernel: "python3",
                code: "print(5)\n5",
            })
            .unwrap();

        assert_eq!(raw.matches("_OUTPUT:5").count(), 1, "{raw}");
        assert!(
            raw.contains("_RICH:") && raw.contains("execute_result"),
            "{raw}"
        );
    }

    #[test]
    fn jupyter_bridge_captures_multiple_image_bundles() {
        if !has_python_jupyter_kernel() {
            return;
        }

        let mut session = JupyterBridgeSession::init_with_program(
            Path::new("python3"),
            None,
            Some(Duration::from_secs(10)),
        )
        .unwrap();

        let raw = session
            .capture(JupyterCapture {
                kernel: "python3",
                code: r#"from IPython.display import display
display({"image/svg+xml": "<svg xmlns='http://www.w3.org/2000/svg'><path d='M0 0L1 1'/></svg>"}, raw=True)
display({"image/svg+xml": "<svg xmlns='http://www.w3.org/2000/svg'><path d='M1 0L0 1'/></svg>"}, raw=True)"#,
            })
            .unwrap();

        assert_eq!(raw.matches("_RICH:").count(), 2, "{raw}");
    }
}
