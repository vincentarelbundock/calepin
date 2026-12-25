use anyhow::{Context, Result};
use std::ffi::OsString;
use std::path::Path;
use std::process::Output;

use super::root_relative;
use crate::typst::model::LayoutPaths;
use crate::typst::run::{run_typst_output, CalepinTarget, TypstInput};
use crate::utils::typst_source::FontEffect;

/// Evaluates `expression` in a document. Scanning the system fonts takes longer
/// than the rest of a query, so a query that does not depend on them leaves them
/// out. The document is read again with every font if a package might measure
/// one that was not found, and if the query failed for any reason.
pub(super) fn typst_eval(
    typst: &Path,
    layout: &LayoutPaths,
    input: &Path,
    expression: &str,
    target: CalepinTarget,
    inputs: &[TypstInput],
    fonts: FontEffect,
) -> Result<String> {
    let input = root_relative(input, &layout.root);
    let mut args: Vec<OsString> = vec![
        "eval".into(),
        expression.into(),
        "--in".into(),
        input.as_os_str().into(),
        "--root".into(),
        layout.root.as_os_str().into(),
        "--target".into(),
        target.as_str().into(),
        "--format".into(),
        "json".into(),
        // Documents may use Typst's HTML module even during metadata
        // introspection; enable the feature just as the final HTML compile does.
        "--features=html".into(),
    ];
    for input in inputs {
        input.push_to(&mut args);
    }
    let run = |args: &[OsString]| {
        run_typst_output(typst, "run typst eval", args, &layout.root, |stderr| {
            format!("typst eval failed:\n{stderr}")
        })
    };
    if fonts != FontEffect::Measured {
        let mut args = args.clone();
        args.push("--ignore-system-fonts".into());
        if let Ok(output) = run(&args) {
            let stderr = String::from_utf8_lossy(&output.stderr);
            if fonts == FontEffect::None || !stderr.contains("unknown font family") {
                return stdout_text(output);
            }
        }
    }
    stdout_text(run(&args)?)
}

fn stdout_text(output: Output) -> Result<String> {
    String::from_utf8(output.stdout).context("typst eval output was not UTF-8")
}
