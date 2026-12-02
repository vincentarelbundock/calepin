use anyhow::Result;
use std::borrow::Cow;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::{path_arg, run_checked_tool, run_tool, tool_error, DiagramRun};
use crate::engines::EngineResult;
use crate::utils::process;
use crate::utils::tools::{self, Tool};

pub(super) fn prepare_source(code: &str) -> Cow<'_, str> {
    if code.contains("\\documentclass") || code.contains("\\begin{document}") {
        return Cow::Borrowed(code);
    }

    if let Some(body_start) = code.find("\\begin{tikzpicture}") {
        let (preamble, body) = code.split_at(body_start);
        return Cow::Owned(format!(
            "\\documentclass{{standalone}}\n\\usepackage{{tikz}}\n\\usepackage{{amsmath}}\n{}\n\\begin{{document}}\n{}\n\\end{{document}}\n",
            preamble.trim_end(),
            body.trim_start()
        ));
    }

    let mut preamble = Vec::new();
    let mut body = Vec::new();
    for line in code.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("\\usetikzlibrary")
            || trimmed.starts_with("\\tikzset")
            || trimmed.starts_with("\\usepackage")
            || trimmed.starts_with("\\tikzstyle")
        {
            preamble.push(line);
        } else {
            body.push(line);
        }
    }

    Cow::Owned(format!(
        "\\documentclass{{standalone}}\n\\usepackage{{tikz}}\n\\usepackage{{amsmath}}\n{}\n\\begin{{document}}\n{}\n\\end{{document}}\n",
        preamble.join("\n"),
        body.join("\n")
    ))
}

pub(super) fn render(run: &DiagramRun<'_>, results: &mut Vec<EngineResult>) -> Result<bool> {
    let (tool, program, args) = tex_command(run);
    if !run_checked_tool(tool, &program, &args, results)? {
        return Ok(false);
    }

    let pdf_path = run.work_dir.join("input.pdf");
    let Some(output) = run_tool(
        &tools::DVISVGM,
        &run.executables.dvisvgm,
        &dvisvgm_args(&pdf_path, run.fig_path),
        results,
    )?
    else {
        return Ok(false);
    };
    if output.status.success() {
        return Ok(true);
    }

    let Some(fallback) = run_tool(
        &tools::PDF2SVG,
        &run.executables.pdf2svg,
        &pdf2svg_args(&pdf_path, run.fig_path),
        results,
    )?
    else {
        return Ok(false);
    };
    if fallback.status.success() {
        return Ok(true);
    }

    results.push(tool_error(&run.executables.dvisvgm, output.stderr));
    results.push(tool_error(&run.executables.pdf2svg, fallback.stderr));
    Ok(false)
}

/// Picks the TeX engine that turns the TikZ source into `input.pdf`. Tectonic
/// is preferred; when it is not installed, a `pdflatex` on `PATH` (as shipped
/// by TeX Live and MacTeX) is used instead. Tectonic downloads its TeX files
/// on demand from a server that can rate-limit, while `pdflatex` reads a local
/// distribution. With neither available, Tectonic is reported as missing.
fn tex_command(run: &DiagramRun<'_>) -> (&'static Tool, PathBuf, Vec<OsString>) {
    let tectonic = &run.executables.tectonic;
    let pdflatex = Path::new(tools::PDFLATEX.cmd);
    let tectonic_missing =
        process::validate_executable(tectonic, "render TikZ", Some(&tools::TECTONIC)).is_err();
    if tectonic_missing
        && process::validate_executable(pdflatex, "render TikZ", Some(&tools::PDFLATEX)).is_ok()
    {
        return (&tools::PDFLATEX, pdflatex.to_path_buf(), pdflatex_args(run));
    }
    (&tools::TECTONIC, tectonic.clone(), tectonic_args(run))
}

fn pdflatex_args(run: &DiagramRun<'_>) -> Vec<OsString> {
    let mut output_directory = OsString::from("-output-directory=");
    output_directory.push(path_arg(run.work_dir));
    vec![
        "-interaction=nonstopmode".into(),
        "-halt-on-error".into(),
        output_directory,
        path_arg(run.input_path),
    ]
}

fn tectonic_args(run: &DiagramRun<'_>) -> Vec<OsString> {
    vec![
        "--outdir".into(),
        path_arg(run.work_dir),
        path_arg(run.input_path),
    ]
}

fn dvisvgm_args(pdf_path: &Path, fig_path: &Path) -> Vec<OsString> {
    vec![
        "--pdf".into(),
        "-o".into(),
        path_arg(fig_path),
        path_arg(pdf_path),
    ]
}

fn pdf2svg_args(pdf_path: &Path, fig_path: &Path) -> Vec<OsString> {
    vec![path_arg(pdf_path), path_arg(fig_path)]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use {
        super::super::execute_diagram,
        super::super::test_support::{
            assert_successful_plot, env_lock, write_executable, EnvVarGuard,
        },
        crate::config::ExecutablePaths,
        crate::typst::model::EngineName,
    };

    // Drives stub `dvisvgm`/`pdf2svg` binaries written as `#!/bin/sh` scripts,
    // which Windows cannot execute. The source-shaping tests below are pure
    // string work and run everywhere.
    #[cfg(unix)]
    #[test]
    fn falls_back_to_pdf2svg_when_dvisvgm_cannot_read_pdf() {
        let _guard = env_lock();
        let temp_dir = tempfile::tempdir().unwrap();
        let bin_dir = temp_dir.path().join("bin");
        std::fs::create_dir(&bin_dir).unwrap();

        write_executable(
            &bin_dir.join("tectonic"),
            r#"#!/bin/sh
outdir=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --outdir) shift; outdir="$1" ;;
  esac
  shift
done
printf "fake pdf" > "$outdir/input.pdf"
"#,
        );
        write_executable(
            &bin_dir.join("dvisvgm"),
            r#"#!/bin/sh
echo "ERROR: can't retrieve number of pages from file $4" >&2
exit 1
"#,
        );
        write_executable(
            &bin_dir.join("pdf2svg"),
            r#"#!/bin/sh
printf "<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>" > "$2"
"#,
        );
        let _path = EnvVarGuard::prepend_path(bin_dir);

        let fig_path = temp_dir.path().join("figure.svg");
        let source = vec!["\\begin{tikzpicture}".to_string()];
        let results = execute_diagram(
            "\\begin{tikzpicture}\n\\end{tikzpicture}",
            EngineName::from_name("tikz"),
            &fig_path,
            &source,
            &ExecutablePaths::defaults(),
        )
        .unwrap();

        assert_successful_plot(&results, &fig_path);
    }

    #[cfg(unix)]
    #[test]
    fn uses_pdflatex_when_tectonic_is_not_installed() {
        let _guard = env_lock();
        let temp_dir = tempfile::tempdir().unwrap();
        let bin_dir = temp_dir.path().join("bin");
        std::fs::create_dir(&bin_dir).unwrap();

        write_executable(
            &bin_dir.join("pdflatex"),
            r#"#!/bin/sh
outdir=""
for arg in "$@"; do
  case "$arg" in
    -output-directory=*) outdir="${arg#-output-directory=}" ;;
  esac
done
printf "fake pdf" > "$outdir/input.pdf"
"#,
        );
        write_executable(
            &bin_dir.join("dvisvgm"),
            r#"#!/bin/sh
printf "<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>" > "$3"
"#,
        );
        let _path = EnvVarGuard::prepend_path(bin_dir);

        let executables = ExecutablePaths {
            tectonic: temp_dir.path().join("missing/tectonic"),
            ..ExecutablePaths::defaults()
        };
        let fig_path = temp_dir.path().join("figure.svg");
        let source = vec!["\\begin{tikzpicture}".to_string()];
        let results = execute_diagram(
            "\\begin{tikzpicture}\n\\end{tikzpicture}",
            EngineName::from_name("tikz"),
            &fig_path,
            &source,
            &executables,
        )
        .unwrap();

        assert_successful_plot(&results, &fig_path);
    }

    #[test]
    fn wraps_body_in_standalone_document() {
        let document = prepare_source("\\usetikzlibrary{arrows.meta}\n\\begin{tikzpicture}\n\\draw (0,0) -- (1,1);\n\\end{tikzpicture}");
        assert!(document.contains("\\documentclass{standalone}"));
        assert!(document.contains("\\usetikzlibrary{arrows.meta}"));
        assert!(document.contains("\\begin{document}"));
        assert!(document.contains("\\begin{tikzpicture}"));
    }

    #[test]
    fn keeps_multiline_setup_before_document_body() {
        let document = prepare_source(
            "\\tikzset{\n  >=stealth',\n  punkt/.style={rectangle, draw=black}\n}\n\\begin{tikzpicture}\n\\draw (0,0) -- (1,1);\n\\end{tikzpicture}",
        );
        let (preamble, body) = document
            .split_once("\\begin{document}")
            .expect("wrapped document should have a document body");

        assert!(preamble.contains("punkt/.style={rectangle, draw=black}"));
        assert!(body.contains("\\begin{tikzpicture}"));
        assert!(!body.contains("punkt/.style={rectangle, draw=black}"));
    }

    #[test]
    fn leaves_complete_document_unchanged() {
        let source = "\\documentclass{standalone}\n\\begin{document}\nX\n\\end{document}";
        assert_eq!(prepare_source(source), source);
    }
}
