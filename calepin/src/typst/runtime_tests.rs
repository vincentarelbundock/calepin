use std::process::Command;

use super::*;
use crate::utils::testutil::{command_available, env_lock, tempdir_in_manifest};

macro_rules! skip_if_no_typst {
    () => {
        let _env_lock = env_lock();
        if !command_available("typst") {
            return;
        }
    };
}

fn typst_query(root: &Path, input: &Path, selector: &str) -> String {
    typst_query_with_inputs(root, input, selector, &["calepin-mode=query"])
}

fn typst_query_with_inputs(root: &Path, input: &Path, selector: &str, inputs: &[&str]) -> String {
    let mut command = Command::new("typst");
    command
        .arg("query")
        .arg(input)
        .arg(selector)
        .arg("--root")
        .arg(root);
    for input in inputs {
        command.arg("--input").arg(input);
    }
    let output = command.arg("--pretty").output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn typst_compile_command(root: &Path, input: &Path, output: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("typst");
    command
        .arg("compile")
        .arg(input)
        .arg(output)
        .arg("--root")
        .arg(root);
    for arg in args {
        command.arg(arg);
    }
    // A fixture that hands Typst Calepin's results stands in for Calepin's own
    // render pass, and Calepin always says so with `calepin-mode`. Without it
    // the runtime takes the run for a plain Typst preview, which checks stored
    // results against the chunk's current source (#136).
    let emulates_calepin = args.iter().any(|arg| arg.starts_with("calepin-results="));
    let names_mode = args.iter().any(|arg| arg.starts_with("calepin-mode="));
    if emulates_calepin && !names_mode {
        command.args(["--input", "calepin-mode=render"]);
    }
    command
}

fn typst_compile(root: &Path, input: &Path, output: &Path, args: &[&str]) {
    let output = typst_compile_command(root, input, output, args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn pdf_text(path: &Path) -> String {
    let text = Command::new("pdftotext")
        .arg(path)
        .arg("-")
        .output()
        .unwrap();
    assert!(text.status.success());
    String::from_utf8(text.stdout).unwrap()
}

#[test]
fn write_runtime_writes_calepin_typ() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_runtime(dir.path()).unwrap();
    assert_eq!(path, dir.path().join(".calepin").join("calepin.typ"));
    assert!(path.is_file());
    assert!(dir
        .path()
        .join(".calepin/runtime/00_syntax-theme.typ")
        .is_file());
    assert!(dir
        .path()
        .join(".calepin/runtime/elements/mod.typ")
        .is_file());
    assert!(dir
        .path()
        .join(".calepin/runtime/core/results.typ")
        .is_file());
    assert!(dir.path().join(".calepin/runtime/core/pages.typ").is_file());
    assert!(dir
        .path()
        .join(".calepin/runtime/notebook/code.typ")
        .is_file());
    assert!(dir
        .path()
        .join(".calepin/runtime/notebook/defaults.typ")
        .is_file());
}

#[test]
fn typst_compile_preserves_runtime_module_compatibility_facades() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r#"#import ".calepin/runtime/core/state.typ": _base-options, _call-defaults, pages
#import ".calepin/runtime/notebook/render.typ": _html-themed-raw-block

#assert(type(_base-options) == dictionary)
#assert(type(_call-defaults) == dictionary)
#assert(type(pages) == function)
#assert(type(_html-themed-raw-block) == function)
"#,
    )
    .unwrap();

    typst_compile(dir.path(), &input, &output, &[]);
    assert!(output.is_file());
}

#[test]
fn typst_compile_html_resolves_site_root_assets_relative_to_nested_page() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.html");
    std::fs::write(
        &input,
        r#"#import ".calepin/calepin.typ"

#calepin.elements.lightbox-video(
  "demo",
  "/assets/demo.mp4",
  poster: "/assets/poster.png",
)
"#,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &[
            "--features",
            "html",
            "--input",
            "calepin-target=html",
            "--input",
            "calepin-current-href=guide/deep/page.html",
        ],
    );
    let html = std::fs::read_to_string(output).unwrap();
    assert!(html.contains("../../assets/demo.mp4"), "{html}");
    assert!(html.contains("../../assets/poster.png"), "{html}");
    assert!(!html.contains("\"/assets/"), "{html}");
}

#[test]
fn typst_compile_html_elements_columns_uses_plain_pico_grid() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.html");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.elements.columns(
  columns: 2,
  wrap: false,
  html.elem("section")[One],
  html.elem("section")[Two],
)
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--features", "html", "--input", "calepin-target=html"],
    );
    let html = std::fs::read_to_string(output).unwrap();
    assert!(
        html.contains("class=grid") || html.contains(r#"class="grid""#),
        "expected Pico grid class in HTML output:\n{html}"
    );
    assert!(
        !html.contains("grid-template-columns"),
        "expected columns helper not to emit explicit grid tracks:\n{html}"
    );
    assert!(
        html.contains("--calepin-grid-columns: 2"),
        "expected column count exposed as a CSS custom property:\n{html}"
    );
    assert!(
        html.contains("<section>One</section><section>Two</section>"),
        "expected grid children to be emitted without item wrappers:\n{html}"
    );
}

#[test]
fn typst_compile_html_elements_columns_merges_user_style_with_column_count() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.html");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.elements.columns(
  columns: 3,
  html-attrs: (style: "align-items: stretch;"),
  [One],
  [Two],
)
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--features", "html", "--input", "calepin-target=html"],
    );
    let html = std::fs::read_to_string(output).unwrap();
    assert!(
        html.contains("--calepin-grid-columns: 3"),
        "expected column count exposed as a CSS custom property:\n{html}"
    );
    assert!(
        html.contains("align-items: stretch;"),
        "expected user-provided style to be preserved:\n{html}"
    );
}

#[test]
fn typst_compile_html_elements_columns_wraps_items_by_default() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.html");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.elements.columns(
  columns: 2,
  html.elem("section")[One],
  html.elem("section")[Two],
)
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--features", "html", "--input", "calepin-target=html"],
    );
    let html = std::fs::read_to_string(output).unwrap();
    assert!(
        html.contains("<div><section>One</section></div><div><section>Two</section></div>"),
        "expected grid children to be wrapped by default:\n{html}"
    );
}

#[test]
fn typst_compile_elements_columns_rejects_track_list() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.html");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.elements.columns(
  columns: (2fr, 1fr),
  [One],
  [Two],
)
"##,
    )
    .unwrap();

    let output = Command::new("typst")
        .arg("compile")
        .arg(&input)
        .arg(&output)
        .arg("--root")
        .arg(dir.path())
        .arg("--features")
        .arg("html")
        .arg("--input")
        .arg("calepin-target=html")
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("calepin.elements.columns: columns must be a positive integer"),
        "{stderr}"
    );
}

#[test]
fn typst_compile_html_elements_tabs_emit_webawesome_markup() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.html");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.elements.tabs(group: "settings")[
  #calepin.elements.tab("General")[
    This is the general tab panel.
  ]
  #calepin.elements.tab("Advanced", active: true)[
    This is the advanced tab panel.
  ]
  #calepin.elements.tab("Disabled", disabled: true)[
    This is a disabled tab panel.
  ]
]
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--features", "html", "--input", "calepin-target=html"],
    );
    let html = std::fs::read_to_string(output).unwrap();
    assert!(html.contains("components/tab-group/tab-group.js"), "{html}");
    assert!(html.contains("wa-tab-show"), "{html}");
    assert!(html.contains("dataset.calepinTabGroup"), "{html}");
    assert!(html.contains("dataset.calepinTabKey"), "{html}");
    assert!(html.contains("<wa-tab-group"), "{html}");
    assert!(
        html.contains(r#"data-calepin-tab-group="settings""#),
        "{html}"
    );
    assert!(html.contains("--track-width"), "{html}");
    assert!(html.contains("padding-block-start"), "{html}");
    assert!(html.contains("wa-tab[active]"), "{html}");
    assert!(html.contains("--pico-primary"), "{html}");
    assert!(html.contains("active"), "{html}");
    assert!(!html.contains("placement="), "{html}");
    assert!(!html.contains("activation="), "{html}");
    assert!(html.contains("<wa-tab"), "{html}");
    assert!(html.contains(r#"panel="calepin-tab-General-1""#), "{html}");
    assert!(html.contains(r#"panel="calepin-tab-Advanced-2""#), "{html}");
    assert!(html.contains("disabled"), "{html}");
    assert!(html.contains("<wa-tab-panel"), "{html}");
    assert!(html.contains(r#"name="calepin-tab-Advanced-2""#), "{html}");
    assert!(html.contains("This is the advanced tab panel."), "{html}");
}

#[test]
fn typst_compile_html_elements_tabs_emit_unique_panel_names_and_sync_keys() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.html");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.elements.tabs(group: "examples")[
  #calepin.elements.tab("Example")[One]
  #calepin.elements.tab("Example")[Two]
  #calepin.elements.tab("Named", name: "stable")[Three]
  #calepin.elements.tab("A B")[Spaced]
  #calepin.elements.tab("A-B")[Hyphenated]
]

#calepin.elements.tabs(group: "examples")[
  #calepin.elements.tab("Example")[Four]
  #calepin.elements.tab("Example")[Five]
  #calepin.elements.tab("A B")[Spaced again]
  #calepin.elements.tab("A-B")[Hyphenated again]
]
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--features", "html", "--input", "calepin-target=html"],
    );
    let html = std::fs::read_to_string(output).unwrap();
    assert!(html.contains(r#"panel="calepin-tab-Example-1""#), "{html}");
    assert!(html.contains(r#"panel="calepin-tab-Example-2""#), "{html}");
    assert!(html.contains(r#"panel="calepin-tab-Example-5""#), "{html}");
    assert!(html.contains(r#"panel="calepin-tab-Example-6""#), "{html}");
    assert_eq!(
        html.matches(r#"data-calepin-tab-key="Example""#).count(),
        4,
        "{html}"
    );
    assert_eq!(
        html.matches(r#"data-calepin-tab-key="A B""#).count(),
        2,
        "{html}"
    );
    assert_eq!(
        html.matches(r#"data-calepin-tab-key="A-B""#).count(),
        2,
        "{html}"
    );
    assert!(html.contains(r#"panel="stable""#), "{html}");
}

#[test]
fn typst_compile_html_elements_tabs_escape_module_url() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.html");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.elements.tabs(module-url: "/assets/tabs'o</script>.js")[
  #calepin.elements.tab("Example")[One]
]
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--features", "html", "--input", "calepin-target=html"],
    );
    let html = std::fs::read_to_string(output).unwrap();
    assert!(
        html.contains(r#"import "/assets/tabs'o\u003c/script>.js";"#),
        "{html}"
    );
    assert!(!html.contains(r#"<script>.js"#), "{html}");
}

#[test]
fn typst_compile_html_elements_tabs_synchronize_repeated_enabled_tabs() {
    skip_if_no_typst!();
    if !command_available("node") {
        return;
    }

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.html");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.elements.tabs(group: "examples")[
  #calepin.elements.tab("Example", disabled: true)[Disabled]
  #calepin.elements.tab("Example")[One]
  #calepin.elements.tab("Example", active: true)[Two]
]
#calepin.elements.tabs(group: "examples")[
  #calepin.elements.tab("Example", disabled: true)[Disabled]
  #calepin.elements.tab("Example", active: true)[One]
  #calepin.elements.tab("Example")[Two]
]
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--features", "html", "--input", "calepin-target=html"],
    );
    let html = std::fs::read_to_string(output).unwrap();
    let needle = "document.addEventListener('wa-tab-show'";
    let needle_at = html.find(needle).expect("tab synchronization script");
    let script_at = html[..needle_at]
        .rfind("<script")
        .expect("opening script tag");
    let body_at = script_at
        + html[script_at..]
            .find('>')
            .expect("end of opening script tag")
        + 1;
    let body_end = needle_at
        + html[needle_at..]
            .find("</script>")
            .expect("closing script tag");
    let emitted_script = &html[body_at..body_end];
    let (_, synchronization_script) = emitted_script
        .split_once(';')
        .expect("module import before synchronization script");

    let harness = r#"
const listeners = new Map();
const tab = (panel, key, disabled = false) => ({
  panel,
  disabled,
  dataset: { calepinTabKey: key },
});
const sourceTabsFixture = [
  tab('source-disabled', 'Example', true),
  tab('source-first', 'Example'),
  tab('source-second', 'Example'),
];
const targetTabsFixture = [
  tab('target-disabled', 'Example', true),
  tab('target-first', 'Example'),
  tab('target-second', 'Example'),
];
const sourceGroup = {
  active: 'source-second',
  dataset: { calepinTabGroup: 'examples' },
  querySelectorAll: () => sourceTabsFixture,
};
const targetGroup = {
  active: 'target-first',
  dataset: { calepinTabGroup: 'examples' },
  querySelectorAll: () => targetTabsFixture,
};
globalThis.document = {
  addEventListener: (name, listener) => listeners.set(name, listener),
  querySelectorAll: () => [sourceGroup, targetGroup],
};
"#;
    let assertion = r#"
listeners.get('wa-tab-show')({ target: sourceGroup });
if (targetGroup.active !== 'target-second') {
  throw new Error(`expected target-second, got ${targetGroup.active}`);
}
"#;
    let script = format!("{harness}\n{synchronization_script}\n{assertion}");
    let script_path = dir.path().join("tab-sync.mjs");
    std::fs::write(&script_path, script).unwrap();
    let result = Command::new("node").arg(script_path).output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

#[test]
fn typst_compile_html_elements_tabs_reject_conflicting_asset_urls() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.html");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.elements.tabs(module-url: "/assets/one.js")[
  #calepin.elements.tab("One")[First]
]
#calepin.elements.tabs(module-url: "/assets/two.js")[
  #calepin.elements.tab("Two")[Second]
]
"##,
    )
    .unwrap();

    let result = typst_compile_output(
        dir.path(),
        &input,
        &output,
        &["--features", "html", "--input", "calepin-target=html"],
    );
    assert!(!result.status.success());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        stderr.contains("calepin.elements.tabs: every tabs container must use the same module-url"),
        "{stderr}"
    );
}

#[test]
fn typst_compile_html_gallery_escapes_and_validates_asset_urls() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    std::fs::write(
        dir.path().join("pixel.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10"/></svg>"#,
    )
    .unwrap();
    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.html");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.elements.gallery(
  (("pixel.svg", "A pixel"),),
  styles-url: "/assets/photo'swipe.css",
  lightbox-url: "/assets/photo'swipe-lightbox</script>.js",
  module-url: "/assets/photo'swipe</script>.js",
)
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--features", "html", "--input", "calepin-target=html"],
    );
    let html = std::fs::read_to_string(output).unwrap();
    assert!(html.contains(r#"href="/assets/photo'swipe.css""#), "{html}");
    assert!(
        html.contains(
            r#"import PhotoSwipeLightbox from "/assets/photo'swipe-lightbox\u003c/script>.js";"#
        ),
        "{html}"
    );
    assert!(
        html.contains(r#"pswpModule: () => import("/assets/photo'swipe\u003c/script>.js")"#),
        "{html}"
    );
    assert!(!html.contains(r#"<script>.js"#), "{html}");
}

#[test]
fn typst_compile_html_gallery_lays_out_items_row_major() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    std::fs::write(
        dir.path().join("pixel.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10"/></svg>"#,
    )
    .unwrap();
    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.html");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.elements.gallery(
  (
    ("pixel.svg", "one"),
    ("pixel.svg", "two"),
    ("pixel.svg", "three"),
  ),
  columns: 2,
)
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--features", "html", "--input", "calepin-target=html"],
    );
    let html = std::fs::read_to_string(output).unwrap();

    // A CSS multi-column container would flow items down each column first; a
    // grid fills rows left to right, matching Typst's own `grid`.
    assert!(html.contains("display: grid"), "{html}");
    assert!(!html.contains("column-count"), "{html}");

    let order: Vec<usize> = ["one", "two", "three"]
        .iter()
        .map(|alt| {
            html.find(&format!(r#"alt="{alt}""#))
                .unwrap_or_else(|| panic!("missing {alt} in {html}"))
        })
        .collect();
    assert!(order[0] < order[1] && order[1] < order[2], "{html}");
}

#[test]
fn typst_compile_html_gallery_rejects_conflicting_asset_urls() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    std::fs::write(
        dir.path().join("pixel.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10"/></svg>"#,
    )
    .unwrap();
    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.html");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.elements.gallery((("pixel.svg", "One"),), module-url: "/assets/one.js")
#calepin.elements.gallery((("pixel.svg", "Two"),), module-url: "/assets/two.js")
"##,
    )
    .unwrap();

    let result = typst_compile_output(
        dir.path(),
        &input,
        &output,
        &["--features", "html", "--input", "calepin-target=html"],
    );
    assert!(!result.status.success());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        stderr.contains(
            "calepin.elements.gallery: every gallery must use the same frontend asset URLs"
        ),
        "{stderr}"
    );
}

#[test]
fn typst_compile_html_elements_tabs_reject_empty_group() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.html");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.elements.tabs(group: "")[
  #calepin.elements.tab("General")[Content]
]
"##,
    )
    .unwrap();

    let result = Command::new("typst")
        .arg("compile")
        .arg(&input)
        .arg(&output)
        .arg("--root")
        .arg(dir.path())
        .arg("--features")
        .arg("html")
        .arg("--input")
        .arg("calepin-target=html")
        .output()
        .unwrap();

    assert!(!result.status.success());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        stderr.contains("calepin.elements.tabs: group must be none or a non-empty string"),
        "{stderr}"
    );
}

#[test]
fn typst_compile_html_elements_callout_emits_admonition_markup() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.html");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.elements.callout(kind: "warning", title: [Heads up])[
  Check #strong[this] result.
]

#calepin.elements.callout(kind: "tip", title: none)[
  No title row here.
]
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--features", "html", "--input", "calepin-target=html"],
    );
    let html = std::fs::read_to_string(output).unwrap();
    assert!(
        html.contains("calepin-callout calepin-callout-warning"),
        "expected warning callout classes in HTML output:\n{html}"
    );
    assert!(
        html.contains("calepin-callout calepin-callout-tip"),
        "expected tip callout classes in HTML output:\n{html}"
    );
    assert!(
        html.contains("calepin-callout-title"),
        "expected a callout title wrapper:\n{html}"
    );
    assert!(
        html.matches("calepin-callout-title").count() == 1,
        "title: none should suppress the title wrapper:\n{html}"
    );
    assert!(html.contains("Heads up"), "{html}");
    assert!(html.contains("calepin-callout-body"), "{html}");
    assert!(html.contains("Check"), "{html}");
    assert!(html.contains("No title row here."), "{html}");
}

#[test]
fn typst_compile_paged_elements_callout_compiles() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.elements.callout(kind: "note")[
  Default note title.
]

#calepin.elements.callout(kind: "tip")[
  A tip.
]

#calepin.elements.callout(kind: "important", title: [Read this])[
  Important content.
]

#calepin.elements.callout(kind: "caution", title: none)[
  Caution content.
]

#calepin.elements.callout(kind: "warning")[
  Warning content.
]
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--input", "calepin-target=paged"],
    );
    assert!(output.exists());
    assert!(std::fs::metadata(output).unwrap().len() > 0);
}

#[test]
fn typst_query_elements_callout_passes_body_through_in_query_mode() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();

    let input = dir.path().join("paper.typ");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.elements.callout(kind: "important")[
  #metadata("INSIDE_CALLOUT")<callout-probe>
]
"##,
    )
    .unwrap();

    let json = typst_query(dir.path(), &input, "<callout-probe>");
    assert!(
        json.contains("INSIDE_CALLOUT"),
        "expected the callout body to pass through in query mode:\n{json}"
    );
}

#[test]
fn typst_compile_elements_callout_rejects_unknown_kind() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.html");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.elements.callout(kind: "memo")[
  Unknown kind.
]
"##,
    )
    .unwrap();

    let output = Command::new("typst")
        .arg("compile")
        .arg(&input)
        .arg(&output)
        .arg("--root")
        .arg(dir.path())
        .arg("--features")
        .arg("html")
        .arg("--input")
        .arg("calepin-target=html")
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("calepin.elements.callout: unknown kind"),
        "{stderr}"
    );
}

#[test]
fn typst_query_elements_tabs_exposes_nested_chunks() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let input = dir.path().join("paper.typ");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.setup(fenced-chunks: true)

#calepin.elements.tabs[
  #calepin.elements.tab("Python", active: true)[
```python
print("hello from tab")
```
  ]
]
"##,
    )
    .unwrap();

    let stdout = typst_query(
        dir.path(),
        &input,
        "raw.where(block: true).or(<calepin-chunk>)",
    );
    assert!(stdout.contains(r#""func": "raw""#), "{stdout}");
    assert!(stdout.contains(r#""lang": "python""#), "{stdout}");
    assert!(stdout.contains("hello from tab"), "{stdout}");
}

#[test]
fn typst_query_emits_chunk_metadata() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let input = dir.path().join("paper.typ");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.setup(
  fig-device-format: "png",
  fig-device-width: 5,
  fig-link: "https://example.com",
  fig-caption: [Default caption],
  fig-alt-text: "Default alt",
  fig-layout-columns: 2,
  kind: "figure",
)

#calepin.chunk("r", fig-caption: [R caption], fig-alt-text: "R alt")[```
x <- 1
```]

#calepin.chunk("python")[```
print("hello")
```]
"##,
    )
    .unwrap();

    let stdout = typst_query(dir.path(), &input, "<calepin-chunk>");
    assert!(stdout.contains(r#""label": "chunk-1""#), "{}", stdout);
    assert!(stdout.contains(r#""engine": "r""#));
    assert!(stdout.contains(r#""text": "x <- 1""#));
    assert!(stdout.contains(r#""fig-device-format": "auto""#));
    assert!(stdout.contains(r#""fig-caption": "#));
    assert!(stdout.contains(r#""text": "R caption""#));
    assert!(stdout.contains(r#""fig-alt-text": "R alt""#));
    assert!(stdout.contains(r#""label": "chunk-2""#));
    assert!(stdout.contains(r#""engine": "python""#));
    assert!(stdout.contains(r#""text": "print(\"hello\")""#));

    let setup = typst_query(dir.path(), &input, "<calepin-config>");
    assert!(
        setup.contains(r#""fig-link": "https://example.com""#),
        "{setup}"
    );
    assert!(
        setup.contains(r#""fig-alt-text": "Default alt""#),
        "{setup}"
    );
    assert!(setup.contains(r#""fig-layout-columns": 2"#), "{setup}");
    assert!(setup.contains(r#""kind": "figure""#), "{setup}");
}

#[test]
fn typst_compile_paged_gallery_resolves_bound_source_directory() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    std::fs::create_dir_all(dir.path().join("images")).unwrap();
    std::fs::write(
        dir.path().join("images/pixel.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10"/></svg>"#,
    )
    .unwrap();
    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"
#let bound = calepin._bind(("source-dir": "images"))
#(bound.elements.gallery)((("pixel.svg", "A pixel"),))
"##,
    )
    .unwrap();

    typst_compile(dir.path(), &input, &output, &[]);
    assert!(output.is_file());
}

#[test]
fn typst_query_infers_chunk_engine_from_fenced_language() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let input = dir.path().join("paper.typ");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.chunk(label: "inferred")[```r
x <- 1
```]
"##,
    )
    .unwrap();

    let stdout = typst_query(dir.path(), &input, "<calepin-chunk>");
    assert!(stdout.contains(r#""label": "inferred""#), "{}", stdout);
    assert!(stdout.contains(r#""engine": "r""#), "{}", stdout);
}

#[test]
fn typst_query_supports_plain_python_raw_blocks_when_enabled() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let input = dir.path().join("paper.typ");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.setup(fenced-chunks: true)

```python
print("hello")
```
"##,
    )
    .unwrap();

    let stdout = typst_query(
        dir.path(),
        &input,
        "raw.where(block: true).or(<calepin-chunk>)",
    );
    assert!(stdout.contains(r#""func": "raw""#), "{}", stdout);
    assert!(stdout.contains(r#""lang": "python""#), "{}", stdout);
    assert!(
        stdout.contains(r#""text": "print(\"hello\")""#),
        "{}",
        stdout
    );
}

#[test]
fn typst_query_supports_fenced_chunks_engine_option() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let input = dir.path().join("paper.typ");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.setup(fenced-chunks: "python")
"##,
    )
    .unwrap();

    let stdout = typst_query(dir.path(), &input, "<calepin-config>");
    assert!(
        stdout.contains(r#""fenced-chunks": "python""#),
        "{}",
        stdout
    );
}

#[test]
fn typst_query_plain_fenced_chunks_does_not_reprocess_chunk_body() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let input = dir.path().join("paper.typ");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.setup(fenced-chunks: "r", results: "verbatim")

```r
x <- 41
print(x + 1)
```

#calepin.chunk("r", label: "no-run-r", eval: false, results: "verbatim")[
```r
y <- 2
y + 2
```]

The inline sum is #calepin.inline("r", eval: true)[`x <- 10; x + 5`]

#calepin.chunk("python", echo: false, results: "typst")[
```python
print("hello from python")
```]
"##,
    )
    .unwrap();

    let stdout = typst_query(dir.path(), &input, "<calepin-chunk>");
    assert!(stdout.contains(r#""label": "no-run-r""#), "{}", stdout);
    assert!(stdout.contains(r#""label": "inline-1""#), "{}", stdout);
    assert!(stdout.contains(r#""label": "chunk-1""#), "{}", stdout);
    assert!(!stdout.contains(r#""label": "chunk-3""#), "{}", stdout);
    assert!(!stdout.contains(r#""label": "chunk-2""#), "{}", stdout);
}

#[test]
fn typst_compile_without_results_shows_code() {
    skip_if_no_typst!();
    if Command::new("pdftotext").arg("-v").output().is_err() {
        return;
    }

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.chunk("python", echo: false)[```
print("FALLBACK_12345")
```]
"##,
    )
    .unwrap();

    typst_compile(dir.path(), &input, &output, &[]);
    let extracted = pdf_text(&output);
    assert!(
        extracted.contains("FALLBACK_12345"),
        "expected source code in PDF output"
    );
    assert!(!extracted.contains("Calepin output is missing."));
}

#[test]
fn typst_compile_with_results_and_echo_shows_both() {
    skip_if_no_typst!();
    if Command::new("pdftotext").arg("-v").output().is_err() {
        return;
    }

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.setup(echo: true)

#calepin.chunk("python")[```
print("RESULT_12345")
```]
"##,
    )
    .unwrap();

    typst_compile(dir.path(), &input, &output, &[]);
    let extracted = pdf_text(&output);
    assert!(
        extracted.contains("print(\"RESULT_12345\")"),
        "expected source code in PDF output"
    );
    assert!(
        extracted.contains("RESULT_12345"),
        "expected execution output in PDF output"
    );
}

fn svg_path_heights(svg: &str, fill: &str) -> Vec<f64> {
    let needle = format!(r#"<path fill="{fill}" fill-rule="nonzero" d=""#);
    let mut heights = Vec::new();
    for part in svg.split(&needle).skip(1) {
        let Some(path) = part.split('"').next() else {
            continue;
        };
        if let Some((_, after_v)) = path.split_once("v ") {
            if let Some(value) = after_v.split_whitespace().next() {
                let value = value.trim_end_matches(|ch: char| {
                    !(ch.is_ascii_digit() || matches!(ch, '.' | '-' | '+'))
                });
                if let Ok(height) = value.parse::<f64>() {
                    heights.push(height.abs());
                }
            }
        }
    }
    heights
}

#[test]
fn typst_compile_raw_size_applies_to_rewritten_and_explicit_chunks() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.svg");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#set page(width: 420pt, height: 220pt, margin: 16pt)
#set text(size: 20pt)
#calepin.setup(fenced-chunks: true, echo: true)
#show: calepin._default-chunk-chrome

#calepin._fenced-chunk("python", raw("print(\"rewritten\")\n", block: true, lang: "python"))

#calepin.chunk("python", label: "explicit")[
```python
print("explicit")
```
]
"##,
    )
    .unwrap();

    typst_compile(dir.path(), &input, &output, &[]);
    let svg = std::fs::read_to_string(&output).unwrap();
    let input_heights = svg_path_heights(&svg, "#f7f7f5");
    assert_eq!(
        input_heights.len(),
        2,
        "expected two Calepin input code cells in SVG: {svg}"
    );
    assert_eq!(
        input_heights[0], input_heights[1],
        "bare and explicit chunks should use the same input cell height: {input_heights:?}"
    );
    assert!(
        input_heights.iter().all(|height| *height < 28.0),
        "raw text sizing should reduce both input cells: {input_heights:?}"
    );
}

/// Compile a paged document that installs the default chunk chrome and then
/// applies `extra` (the show rules under test) before echoing one chunk.
fn compile_chunk_chrome_svg(extra: &str) -> String {
    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.svg");
    std::fs::write(
        &input,
        format!(
            r##"#import ".calepin/calepin.typ"

#set page(width: 420pt, height: 260pt, margin: 16pt)
#calepin.setup(fenced-chunks: true, echo: true)
#show: calepin._default-chunk-chrome
{extra}

#calepin._fenced-chunk("python", raw("print(\"hello\")\n", block: true, lang: "python"))
"##
        ),
    )
    .unwrap();

    typst_compile(dir.path(), &input, &output, &[]);
    std::fs::read_to_string(&output).unwrap()
}

#[test]
fn typst_compile_input_label_rule_strips_default_chunk_chrome() {
    skip_if_no_typst!();

    let default = compile_chunk_chrome_svg("");
    assert_eq!(
        svg_path_heights(&default, "#f7f7f5").len(),
        1,
        "expected default input chrome: {default}"
    );

    let stripped = compile_chunk_chrome_svg("#show <calepin-input>: it => it.body");
    assert!(
        svg_path_heights(&stripped, "#f7f7f5").is_empty(),
        "input label rule should remove Calepin's box: {stripped}"
    );
    assert!(
        stripped.contains("<use"),
        "echoed source should still render after stripping: {stripped}"
    );
}

#[test]
fn typst_compile_input_label_rule_replaces_rather_than_nests() {
    skip_if_no_typst!();

    // Reconstructing from `it.body` must displace the default rule. Re-emitting
    // `it` instead would nest the frame around the default chrome.
    let svg = compile_chunk_chrome_svg(
        r##"#show <calepin-input>: it => block(fill: rgb("#00ff00"), it.body)"##,
    );

    assert_eq!(
        svg_path_heights(&svg, "#00ff00").len(),
        1,
        "custom frame should render: {svg}"
    );
    assert!(
        svg_path_heights(&svg, "#f7f7f5").is_empty(),
        "custom frame should replace the default chrome, not wrap it: {svg}"
    );
}

#[test]
fn typst_compile_show_set_raw_rule_composes_with_default_chunk_chrome() {
    skip_if_no_typst!();

    let svg = compile_chunk_chrome_svg("#show raw: set text(fill: rgb(\"#ff0000\"))");

    assert_eq!(
        svg_path_heights(&svg, "#f7f7f5").len(),
        1,
        "a show-set rule on raw must not displace the default chrome: {svg}"
    );
    assert!(
        svg.contains("#ff0000"),
        "the show-set rule should still reach the echoed source: {svg}"
    );
}

#[test]
fn typst_compile_stripped_input_does_not_re_enter_chunk_detection() {
    skip_if_no_typst!();
    if Command::new("pdftotext").arg("-v").output().is_err() {
        return;
    }

    // The recursion guard is the `theme:` argument the carrier's `raw` keeps:
    // the fenced-chunk show rules select `theme: auto`, so Calepin-emitted raw
    // stays out of chunk detection even after a user reconstructs `it.body`.
    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.setup(fenced-chunks: true, echo: true)
#show: calepin._default-chunk-chrome
#show <calepin-input>: it => it.body

#calepin._fenced-chunk("python", raw("print(\"unique-marker\")\n", block: true, lang: "python"))
"##,
    )
    .unwrap();

    typst_compile(dir.path(), &input, &output, &[]);
    let text = pdf_text(&output);
    assert_eq!(
        text.matches("unique-marker").count(),
        1,
        "echoed source must render once, not be re-processed: {text}"
    );
}

/// Distinct glyph fills in a Typst SVG, as `#rrggbb`.
fn svg_glyph_fills(svg: &str) -> std::collections::BTreeSet<String> {
    let mut fills = std::collections::BTreeSet::new();
    for part in svg.split("fill=\"#").skip(1) {
        if let Some(hex) = part.split('"').next() {
            if hex.len() == 6 && hex.chars().all(|ch| ch.is_ascii_hexdigit()) {
                fills.insert(format!("#{}", hex.to_ascii_lowercase()));
            }
        }
    }
    fills
}

/// The HTML pipeline emits scope colors as `#000001`, `#000002`, ... and swaps
/// them for CSS classes after export. Those sentinels are indistinguishable
/// from black on paper, so seeing one in paged output means the wrong theme
/// reached the page.
fn is_html_sentinel_color(color: &str) -> bool {
    let Some(hex) = color.strip_prefix('#') else {
        return false;
    };
    let Ok(value) = u32::from_str_radix(hex, 16) else {
        return false;
    };
    value > 0 && value < 0x40
}

#[test]
fn write_runtime_writes_the_paged_palette_where_documents_can_name_it() {
    let dir = tempfile::tempdir().unwrap();
    write_runtime(dir.path()).unwrap();

    // Documents point `set raw(theme: ..)` at this path, so it sits beside
    // `calepin.typ` rather than inside the private `runtime/` directory.
    let theme = dir.path().join(".calepin").join("syntax.tmTheme");
    assert!(theme.is_file(), "expected {}", theme.display());

    let source = std::fs::read_to_string(&theme).unwrap();
    let expected = crate::html::HtmlSyntaxTheme::builtin();
    assert_eq!(
        source,
        expected.paged_theme_source(),
        "the artifact must be the same palette paged code is painted with"
    );
}

#[test]
fn typst_compile_paged_chunk_source_is_syntax_highlighted() {
    skip_if_no_typst!();

    let svg = compile_chunk_chrome_svg("");
    let fills = svg_glyph_fills(&svg);

    assert!(
        !fills.iter().any(|color| is_html_sentinel_color(color)),
        "paged source must not be painted with the HTML sentinel palette: {fills:?}"
    );
    assert!(
        fills.len() >= 3,
        "echoed source should be syntax-highlighted in more than one color: {fills:?}"
    );
}

#[test]
fn typst_compile_document_raw_theme_leaves_chunk_detection_intact() {
    skip_if_no_typst!();

    // A document-wide `set raw(theme: ..)` supplies the field through the style
    // chain rather than setting it on the element, so the fenced-chunk rules
    // still match the user's own fences. Chunk source keeps Calepin's palette:
    // the theme value is a path resolved against the file holding it, and
    // Calepin's raw lives in a different file, so it cannot be forwarded.
    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    std::fs::write(
        dir.path().join("custom.tmTheme"),
        crate::syntax_theme::textmate_theme_source(
            "Custom",
            "#000000",
            None,
            &[crate::syntax_theme::TextMateRule {
                name: Some("Numbers".to_string()),
                scope: Some("constant.numeric".to_string()),
                foreground: Some("#ff00ff".to_string()),
                background: None,
                font_style: None,
            }],
        ),
    )
    .unwrap();
    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.svg");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#set page(width: 420pt, height: 260pt, margin: 16pt)
#calepin.setup(fenced-chunks: true, echo: true)
#show: calepin._default-chunk-chrome
#set raw(theme: "custom.tmTheme")

#calepin._fenced-chunk("python", raw("x = 41\n", block: true, lang: "python"))
"##,
    )
    .unwrap();

    typst_compile(dir.path(), &input, &output, &[]);
    let svg = std::fs::read_to_string(&output).unwrap();

    assert_eq!(
        svg_path_heights(&svg, "#f7f7f5").len(),
        1,
        "the chunk should still be detected and echoed: {svg}"
    );
    let fills = svg_glyph_fills(&svg);
    assert!(
        !fills.iter().any(|color| is_html_sentinel_color(color)),
        "paged source must not fall back to the HTML sentinel palette: {fills:?}"
    );
}

#[test]
fn typst_compile_output_kinds_are_separately_targetable() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.svg");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ": _default-chunk-chrome

#set page(width: 420pt, height: 320pt, margin: 16pt)
#show: _default-chunk-chrome

#[#block[#raw("out", block: true)] <calepin-output>]
#[#block[#raw("res", block: true)] <calepin-result>]
#[#block[#raw("warn", block: true)] <calepin-warning>]
#[#block[#raw("err", block: true)] <calepin-error>]
"##,
    )
    .unwrap();

    typst_compile(dir.path(), &input, &output, &[]);
    let svg = std::fs::read_to_string(&output).unwrap();

    // stdout and result share the neutral fill; warning and error share the
    // alert fill. All four are reachable, and the two families are distinct.
    assert_eq!(
        svg_path_heights(&svg, "#fbfbfa").len(),
        2,
        "expected stdout and result cells: {svg}"
    );
    assert_eq!(
        svg_path_heights(&svg, "#fffaf7").len(),
        2,
        "expected warning and error cells: {svg}"
    );

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.svg");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ": _default-chunk-chrome

#set page(width: 420pt, height: 320pt, margin: 16pt)
#show: _default-chunk-chrome
#show <calepin-error>: it => block(fill: rgb("#00ff00"), it.body)

#[#block[#raw("out", block: true)] <calepin-output>]
#[#block[#raw("err", block: true)] <calepin-error>]
"##,
    )
    .unwrap();

    typst_compile(dir.path(), &input, &output, &[]);
    let svg = std::fs::read_to_string(&output).unwrap();
    assert_eq!(
        svg_path_heights(&svg, "#00ff00").len(),
        1,
        "errors should be targetable on their own: {svg}"
    );
    assert!(
        svg_path_heights(&svg, "#fffaf7").is_empty(),
        "the error rule should displace only the error default: {svg}"
    );
    assert_eq!(
        svg_path_heights(&svg, "#fbfbfa").len(),
        1,
        "stdout chrome should be untouched: {svg}"
    );
}

#[test]
fn typst_compile_html_keeps_css_hooks_and_honors_label_rules() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.html");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ": _html-themed-raw-block

#show <calepin-input>: it => html.elem("calepin-stripped")[#it.body]

#_html-themed-raw-block(raw("print('plain')", block: true, lang: "python"))
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--features", "html", "--input", "calepin-target=html"],
    );
    let html = std::fs::read_to_string(output).unwrap();
    assert!(
        html.contains("sourceCode"),
        "CSS hook must survive a Typst-side override: {html}"
    );
    assert!(
        html.contains("calepin-stripped"),
        "label rules must apply on the HTML target: {html}"
    );
}

#[test]
fn typst_compile_html_themed_raw_blocks_use_source_container() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.html");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ": _html-themed-raw-block

#_html-themed-raw-block(raw("print('plain')", block: true, lang: "python"))
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--features", "html", "--input", "calepin-target=html"],
    );
    let html = std::fs::read_to_string(output).unwrap();
    assert!(
        html.contains("sourceCode"),
        "expected source wrapper: {html}"
    );
    assert!(html.contains("data-lang=python") || html.contains(r#"data-lang="python""#));
}

#[test]
fn typst_compile_echo_strips_qmd_header_lines() {
    skip_if_no_typst!();
    if Command::new("pdftotext").arg("-v").output().is_err() {
        return;
    }

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.setup(echo: true)

#calepin.chunk("python")[```
#| label: fig-clean-echo
#| echo: true
print("VISIBLE_CODE_12345")
```]
"##,
    )
    .unwrap();

    typst_compile(dir.path(), &input, &output, &[]);
    let extracted = pdf_text(&output);
    assert!(extracted.contains("print(\"VISIBLE_CODE_12345\")"));
    assert!(!extracted.contains("#| label"));
    assert!(!extracted.contains("#| echo"));
}

#[test]
// Typst ends a fence's language tag at a dot, so a plain ```julia-1.2 fence
// reaches the runtime as `julia-1` with `.2` as its first line. The echo shows
// the chunk's own code without that line, whether or not the stored result
// carries a `source`.
fn typst_compile_echo_drops_dotted_engine_suffix_line() {
    skip_if_no_typst!();
    if Command::new("pdftotext").arg("-v").output().is_err() {
        return;
    }

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let results = dir.path().join(".calepin/paper/results.json");
    std::fs::create_dir_all(results.parent().unwrap()).unwrap();
    std::fs::write(
        &results,
        r#"{
  "schema": 1,
  "calepin_version": "test",
  "input": "paper.typ",
  "chunks": {
    "canonical": {
      "label": "canonical",
      "engine": "julia-1.2",
      "source": "println(\"CANONICAL_SOURCE_12345\")",
      "status": "ok",
      "items": []
    },
    "legacy": {
      "label": "legacy",
      "engine": "julia-1.2",
      "status": "ok",
      "items": []
    }
  }
}"#,
    )
    .unwrap();

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.chunk("julia-1", label: "canonical", results: "hide")[```
.2
println("CANONICAL_SOURCE_12345")
```]

#calepin.chunk("julia-1", label: "legacy", results: "hide")[```
.2
println("LEGACY_SOURCE_12345")
```]
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--input", "calepin-results=/.calepin/paper/results.json"],
    );
    let extracted = pdf_text(&output);
    assert!(extracted.contains("CANONICAL_SOURCE_12345"), "{extracted}");
    assert!(extracted.contains("LEGACY_SOURCE_12345"), "{extracted}");
    assert!(
        !extracted.lines().any(|line| line.trim() == ".2"),
        "{extracted}"
    );
}

#[test]
fn typst_compile_renders_canonical_figure_options_from_results() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let figures = dir.path().join(".calepin/paper/figures");
    std::fs::create_dir_all(&figures).unwrap();
    std::fs::write(
            figures.join("fig-demo.svg"),
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><rect width="120" height="80" fill="#88c0d0"/></svg>"##,
        )
        .unwrap();
    std::fs::write(
            figures.join("fig-demo-2.svg"),
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><circle cx="60" cy="40" r="30" fill="#a3be8c"/></svg>"##,
        )
        .unwrap();
    std::fs::create_dir_all(dir.path().join(".calepin/paper")).unwrap();
    std::fs::write(
        dir.path().join(".calepin/paper/results.json"),
        r#"{
  "schema": 1,
  "calepin_version": "test",
  "input": "paper.typ",
  "chunks": {
    "fig-demo": {
      "label": "fig-demo",
      "engine": "python",
      "status": "ok",
      "items": [
        {
          "type": "display",
          "data": {
            "image/svg+xml": {
              "path": "/.calepin/paper/figures/fig-demo.svg"
            }
          }
        },
        {
          "type": "display",
          "data": {
            "image/svg+xml": {
              "path": "/.calepin/paper/figures/fig-demo-2.svg"
            }
          }
        }
      ]
    }
  }
}"#,
    )
    .unwrap();

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.chunk(
  "python",
  label: "fig-demo",
  echo: false,
  fig-width: 50%,
  fig-align: center,
  fig-responsive: true,
  fig-link: "https://example.com",
  fig-caption: [Runtime figure caption],
  fig-cap-location: top,
  fig-alt-text: "Runtime alt text",
  fig-subcaptions: ("A", "B"),
  fig-layout-columns: (1fr, 1fr),
  fig-layout-rows: auto,
)[`
print("ignored")
`]
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--input", "calepin-results=/.calepin/paper/results.json"],
    );
    assert!(output.exists());
    assert!(std::fs::metadata(&output).unwrap().len() > 0);

    if Command::new("pdftotext").arg("-v").output().is_ok() {
        let text = Command::new("pdftotext")
            .arg(&output)
            .arg("-")
            .output()
            .unwrap();
        assert!(text.status.success());
        let extracted = String::from_utf8(text.stdout).unwrap();
        assert!(extracted.contains("Runtime figure caption"), "{extracted}");
        assert!(extracted.contains("A"), "{extracted}");
        assert!(extracted.contains("B"), "{extracted}");
    }
}

// --- `_merge-result-options` (finding 3.1) ---
//
// `write_figure_results_with_options` writes a schema-current results.json
// with an `options` object, so unlike
// `typst_compile_renders_canonical_figure_options_from_results` (whose
// fixture predates `options` entirely) these tests actually exercise
// `_merge-result-options`.

#[test]
fn typst_compile_merge_prefers_call_site_caption_content_over_stored_flattened_text() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    // Simulates what Rust stores after flattening a rich `fig-caption`
    // content value via `extract_text`: plain text, deliberately different
    // from the call-site caption below so the two are distinguishable in the
    // rendered output.
    write_figure_results_with_options(
        dir.path(),
        "fig-demo",
        r#""options": {
        "fig-caption": "STORED-FLATTENED-CAPTION"
      },"#,
    );

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.chunk(
  "python",
  label: "fig-demo",
  echo: false,
  results: "hide",
  fig-caption: [Plot of _x_ vs $y$],
)[`
pass
`]

#calepin.results("fig-demo")
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--input", RELOCATE_RESULTS_INPUT],
    );
    assert!(output.exists());

    if Command::new("pdftotext").arg("-v").output().is_ok() {
        let extracted = pdf_text(&output);
        assert!(
            extracted.contains("Plot of"),
            "expected the call-site caption content to render: {extracted}"
        );
        assert!(
            !extracted.contains("STORED-FLATTENED-CAPTION"),
            "the flattened stored caption clobbered the call-site rich content: {extracted}"
        );
    }
}

#[test]
fn typst_compile_merge_normalizes_stored_cap_location_to_an_alignment() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    // `fig-cap-location` round-trips through `results.json` as the plain
    // string "top" (same as `fig-align`). Before the fix, `_merge-result-options`
    // handed that string straight to `figure.caption(position: ...)`, which
    // expects a real alignment and rejects a string: this chunk has no
    // call-site `fig-cap-location`, so the only value in play is the stored
    // one, and a successful compile is the assertion.
    write_figure_results_with_options(
        dir.path(),
        "fig-demo",
        r#""options": {
        "fig-caption": "Top caption",
        "fig-cap-location": "top"
      },"#,
    );

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.chunk("python", label: "fig-demo", echo: false, results: "hide")[`
pass
`]

#calepin.results("fig-demo")
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--input", RELOCATE_RESULTS_INPUT],
    );
    assert!(output.exists());
    assert!(std::fs::metadata(&output).unwrap().len() > 0);

    if Command::new("pdftotext").arg("-v").output().is_ok() {
        let extracted = pdf_text(&output);
        assert!(extracted.contains("Top caption"), "{extracted}");
    }
}

#[test]
fn typst_compile_merge_round_trips_display_options_from_a_current_schema_results_file() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    write_figure_results_with_options(
        dir.path(),
        "fig-demo",
        r#""options": {
        "warning": false,
        "message": false,
        "fig-align": "left",
        "fig-responsive": false,
        "fig-link": "https://example.com",
        "fig-alt-text": "Stored alt text",
        "tbl-caption": "Stored table caption",
        "lst-caption": "Stored listing caption",
        "kind": "fig"
      },"#,
    );

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"
#set document(title: [Round-tripped display options])

#calepin.chunk("python", label: "fig-demo", echo: false, results: "hide")[`
pass
`]

#calepin.results("fig-demo")
"##,
    )
    .unwrap();

    // A stored value for every one of these keys must reach the renderer
    // (some via the runtime's own `fig-alt-text`/`fig-link` attributes, none
    // by triggering a type error such as the `fig-cap-location` one above),
    // so a successful compile is the round-trip assertion.
    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--input", RELOCATE_RESULTS_INPUT, "--pdf-standard", "ua-1"],
    );
    assert!(output.exists());
    assert!(std::fs::metadata(&output).unwrap().len() > 0);
}

#[test]
fn typst_compile_html_renders_explicit_figure_grid_layout_from_results() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let figures = dir.path().join(".calepin/paper/figures");
    std::fs::create_dir_all(&figures).unwrap();
    std::fs::write(
            figures.join("fig-demo.svg"),
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><rect width="120" height="80" fill="#88c0d0"/></svg>"##,
        )
        .unwrap();
    std::fs::write(
            figures.join("fig-demo-2.svg"),
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><circle cx="60" cy="40" r="30" fill="#a3be8c"/></svg>"##,
        )
        .unwrap();
    std::fs::create_dir_all(dir.path().join(".calepin/paper")).unwrap();
    std::fs::write(
        dir.path().join(".calepin/paper/results.json"),
        r#"{
  "schema": 1,
  "calepin_version": "test",
  "input": "paper.typ",
  "chunks": {
    "fig-demo": {
      "label": "fig-demo",
      "engine": "python",
      "status": "ok",
      "items": [
        {
          "type": "display",
          "data": {
            "image/svg+xml": {
              "path": "/.calepin/paper/figures/fig-demo.svg"
            }
          }
        },
        {
          "type": "display",
          "data": {
            "image/svg+xml": {
              "path": "/.calepin/paper/figures/fig-demo-2.svg"
            }
          }
        }
      ]
    }
  }
}"#,
    )
    .unwrap();

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.html");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.chunk(
  "python",
  label: "fig-demo",
  echo: false,
  fig-caption: [HTML grid figure],
  fig-subcaptions: ([Panel A], [Panel B]),
  fig-layout-columns: (2fr, 1fr),
  fig-layout-rows: (auto, auto),
)[`print("ignored")`]
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &[
            "--features",
            "html",
            "--input",
            "calepin-target=html",
            "--input",
            "calepin-results=/.calepin/paper/results.json",
        ],
    );
    let html = std::fs::read_to_string(output).unwrap();
    assert!(html.contains(r#"class="calepin-figure-grid""#), "{html}");
    assert!(
        html.contains("grid-template-columns: 2fr 1fr;"),
        "expected explicit grid columns in HTML output:\n{html}"
    );
    assert!(
        html.contains("grid-template-rows: auto auto;"),
        "expected explicit grid rows in HTML output:\n{html}"
    );
    assert!(html.contains("Panel A"), "{html}");
    assert!(html.contains("Panel B"), "{html}");
}

#[test]
fn typst_compile_html_respects_figure_display_dimensions_from_results() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let figures = dir.path().join(".calepin/paper/figures");
    std::fs::create_dir_all(&figures).unwrap();
    std::fs::write(
            figures.join("fig-demo.svg"),
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><rect width="120" height="80" fill="#88c0d0"/></svg>"##,
        )
        .unwrap();
    std::fs::create_dir_all(dir.path().join(".calepin/paper")).unwrap();
    std::fs::write(
        dir.path().join(".calepin/paper/results.json"),
        r#"{
  "schema": 1,
  "calepin_version": "test",
  "input": "paper.typ",
  "chunks": {
    "fig-demo": {
      "label": "fig-demo",
      "engine": "python",
      "status": "ok",
      "items": [
        {
          "type": "display",
          "data": {
            "image/svg+xml": {
              "path": "/.calepin/paper/figures/fig-demo.svg"
            }
          }
        }
      ]
    }
  }
}"#,
    )
    .unwrap();

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.html");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.chunk(
  "python",
  label: "fig-demo",
  echo: false,
  fig-width: 37%,
  fig-height: 44pt,
  fig-caption: [HTML sized figure],
)[`print("ignored")`]
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &[
            "--features",
            "html",
            "--input",
            "calepin-target=html",
            "--input",
            "calepin-results=/.calepin/paper/results.json",
            "--input",
            "calepin-assets=http://127.0.0.1:3002",
        ],
    );
    let html = std::fs::read_to_string(output).unwrap();
    assert!(
        html.contains("width: 37%;"),
        "expected display width in HTML output:\n{html}"
    );
    assert!(
        html.contains("calepin-figure-width"),
        "expected a stable sized figure class in HTML output:\n{html}"
    );
    assert!(
        html.contains("height: 44pt"),
        "expected display height in HTML output:\n{html}"
    );
    assert!(
        html.contains("http://127.0.0.1:3002/.calepin/paper/figures/fig-demo.svg"),
        "expected asset server URL in HTML output:\n{html}"
    );
}

#[test]
fn typst_compile_html_accepts_css_string_figure_display_dimensions_from_results() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let figures = dir.path().join(".calepin/paper/figures");
    std::fs::create_dir_all(&figures).unwrap();
    std::fs::write(
            figures.join("fig-demo.svg"),
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><rect width="120" height="80" fill="#88c0d0"/></svg>"##,
        )
        .unwrap();
    std::fs::create_dir_all(dir.path().join(".calepin/paper")).unwrap();
    std::fs::write(
        dir.path().join(".calepin/paper/results.json"),
        r#"{
  "schema": 1,
  "calepin_version": "test",
  "input": "paper.typ",
  "chunks": {
    "fig-demo": {
      "label": "fig-demo",
      "engine": "python",
      "status": "ok",
      "items": [
        {
          "type": "display",
          "data": {
            "image/svg+xml": {
              "path": "/.calepin/paper/figures/fig-demo.svg"
            }
          }
        }
      ]
    }
  }
}"#,
    )
    .unwrap();

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.html");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.chunk(
  "python",
  label: "fig-demo",
  echo: false,
  fig-width: "37%",
  fig-height: "44px",
  fig-caption: [HTML CSS sized figure],
)[`print("ignored")`]
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &[
            "--features",
            "html",
            "--input",
            "calepin-target=html",
            "--input",
            "calepin-results=/.calepin/paper/results.json",
        ],
    );
    let html = std::fs::read_to_string(output).unwrap();
    assert!(
        html.contains("width: 37%;"),
        "expected display width in HTML output:\n{html}"
    );
    assert!(
        html.contains("height: 44px"),
        "expected display height in HTML output:\n{html}"
    );
}

#[test]
fn typst_compile_paged_respects_string_figure_width_from_results() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let figures = dir.path().join(".calepin/paper/figures");
    std::fs::create_dir_all(&figures).unwrap();
    std::fs::write(
        figures.join("fig-demo.svg"),
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50"><rect width="100" height="50" fill="#88c0d0"/></svg>"##,
    )
    .unwrap();
    std::fs::create_dir_all(dir.path().join(".calepin/paper")).unwrap();
    std::fs::write(
        dir.path().join(".calepin/paper/results.json"),
        r#"{
  "schema": 1,
  "calepin_version": "test",
  "input": "paper.typ",
  "chunks": {
    "fig-demo": {
      "label": "fig-demo",
      "engine": "python",
      "status": "ok",
      "options": {
        "echo": false,
        "output": true,
        "results": "render",
        "warning": true,
        "message": true,
        "placeholder": true,
        "fig-width": "10%",
        "fig-height": null,
        "fig-align": "center",
        "fig-responsive": true,
        "fig-link": null,
        "fig-caption": null,
        "fig-cap-location": null,
        "fig-alt-text": null,
        "fig-subcaptions": null,
        "fig-layout-columns": null,
        "fig-layout-rows": null,
        "kind": null
      },
      "items": [
        {
          "type": "display",
          "data": {
            "image/svg+xml": {
              "path": "/.calepin/paper/figures/fig-demo.svg"
            }
          }
        }
      ]
    }
  }
}"#,
    )
    .unwrap();

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.svg");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#set page(width: 400pt, height: 200pt, margin: 0pt)

#calepin.chunk("python", label: "fig-demo", echo: false)[
`print("ignored")`
]
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--input", "calepin-results=/.calepin/paper/results.json"],
    );
    let svg = std::fs::read_to_string(output).unwrap();
    assert!(
        svg.contains(r#"width="40""#),
        "expected 10% of the 400pt page width, got:\n{svg}"
    );
}

#[test]
fn typst_query_emits_crossref_labels_for_array_label() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let input = dir.path().join("paper.typ");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.chunk("r", label: ("fig-x", "lst-y"))[```r
1+1
```]
"##,
    )
    .unwrap();

    let stdout = typst_query(dir.path(), &input, "<calepin-chunk>");
    assert!(stdout.contains(r#""crossref-labels""#), "{stdout}");
    assert!(stdout.contains(r#""fig-x""#), "{stdout}");
    assert!(stdout.contains(r#""lst-y""#), "{stdout}");
    // internal id is the primary (first) label
    assert!(stdout.contains(r#""label": "fig-x""#), "{stdout}");
}

#[test]
fn typst_query_emits_crossref_labels_for_string_label() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let input = dir.path().join("paper.typ");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.chunk("r", label: "fig-solo")[```r
1+1
```]
"##,
    )
    .unwrap();

    let stdout = typst_query(dir.path(), &input, "<calepin-chunk>");
    // a single string label produces a one-element crossref-labels list
    assert!(stdout.contains(r#""crossref-labels""#), "{stdout}");
    assert!(stdout.contains(r#""fig-solo""#), "{stdout}");
    assert!(stdout.contains(r#""label": "fig-solo""#), "{stdout}");
}

#[test]
fn typst_query_emits_crossref_labels_for_qmd_label() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let input = dir.path().join("paper.typ");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.chunk("r")[```r
#| label: fig-qmd
1+1
```]
"##,
    )
    .unwrap();

    let stdout = typst_query(dir.path(), &input, "<calepin-chunk>");
    assert!(stdout.contains(r#""crossref-labels""#), "{stdout}");
    assert!(stdout.contains(r#""fig-qmd""#), "{stdout}");
    assert!(stdout.contains(r#""label": "fig-qmd""#), "{stdout}");
}

#[test]
fn typst_query_emits_crossref_labels_for_trailing_fence_label_metadata() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let input = dir.path().join("paper.typ");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.chunk("r")[```r
1+1
``` #metadata((label: "fig-trailing")) <calepin-fence-label>]
"##,
    )
    .unwrap();

    let stdout = typst_query(dir.path(), &input, "<calepin-chunk>");
    assert!(stdout.contains(r#""crossref-labels""#), "{stdout}");
    assert!(stdout.contains(r#""fig-trailing""#), "{stdout}");
    assert!(stdout.contains(r#""label": "fig-trailing""#), "{stdout}");
}

#[test]
fn typst_compile_html_applies_default_figure_display_options_from_results() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let figures = dir.path().join(".calepin/paper/figures");
    std::fs::create_dir_all(&figures).unwrap();
    std::fs::write(
            figures.join("fig-demo.svg"),
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><rect width="120" height="80" fill="#88c0d0"/></svg>"##,
        )
        .unwrap();
    std::fs::create_dir_all(dir.path().join(".calepin/paper")).unwrap();
    std::fs::write(
        dir.path().join(".calepin/paper/results.json"),
        r#"{
  "schema": 1,
  "calepin_version": "test",
  "input": "paper.typ",
  "chunks": {
    "fig-demo": {
      "label": "fig-demo",
      "engine": "python",
      "status": "ok",
      "items": [
        {
          "type": "display",
          "data": {
            "image/svg+xml": {
              "path": "/.calepin/paper/figures/fig-demo.svg"
            }
          }
        }
      ]
    }
  }
}"#,
    )
    .unwrap();

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.html");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.chunk(
  "python",
  label: "fig-demo",
  echo: false,
  fig-caption: [HTML default sized figure],
)[`print("ignored")`]
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &[
            "--features",
            "html",
            "--input",
            "calepin-target=html",
            "--input",
            "calepin-results=/.calepin/paper/results.json",
        ],
    );
    let html = std::fs::read_to_string(output).unwrap();
    assert!(
        html.contains("width: 70%;"),
        "expected default display width in HTML output:\n{html}"
    );
    assert!(
        html.contains("margin-inline: auto;"),
        "expected centered default image in HTML output:\n{html}"
    );
}

// --- Deferred / relocated chunk output (#calepin.results) ---

fn typst_compile_output(
    root: &Path,
    input: &Path,
    output: &Path,
    args: &[&str],
) -> std::process::Output {
    typst_compile_command(root, input, output, args)
        .output()
        .unwrap()
}

/// Stored result for a chunk whose code is `STREAM_FIXTURE_SOURCE`. A plain
/// Typst preview only shows a result whose stored source matches the chunk.
const STREAM_FIXTURE_SOURCE: &str = r#"print("not executed by Typst")"#;

fn write_stream_results_at(path: &Path, input: &str, label: &str, text: &str) {
    let source = serde_json::to_string(STREAM_FIXTURE_SOURCE).unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        path,
        format!(
            r#"{{
  "schema": 1,
  "calepin_version": "test",
  "input": "{input}",
  "chunks": {{
    "{label}": {{
      "label": "{label}",
      "engine": "python",
      "source": {source},
      "status": "ok",
      "items": [
        {{ "type": "stream", "name": "stdout", "text": "{text}" }}
      ]
    }}
  }}
}}"#
        ),
    )
    .unwrap();
}

fn write_stream_results(dir: &Path, label: &str, text: &str) {
    write_stream_results_at(
        &dir.join(".calepin/paper/results.json"),
        "paper.typ",
        label,
        text,
    );
}

#[test]
fn typst_compile_root_facade_falls_back_to_active_notebook() {
    skip_if_no_typst!();
    if Command::new("pdftotext").arg("-v").output().is_err() {
        return;
    }

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let layout = crate::typst::testfixtures::layout(dir.path());
    write_stream_results(dir.path(), "greeting", "ACTIVE_RESULT_12345");
    write_notebook_binding(&layout, &["python".to_string()]).unwrap();
    publish_active_binding(&layout).unwrap();

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r##"#import "/.calepin/calepin.typ" as calepin
#show: calepin.document

#calepin.setup(echo: false, results: "verbatim")

```python
#| label: greeting
print("not executed by Typst")
```
"##,
    )
    .unwrap();

    typst_compile(dir.path(), &input, &output, &[]);
    let text = pdf_text(&output);
    assert!(text.contains("ACTIVE_RESULT_12345"), "{text}");
    assert!(!text.contains("not executed by Typst"), "{text}");
}

#[test]
fn typst_document_adapter_does_not_reprocess_explicit_chunk_body() {
    skip_if_no_typst!();
    if Command::new("pdftotext").arg("-v").output().is_err() {
        return;
    }

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let layout = crate::typst::testfixtures::layout(dir.path());
    write_stream_results(dir.path(), "greeting", "EXPLICIT_RESULT_12345");
    write_notebook_binding(&layout, &["python".to_string()]).unwrap();
    publish_active_binding(&layout).unwrap();

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r##"#import "/.calepin/calepin.typ" as calepin
#show: calepin.document

#calepin.chunk("python", label: "greeting", echo: false)[```python
print("not executed by Typst")
```]
"##,
    )
    .unwrap();

    typst_compile(dir.path(), &input, &output, &[]);
    let text = pdf_text(&output);
    assert!(text.contains("EXPLICIT_RESULT_12345"), "{text}");
    assert!(!text.contains("not executed by Typst"), "{text}");
}

#[test]
fn typst_compile_sys_inputs_override_active_notebook() {
    skip_if_no_typst!();
    if Command::new("pdftotext").arg("-v").output().is_err() {
        return;
    }

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let layout = crate::typst::testfixtures::layout(dir.path());
    write_stream_results(dir.path(), "greeting", "ACTIVE_RESULT_12345");
    write_notebook_binding(&layout, &["python".to_string()]).unwrap();
    publish_active_binding(&layout).unwrap();
    write_stream_results_at(
        &dir.path().join(".calepin/injected/results.json"),
        "injected.typ",
        "greeting",
        "INJECTED_RESULT_67890",
    );

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r##"#import "/.calepin/calepin.typ" as calepin

#calepin.chunk("python", label: "greeting", echo: false)[`print("not executed by Typst")`]
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--input", "calepin-results=/.calepin/injected/results.json"],
    );
    let text = pdf_text(&output);
    assert!(text.contains("INJECTED_RESULT_67890"), "{text}");
    assert!(!text.contains("ACTIVE_RESULT_12345"), "{text}");
}

#[test]
fn typst_compile_notebook_facade_ignores_different_active_notebook() {
    skip_if_no_typst!();
    if Command::new("pdftotext").arg("-v").output().is_err() {
        return;
    }

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    let paper_input = dir.path().join("paper.typ");
    let other_input = dir.path().join("other.typ");
    std::fs::write(&paper_input, "").unwrap();
    std::fs::write(&other_input, "").unwrap();
    let paper = crate::typst::paths::resolve_layout(&paper_input, Some(dir.path())).unwrap();
    let other = crate::typst::paths::resolve_layout(&other_input, Some(dir.path())).unwrap();
    write_runtime(dir.path()).unwrap();
    write_stream_results_at(
        &paper.results_path,
        "paper.typ",
        "greeting",
        "ACTIVE_RESULT_12345",
    );
    write_stream_results_at(
        &other.results_path,
        "other.typ",
        "greeting",
        "BOUND_RESULT_67890",
    );
    write_notebook_binding(&paper, &["python".to_string()]).unwrap();
    write_notebook_binding(&other, &["python".to_string()]).unwrap();
    publish_active_binding(&paper).unwrap();

    let output = dir.path().join("other.pdf");
    std::fs::write(
        &other_input,
        r##"#import "/.calepin/other/calepin.typ" as calepin
#show: calepin.document

#calepin.setup(echo: false, results: "verbatim")

```python
#| label: greeting
print("not executed by Typst")
```
"##,
    )
    .unwrap();

    typst_compile(dir.path(), &other_input, &output, &[]);
    let text = pdf_text(&output);
    assert!(text.contains("BOUND_RESULT_67890"), "{text}");
    assert!(!text.contains("ACTIVE_RESULT_12345"), "{text}");
}

fn write_figure_results(dir: &Path, label: &str) {
    write_figure_results_with_options(dir, label, "");
}

/// Writes a `results.json` figure item whose sole representation is `mime`,
/// with the figure file at `figures/<label>.<ext>` holding `bytes`. Used to
/// exercise figure formats besides SVG (the default `write_figure_results`
/// fixture), such as JPEG or PDF.
fn write_figure_results_with_mime(dir: &Path, label: &str, mime: &str, ext: &str, bytes: &[u8]) {
    let figures = dir.join(".calepin/paper/figures");
    std::fs::create_dir_all(&figures).unwrap();
    std::fs::write(figures.join(format!("{label}.{ext}")), bytes).unwrap();
    std::fs::create_dir_all(dir.join(".calepin/paper")).unwrap();
    std::fs::write(
        dir.join(".calepin/paper/results.json"),
        format!(
            r#"{{
  "schema": 1,
  "calepin_version": "test",
  "input": "paper.typ",
  "chunks": {{
    "{label}": {{
      "label": "{label}",
      "engine": "python",
      "status": "ok",
      "crossref-labels": [{{ "kind": "fig", "name": "{label}" }}],
      "items": [
        {{ "type": "display", "data": {{ "{mime}": {{ "path": "/.calepin/paper/figures/{label}.{ext}" }} }} }}
      ]
    }}
  }}
}}"#
        ),
    )
    .unwrap();
}

/// A minimal but valid single-page PDF, small enough to embed inline in a
/// test. Typst's `image()` must be able to decode this for the paged-target
/// PDF figure test to mean anything.
const MINIMAL_PDF_BYTES: &[u8] = b"%PDF-1.4
1 0 obj
<< /Type /Catalog /Pages 2 0 R >>
endobj
2 0 obj
<< /Type /Pages /Kids [3 0 R] /Count 1 >>
endobj
3 0 obj
<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] >>
endobj
xref
0 4
0000000000 65535 f
0000000009 00000 n
0000000058 00000 n
0000000115 00000 n
trailer
<< /Size 4 /Root 1 0 R >>
startxref
190
%%EOF";

fn write_figure_results_with_options(dir: &Path, label: &str, options: &str) {
    let figures = dir.join(".calepin/paper/figures");
    std::fs::create_dir_all(&figures).unwrap();
    std::fs::write(
        figures.join(format!("{label}.svg")),
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><rect width="120" height="80" fill="#88c0d0"/></svg>"##,
    )
    .unwrap();
    std::fs::create_dir_all(dir.join(".calepin/paper")).unwrap();
    std::fs::write(
        dir.join(".calepin/paper/results.json"),
        format!(
            r#"{{
  "schema": 1,
  "calepin_version": "test",
  "input": "paper.typ",
  "chunks": {{
    "{label}": {{
      "label": "{label}",
      "engine": "python",
      "status": "ok",
      {options}
      "crossref-labels": [{{ "kind": "fig", "name": "{label}" }}],
      "items": [
        {{ "type": "display", "data": {{ "image/svg+xml": {{ "path": "/.calepin/paper/figures/{label}.svg" }} }} }}
      ]
    }}
  }}
}}"#
        ),
    )
    .unwrap();
}

const RELOCATE_RESULTS_INPUT: &str = "calepin-results=/.calepin/paper/results.json";

#[test]
fn typst_compile_pdf_ua_relocated_figure_preserves_stored_alt_text() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    write_figure_results_with_options(
        dir.path(),
        "fig-efficiency",
        r#""options": {
        "fig-alt-text": "Fuel efficiency versus horsepower by transmission type"
      },"#,
    );

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"
#set document(title: [Accessible computed figure])

#calepin.chunk("python", label: "fig-efficiency", echo: false, results: "hide")[`
pass
`]

#calepin.results("fig-efficiency")
"##,
    )
    .unwrap();

    // The alt text exists only in results.json, matching a `fig-alt-text`
    // option parsed from a fenced chunk header. PDF/UA compilation proves the
    // relocated image received it.
    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--input", RELOCATE_RESULTS_INPUT, "--pdf-standard", "ua-1"],
    );
}

#[test]
fn typst_compile_paged_grid_accepts_stored_string_track_sizes() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let figures = dir.path().join(".calepin/paper/figures");
    std::fs::create_dir_all(&figures).unwrap();
    for name in ["fig-panels.svg", "fig-panels-2.svg"] {
        std::fs::write(
            figures.join(name),
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><rect width="120" height="80" fill="#88c0d0"/></svg>"##,
        )
        .unwrap();
    }
    std::fs::write(
        dir.path().join(".calepin/paper/results.json"),
        r#"{
  "schema": 1,
  "calepin_version": "test",
  "input": "paper.typ",
  "chunks": {
    "fig-panels": {
      "label": "fig-panels",
      "engine": "python",
      "status": "ok",
      "options": {
        "fig-layout-columns": ["1fr", "1fr"],
        "fig-alt-text": "Two panels"
      },
      "items": [
        { "type": "display", "data": { "image/svg+xml": { "path": "/.calepin/paper/figures/fig-panels.svg" } } },
        { "type": "display", "data": { "image/svg+xml": { "path": "/.calepin/paper/figures/fig-panels-2.svg" } } }
      ]
    }
  }
}"#,
    )
    .unwrap();

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"
#set document(title: [Panel layout])

= Panels

#calepin.chunk("python", label: "fig-panels", echo: false)[`
pass
`]
"##,
    )
    .unwrap();

    // Track sizes written by a `#|` header serialize as strings. Paged output
    // needs them converted back to Typst lengths before `grid` sees them.
    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--input", RELOCATE_RESULTS_INPUT, "--pdf-standard", "ua-1"],
    );
}

#[test]
fn typst_compile_pdf_ua_table_figure_uses_stored_alt_text() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    std::fs::create_dir_all(dir.path().join(".calepin/paper")).unwrap();
    std::fs::write(
        dir.path().join(".calepin/paper/results.json"),
        r#"{
  "schema": 1,
  "calepin_version": "test",
  "input": "paper.typ",
  "chunks": {
    "tbl-summary": {
      "label": "tbl-summary",
      "engine": "python",
      "status": "ok",
      "options": {
        "tbl-caption": "First rows",
        "fig-alt-text": "Table of the first rows of the data set"
      },
      "crossref-labels": [{ "kind": "tbl", "name": "tbl-summary" }],
      "items": [
        { "type": "stream", "text": "a b\n1 2\n" }
      ]
    }
  }
}"#,
    )
    .unwrap();

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"
#set document(title: [Accessible table])

= Table

#calepin.chunk("python", label: "tbl-summary", echo: false)[`
pass
`]
"##,
    )
    .unwrap();

    // A `tbl-` figure wraps printed output rather than an image, so strict
    // PDF/UA needs the stored alt text to reach the figure itself.
    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--input", RELOCATE_RESULTS_INPUT, "--pdf-standard", "ua-1"],
    );
}

fn assert_relocated_typst_result(
    source: &str,
    result: &str,
    hidden_marker: &str,
    visible_marker: &str,
) {
    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    write_stream_results(dir.path(), "greeting", result);

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(&input, source).unwrap();
    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--input", RELOCATE_RESULTS_INPUT],
    );

    let extracted = pdf_text(&output);
    assert!(extracted.contains(visible_marker), "{extracted}");
    assert!(
        !extracted.contains(hidden_marker),
        "expected Typst evaluation for relocated output: {extracted}"
    );
}

#[test]
fn typst_compile_relocates_hidden_chunk_output_once() {
    skip_if_no_typst!();
    if Command::new("pdftotext").arg("-v").output().is_err() {
        return;
    }

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    write_stream_results(dir.path(), "greeting", "RELOCATED_12345");

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.chunk("python", label: "greeting", echo: false, results: "hide")[`
pass
`]

Body text before relocation.

#calepin.results("greeting")
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--input", RELOCATE_RESULTS_INPUT],
    );
    let extracted = pdf_text(&output);
    let count = extracted.matches("RELOCATED_12345").count();
    assert_eq!(
        count, 1,
        "expected relocated output exactly once: {extracted}"
    );
}

#[test]
fn typst_compile_relocated_hidden_output_uses_setup_result_mode() {
    skip_if_no_typst!();
    if Command::new("pdftotext").arg("-v").output().is_err() {
        return;
    }

    assert_relocated_typst_result(
        r##"#import ".calepin/calepin.typ"

#calepin.setup(echo: false, results: "typst")

#calepin.chunk("python", label: "greeting", results: "hide")[`
pass
`]

#calepin.results("greeting")
"##,
        "#hide[SETUP_LITERAL_12345]SETUP_VISIBLE_12345",
        "SETUP_LITERAL_12345",
        "SETUP_VISIBLE_12345",
    );
}

#[test]
fn typst_compile_relocated_output_accepts_with_result_override() {
    skip_if_no_typst!();
    if Command::new("pdftotext").arg("-v").output().is_err() {
        return;
    }

    assert_relocated_typst_result(
        r##"#import ".calepin/calepin.typ"

#calepin.setup(echo: false, results: "render")

#calepin.chunk("python", label: "greeting", results: "hide")[`
pass
`]

#let typst-results = calepin.results.with(results: "typst")
#typst-results("greeting")
"##,
        "#hide[WITH_LITERAL_12345]WITH_VISIBLE_12345",
        "WITH_LITERAL_12345",
        "WITH_VISIBLE_12345",
    );
}

#[test]
fn typst_compile_relocation_overrides_display_options() {
    skip_if_no_typst!();
    if Command::new("pdftotext").arg("-v").output().is_err() {
        return;
    }

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    write_figure_results(dir.path(), "plot");

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.setup(echo: false)

#calepin.chunk("python", label: "plot", results: "hide")[`
pass
`]

#calepin.results("plot", fig-caption: "RELOCATED_CAPTION_12345")
"##,
    )
    .unwrap();
    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--input", RELOCATE_RESULTS_INPUT],
    );

    let extracted = pdf_text(&output);
    assert!(extracted.contains("RELOCATED_CAPTION_12345"), "{extracted}");
}

#[test]
fn typst_compile_relocation_rejects_execution_options() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    write_stream_results(dir.path(), "greeting", "hello");

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.chunk("python", label: "greeting", results: "hide")[`
pass
`]

#calepin.results("greeting", eval: false)
"##,
    )
    .unwrap();

    let result = typst_compile_output(
        dir.path(),
        &input,
        &output,
        &["--input", RELOCATE_RESULTS_INPUT],
    );
    assert!(!result.status.success());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        stderr.contains("`eval` cannot be overridden here"),
        "{stderr}"
    );
}

#[test]
fn typst_compile_hidden_chunk_without_relocation_suppresses_output() {
    skip_if_no_typst!();
    if Command::new("pdftotext").arg("-v").output().is_err() {
        return;
    }

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    write_stream_results(dir.path(), "greeting", "SUPPRESSED_12345");

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.chunk("python", label: "greeting", echo: false, results: "hide")[`
pass
`]

Nothing should appear from the chunk.
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--input", RELOCATE_RESULTS_INPUT],
    );
    let extracted = pdf_text(&output);
    assert!(
        !extracted.contains("SUPPRESSED_12345"),
        "hidden chunk output should not appear inline: {extracted}"
    );
}

#[test]
fn typst_compile_hidden_results_alias_suppresses_inline_output() {
    skip_if_no_typst!();
    if Command::new("pdftotext").arg("-v").output().is_err() {
        return;
    }

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    write_stream_results(dir.path(), "greeting", "ALIAS_12345");

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.chunk("python", label: "greeting", echo: true, results: "hidden")[`
pass
`]

The result appears only at the relocation:

#calepin.results("greeting")
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--input", RELOCATE_RESULTS_INPUT],
    );
    let extracted = pdf_text(&output);
    let count = extracted.matches("ALIAS_12345").count();
    assert_eq!(count, 1, "expected relocated output once: {extracted}");
    assert!(
        extracted.contains("pass"),
        "expected visible source: {extracted}"
    );
}

#[test]
fn typst_compile_relocates_output_twice() {
    skip_if_no_typst!();
    if Command::new("pdftotext").arg("-v").output().is_err() {
        return;
    }

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    write_stream_results(dir.path(), "greeting", "TWICE_12345");

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.chunk("python", label: "greeting", echo: false, results: "hide")[`
pass
`]

First copy:

#calepin.results("greeting")

Second copy:

#calepin.results("greeting")
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--input", RELOCATE_RESULTS_INPUT],
    );
    let extracted = pdf_text(&output);
    let count = extracted.matches("TWICE_12345").count();
    assert_eq!(count, 2, "expected relocated output twice: {extracted}");
}

#[test]
fn typst_compile_relocation_before_chunk_renders() {
    skip_if_no_typst!();
    if Command::new("pdftotext").arg("-v").output().is_err() {
        return;
    }

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    write_stream_results(dir.path(), "greeting", "FORWARD_12345");

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

The output is shown here, before the chunk is defined:

#calepin.results("greeting")

#calepin.chunk("python", label: "greeting", echo: false, results: "hide")[`
pass
`]
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--input", RELOCATE_RESULTS_INPUT],
    );
    let extracted = pdf_text(&output);
    let count = extracted.matches("FORWARD_12345").count();
    assert_eq!(
        count, 1,
        "forward reference should render the output once: {extracted}"
    );
}

#[test]
fn typst_compile_relocated_hidden_figure_resolves_crossref() {
    skip_if_no_typst!();
    if Command::new("pdftotext").arg("-v").output().is_err() {
        return;
    }

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    write_figure_results(dir.path(), "fig-plot");

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.chunk("python", label: "fig-plot", echo: false, results: "hide", fig-caption: [Relocated plot caption])[`
pass
`]

See @fig-plot for details.

#calepin.results("fig-plot")
"##,
    )
    .unwrap();

    // Compile succeeds only if @fig-plot resolves to the relocated figure.
    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--input", RELOCATE_RESULTS_INPUT],
    );
    let extracted = pdf_text(&output);
    assert!(
        extracted.contains("Relocated plot caption"),
        "expected the relocated figure caption: {extracted}"
    );
    assert!(
        extracted.contains("Figure"),
        "expected @fig-plot to resolve to a figure reference: {extracted}"
    );
}

#[test]
fn typst_compile_referencing_figure_shown_in_two_places_errors() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    write_figure_results(dir.path(), "fig-plot");

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    // The hidden figure is printed in two places, so its anchor is defined
    // twice; referencing it is ambiguous and Typst reports it directly.
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.chunk("python", label: "fig-plot", echo: false, results: "hide")[`
pass
`]

See @fig-plot.

#calepin.results("fig-plot")

#calepin.results("fig-plot")
"##,
    )
    .unwrap();

    let result = typst_compile_output(
        dir.path(),
        &input,
        &output,
        &["--input", RELOCATE_RESULTS_INPUT],
    );
    assert!(!result.status.success(), "expected a duplicate-label error");
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        stderr.contains("occurs multiple times"),
        "expected Typst's duplicate-label error, got: {stderr}"
    );
}

#[test]
fn typst_compile_hidden_figure_relocated_twice_unreferenced_ok() {
    skip_if_no_typst!();
    if Command::new("pdftotext").arg("-v").output().is_err() {
        return;
    }

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    write_figure_results(dir.path(), "fig-plot");

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    // The figure is printed in two places but never referenced, so the repeated
    // anchor is harmless and the document compiles.
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.chunk("python", label: "fig-plot", echo: false, results: "hide", fig-caption: [Repeated caption])[`
pass
`]

#calepin.results("fig-plot")

#calepin.results("fig-plot")
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--input", RELOCATE_RESULTS_INPUT],
    );
    let extracted = pdf_text(&output);
    let count = extracted.matches("Repeated caption").count();
    assert_eq!(count, 2, "expected the figure rendered twice: {extracted}");
}

#[test]
fn typst_compile_relocation_unknown_label_errors() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    write_stream_results(dir.path(), "greeting", "IGNORED");

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.results("does-not-exist")
"##,
    )
    .unwrap();

    let result = typst_compile_output(
        dir.path(),
        &input,
        &output,
        &["--input", RELOCATE_RESULTS_INPUT],
    );
    assert!(!result.status.success(), "expected a missing-label error");
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        stderr.contains("does-not-exist"),
        "expected the missing label in the error: {stderr}"
    );
}

#[test]
fn typst_compile_chunk_rejects_unknown_named_argument() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    // A misspelled option (`ehco` for `echo`) must not be silently dropped: it
    // has to fail loudly rather than rendering as if the option had never been
    // given.
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.chunk("python", ehco: false)[`
pass
`]
"##,
    )
    .unwrap();

    let result = typst_compile_output(dir.path(), &input, &output, &[]);
    assert!(
        !result.status.success(),
        "expected an unsupported-argument error"
    );
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(
        stderr.contains("ehco"),
        "expected the bad key named in the error: {stderr}"
    );
}

#[test]
fn typst_compile_html_relocates_hidden_chunk_with_stored_options() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    std::fs::create_dir_all(dir.path().join(".calepin/paper")).unwrap();
    // Realistic results.json: the chunk's stored options carry results: "hide",
    // which the HTML merge path re-reads. The relocation must still show it.
    std::fs::write(
        dir.path().join(".calepin/paper/results.json"),
        r#"{
  "schema": 1,
  "calepin_version": "test",
  "input": "paper.typ",
  "chunks": {
    "greeting": {
      "label": "greeting",
      "engine": "python",
      "status": "ok",
      "options": {
        "echo": false, "output": true, "results": "hide", "warning": true,
        "message": true, "placeholder": true, "fig-width": null, "fig-height": null,
        "fig-align": null, "fig-responsive": null, "fig-link": null, "fig-caption": null,
        "fig-cap-location": null, "fig-alt-text": null, "fig-subcaptions": null,
        "fig-layout-columns": null, "fig-layout-rows": null, "kind": null
      },
      "items": [
        { "type": "stream", "name": "stdout", "text": "HTMLRELOCATE_12345" }
      ]
    }
  }
}"#,
    )
    .unwrap();

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.html");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.chunk("python", label: "greeting", echo: false, results: "hide")[`
pass
`]

#calepin.results("greeting")
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &[
            "--features",
            "html",
            "--input",
            "calepin-target=html",
            "--input",
            RELOCATE_RESULTS_INPUT,
        ],
    );
    let html = std::fs::read_to_string(output).unwrap();
    let count = html.matches("HTMLRELOCATE_12345").count();
    assert_eq!(count, 1, "expected relocated output once in HTML:\n{html}");
}

#[test]
fn typst_compile_html_jpeg_figure_renders_img_tag() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    // The HTML target writes a plain `<img src=...>` tag rather than decoding
    // the bytes itself, so a placeholder JPEG payload is enough here.
    write_figure_results_with_mime(
        dir.path(),
        "fig-photo",
        "image/jpeg",
        "jpg",
        b"not-a-real-jpeg",
    );

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.html");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.chunk("python", label: "fig-photo", echo: false)[`
pass
`]

@fig-photo
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &[
            "--features",
            "html",
            "--input",
            "calepin-target=html",
            "--input",
            RELOCATE_RESULTS_INPUT,
        ],
    );
    let html = std::fs::read_to_string(output).unwrap();
    assert!(
        html.contains("fig-photo.jpg"),
        "expected an <img> tag referencing the jpeg figure: {html}"
    );
}

#[test]
fn typst_compile_html_pdf_figure_errors_with_clear_message() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    write_figure_results_with_mime(
        dir.path(),
        "fig-report",
        "application/pdf",
        "pdf",
        MINIMAL_PDF_BYTES,
    );

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.html");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.chunk("python", label: "fig-report", echo: false)[`
pass
`]

@fig-report
"##,
    )
    .unwrap();

    let result = typst_compile_output(
        dir.path(),
        &input,
        &output,
        &[
            "--features",
            "html",
            "--input",
            "calepin-target=html",
            "--input",
            RELOCATE_RESULTS_INPUT,
        ],
    );
    assert!(
        !result.status.success(),
        "expected a clear error instead of silently dropping the PDF figure"
    );
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(stderr.contains("fig-report"), "{stderr}");
    assert!(
        stderr.to_lowercase().contains("pdf"),
        "expected the error to name the PDF format: {stderr}"
    );
    assert!(
        stderr.to_lowercase().contains("html"),
        "expected the error to name the HTML target: {stderr}"
    );
}

#[test]
fn typst_compile_paged_pdf_figure_renders() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    write_figure_results_with_mime(
        dir.path(),
        "fig-report",
        "application/pdf",
        "pdf",
        MINIMAL_PDF_BYTES,
    );

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.chunk("python", label: "fig-report", echo: false)[`
pass
`]

@fig-report
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--input", RELOCATE_RESULTS_INPUT],
    );
    assert!(output.is_file());
}

#[test]
fn typst_compile_html_sidenote_links_marker_to_note() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.html");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

Text#calepin.elements.sidenote[A margin remark.] continues.
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--features", "html", "--input", "calepin-target=html"],
    );
    let html = std::fs::read_to_string(output).unwrap();
    assert!(
        html.contains("A margin remark."),
        "expected the note body in HTML output:\n{html}"
    );
    assert!(
        html.contains("doc-noteref"),
        "expected a doc-noteref marker:\n{html}"
    );
    assert!(
        html.contains("calepin-sidenote"),
        "expected a calepin-sidenote class token:\n{html}"
    );
    assert!(
        html.contains("calepin-sidenote-numbered"),
        "expected numbered sidenote styling:\n{html}"
    );
    assert!(
        html.contains("data-sidenote-number"),
        "expected numbered sidenote metadata:\n{html}"
    );
    // Marker and note are associated by a shared id.
    assert!(
        html.contains("#sn-1") && (html.contains("id=sn-1") || html.contains(r#"id="sn-1""#)),
        "expected the marker href to target the note id:\n{html}"
    );
}

#[test]
fn typst_compile_html_sidenote_unnumbered_emits_calepin_sidenote() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.html");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

Text#calepin.elements.sidenote(numbering: none)[An unnumbered aside.] ends.
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--features", "html", "--input", "calepin-target=html"],
    );
    let html = std::fs::read_to_string(output).unwrap();
    assert!(
        html.contains("An unnumbered aside."),
        "expected the note body in HTML output:\n{html}"
    );
    assert!(
        html.contains("calepin-sidenote"),
        "expected a calepin-sidenote class token:\n{html}"
    );
    assert!(
        html.contains("calepin-sidenote-unnumbered"),
        "expected unnumbered sidenote styling:\n{html}"
    );
    assert!(
        !html.contains("doc-noteref"),
        "an unnumbered note should not emit a marker:\n{html}"
    );
}

#[test]
fn typst_compile_html_sidefigure_emits_calepin_sidefigure_with_caption() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.html");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.elements.sidefigure(caption: [A side caption.])[
  #html.elem("img", attrs: (src: "fig.png", alt: "demo"))
]
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--features", "html", "--input", "calepin-target=html"],
    );
    let html = std::fs::read_to_string(output).unwrap();
    assert!(
        html.contains("class=calepin-sidefigure") || html.contains(r#"class="calepin-sidefigure""#),
        "expected a calepin-sidefigure container:\n{html}"
    );
    assert!(
        html.contains("<figure"),
        "expected a figure element:\n{html}"
    );
    assert!(
        html.contains("<figcaption"),
        "expected a figcaption:\n{html}"
    );
    assert!(
        html.contains("A side caption."),
        "expected the caption text:\n{html}"
    );
}

#[test]
fn typst_query_paged_sidenote_falls_back_to_footnote() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();

    let input = dir.path().join("paper.typ");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

Body text#calepin.elements.sidenote[A footnote fallback remark.] here.
"##,
    )
    .unwrap();

    let json = typst_query_with_inputs(
        dir.path(),
        &input,
        "footnote",
        &["calepin-mode=render", "calepin-target=paged"],
    );
    assert!(
        json.contains("A footnote fallback remark."),
        "expected the paged sidenote to fall back to a footnote:\n{json}"
    );
}

#[test]
fn typst_query_paged_sidenote_uses_installed_margin_impl() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();

    let input = dir.path().join("paper.typ");
    // A theme installs its own margin placement; the element must use it
    // instead of the default footnote fallback.
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.elements.set-margin-impl(note: (body, numbering: auto, side: auto) => [#metadata("MARGIN_IMPL_USED")<margin-probe> #body])

Body#calepin.elements.sidenote[a remark] here.
"##,
    )
    .unwrap();

    let json = typst_query_with_inputs(
        dir.path(),
        &input,
        "<margin-probe>",
        &["calepin-mode=render", "calepin-target=paged"],
    );
    assert!(
        json.contains("MARGIN_IMPL_USED"),
        "expected the installed margin implementation to be used:\n{json}"
    );
}

#[test]
fn typst_query_margin_elements_pass_body_through_in_query_mode() {
    skip_if_no_typst!();

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();

    let input = dir.path().join("paper.typ");
    // In the query pass the elements must be transparent so chunk metadata
    // inside a margin element is still extracted.
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

Body#calepin.elements.sidenote[#metadata("INSIDE_NOTE")<note-probe>] and
#calepin.elements.sidefigure[#metadata("INSIDE_FIGURE")<figure-probe>].
"##,
    )
    .unwrap();

    let note = typst_query(dir.path(), &input, "<note-probe>");
    assert!(
        note.contains("INSIDE_NOTE"),
        "expected the sidenote body to pass through in query mode:\n{note}"
    );
    let figure = typst_query(dir.path(), &input, "<figure-probe>");
    assert!(
        figure.contains("INSIDE_FIGURE"),
        "expected the sidefigure body to pass through in query mode:\n{figure}"
    );
}

/// Results holding two source segments, each followed by the output it
/// produced: what an engine that segments its source (R, Python) reports.
fn write_segmented_results(dir: &Path, label: &str, options: &str) {
    let path = dir.join(".calepin/paper/results.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        format!(
            r#"{{
  "schema": 2,
  "calepin_version": "test",
  "input": "paper.typ",
  "chunks": {{
    "{label}": {{
      "label": "{label}",
      "engine": "python",
      "source": "SEGONE_12345\nSEGTWO_12345",
      "status": "ok",
      "options": {{ {options} }},
      "items": [
        {{ "type": "source", "text": "SEGONE_12345" }},
        {{ "type": "stream", "name": "stdout", "text": "OUTONE_12345" }},
        {{ "type": "source", "text": "SEGTWO_12345" }},
        {{ "type": "stream", "name": "stdout", "text": "OUTTWO_12345" }}
      ]
    }}
  }}
}}"#
        ),
    )
    .unwrap();
}

fn marker_order(text: &str, markers: &[&str]) -> Vec<usize> {
    markers
        .iter()
        .map(|marker| {
            text.find(marker)
                .unwrap_or_else(|| panic!("missing `{marker}` in:\n{text}"))
        })
        .collect()
}

fn compile_segmented(label_options: &str, chunk_args: &str) -> String {
    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    write_segmented_results(dir.path(), "segments", label_options);

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        format!(
            r##"#import "/.calepin/calepin.typ" as calepin
#show: calepin.document

#calepin.chunk("python", label: "segments"{chunk_args})[```python
SEGONE_12345
SEGTWO_12345
```]
"##
        ),
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--input", RELOCATE_RESULTS_INPUT],
    );
    pdf_text(&output)
}

#[test]
fn typst_compile_shows_each_source_segment_above_its_own_output() {
    skip_if_no_typst!();
    if Command::new("pdftotext").arg("-v").output().is_err() {
        return;
    }

    let extracted = compile_segmented(r#""echo": true"#, "");
    let order = marker_order(
        &extracted,
        &[
            "SEGONE_12345",
            "OUTONE_12345",
            "SEGTWO_12345",
            "OUTTWO_12345",
        ],
    );
    let mut sorted = order.clone();
    sorted.sort_unstable();
    assert_eq!(order, sorted, "expected interleaved order:\n{extracted}");
}

#[test]
fn typst_compile_results_location_chunk_collects_output_after_the_source() {
    skip_if_no_typst!();
    if Command::new("pdftotext").arg("-v").output().is_err() {
        return;
    }

    // The location comes from the stored chunk options, the path a fenced
    // chunk's `#| results-location:` header takes.
    let extracted = compile_segmented(r#""echo": true, "results-location": "chunk""#, "");
    let order = marker_order(
        &extracted,
        &[
            "SEGONE_12345",
            "SEGTWO_12345",
            "OUTONE_12345",
            "OUTTWO_12345",
        ],
    );
    let mut sorted = order.clone();
    sorted.sort_unstable();
    assert_eq!(order, sorted, "expected batched order:\n{extracted}");
}

#[test]
fn typst_compile_relocated_output_carries_no_source_segments() {
    skip_if_no_typst!();
    if Command::new("pdftotext").arg("-v").output().is_err() {
        return;
    }

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    write_segmented_results(
        dir.path(),
        "segments",
        r#""echo": false, "results": "hide""#,
    );

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r##"#import "/.calepin/calepin.typ" as calepin
#show: calepin.document

#calepin.chunk("python", label: "segments", echo: false, results: "hide")[`
pass
`]

#calepin.results("segments")
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--input", RELOCATE_RESULTS_INPUT],
    );
    let extracted = pdf_text(&output);
    assert!(
        extracted.contains("OUTONE_12345") && extracted.contains("OUTTWO_12345"),
        "expected relocated output:\n{extracted}"
    );
    assert!(
        !extracted.contains("SEGONE_12345"),
        "relocated output should not echo source segments:\n{extracted}"
    );
}

#[test]
fn typst_compile_echoes_whole_source_when_segments_do_not_cover_it() {
    skip_if_no_typst!();
    if Command::new("pdftotext").arg("-v").output().is_err() {
        return;
    }

    let dir = tempdir_in_manifest("calepin-runtime-test-");
    write_runtime(dir.path()).unwrap();
    let path = dir.path().join(".calepin/paper/results.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    // An engine stops reporting source at the statement that raised, so the
    // segments here cover less than the chunk holds.
    std::fs::write(
        &path,
        r#"{
  "schema": 2,
  "calepin_version": "test",
  "input": "paper.typ",
  "chunks": {
    "segments": {
      "label": "segments",
      "engine": "python",
      "source": "SEGONE_12345\nSEGTWO_12345\nSEGTHREE_12345",
      "status": "error",
      "options": { "echo": true },
      "items": [
        { "type": "source", "text": "SEGONE_12345" },
        { "type": "stream", "name": "stdout", "text": "OUTONE_12345" },
        { "type": "source", "text": "SEGTWO_12345" },
        { "type": "error", "name": "error", "message": "BOOM_12345" }
      ]
    }
  }
}"#,
    )
    .unwrap();

    let input = dir.path().join("paper.typ");
    let output = dir.path().join("paper.pdf");
    std::fs::write(
        &input,
        r##"#import "/.calepin/calepin.typ" as calepin
#show: calepin.document

#calepin.chunk("python", label: "segments")[```python
SEGONE_12345
SEGTWO_12345
SEGTHREE_12345
```]
"##,
    )
    .unwrap();

    typst_compile(
        dir.path(),
        &input,
        &output,
        &["--input", RELOCATE_RESULTS_INPUT],
    );
    let extracted = pdf_text(&output);
    assert!(
        extracted.contains("SEGTHREE_12345"),
        "expected the whole stored source to be echoed:\n{extracted}"
    );
    let order = marker_order(&extracted, &["SEGTHREE_12345", "OUTONE_12345"]);
    assert!(
        order[0] < order[1],
        "expected the source ahead of the output:\n{extracted}"
    );
}
