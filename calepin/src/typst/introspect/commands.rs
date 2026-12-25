use anyhow::{Context, Result};
use std::ffi::OsString;
use std::path::Path;
use std::process::Output;

use super::root_relative;
use crate::typst::model::LayoutPaths;
use crate::typst::run::{run_typst_output, CalepinTarget, TypstInput};

/// What a query shares with the render, besides Calepin's own inputs.
pub(super) struct Environment<'a> {
    /// Arguments of the user.
    pub(super) forwarded: &'a [String],
    pub(super) fonts: bool,
}

/// Evaluates `expression` in a document. Scanning the system fonts takes longer
/// than the rest of a query, so a query that does not depend on `fonts` leaves
/// them out, unless it fails without them.
pub(super) fn typst_eval(
    typst: &Path,
    layout: &LayoutPaths,
    input: &Path,
    expression: &str,
    target: CalepinTarget,
    inputs: &[TypstInput],
    Environment { forwarded, fonts }: Environment,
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
    args.extend(forwarded.iter().map(OsString::from));
    let run = |args: &[OsString]| {
        run_typst_output(typst, "run typst eval", args, &layout.root, |stderr| {
            format!("typst eval failed:\n{stderr}")
        })
    };
    const NO_SYSTEM_FONTS: &str = "--ignore-system-fonts";
    if !fonts && !forwarded.iter().any(|arg| arg == NO_SYSTEM_FONTS) {
        let mut args = args.clone();
        args.push(NO_SYSTEM_FONTS.into());
        if let Ok(output) = run(&args) {
            return stdout_text(output);
        }
    }
    stdout_text(run(&args)?)
}

fn stdout_text(output: Output) -> Result<String> {
    String::from_utf8(output.stdout).context("typst eval output was not UTF-8")
}
