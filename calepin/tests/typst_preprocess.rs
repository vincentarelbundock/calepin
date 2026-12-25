use std::path::Path;
use std::process::Command;

// calepin has no library target for this integration test binary to depend
// on, so the tool-skip helper is shared by including its source directly
// rather than importing it as a crate. See that file's doc comment for what
// CALEPIN_TEST_REQUIRE_TOOLS does.
#[path = "../src/utils/testtools.rs"]
mod testtools;

fn calepin_bin() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_calepin"))
}

fn has_command(command: &str) -> bool {
    testtools::command_available(command)
}

fn cell<'a>(record: &'a serde_json::Value, label: &str) -> &'a serde_json::Value {
    record["cells"]
        .as_array()
        .unwrap()
        .iter()
        .find(|cell| cell["metadata"]["calepin"]["label"] == label)
        .unwrap()
}

fn has_pdftotext() -> bool {
    let available = Command::new("pdftotext")
        .arg("-v")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false);
    testtools::require(available, "pdftotext")
}

fn has_python_module(module: &str) -> bool {
    let code = format!("import {module}");
    let available = Command::new("python3")
        .args(["-c", &code])
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false);
    testtools::require(available, &format!("python3 module `{module}`"))
}

#[test]
fn academic_website_scaffold_builds_blog_with_local_thumbnail() {
    if !has_command("typst") || !has_command("Rscript") {
        return;
    }

    let dir = typst_accessible_tempdir();
    let create = Command::new(calepin_bin())
        .args(["new", "website", "site", "--theme", "academic"])
        .current_dir(dir.path())
        .output()
        .expect("failed to create academic website scaffold");
    assert!(
        create.status.success(),
        "website scaffold creation failed:\n{}",
        String::from_utf8_lossy(&create.stderr)
    );

    let site = dir.path().join("site");
    assert!(
        site.join("assets/flowers_01.jpg").is_file(),
        "academic scaffold should include its local listing thumbnail"
    );

    let build = Command::new(calepin_bin())
        .args(["compile", "site", "--format", "html", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to build academic website scaffold");
    assert!(
        build.status.success(),
        "website build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert!(
        site.join("blog.html").is_file(),
        "website build should produce blog.html"
    );
}

#[test]
fn website_pages_inline_generated_figures_at_every_depth() {
    if !has_command("typst") || !has_command("Rscript") {
        return;
    }

    let dir = typst_accessible_tempdir();
    let site = dir.path().join("site");
    std::fs::create_dir_all(site.join("guide")).unwrap();
    std::fs::write(site.join("calepin.toml"), "title = \"Figures\"\n").unwrap();
    let page = r##"#import "/.calepin/calepin.typ" as calepin

#calepin.setup(echo: false, eval: true)

#calepin.chunk("r")[```
plot(1:3)
```]
"##;
    std::fs::write(site.join("index.typ"), page).unwrap();
    std::fs::write(site.join("guide/writing.typ"), page).unwrap();

    let build = Command::new(calepin_bin())
        .args(["compile", "site", "out", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to build website");
    assert!(
        build.status.success(),
        "website build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );

    for page in ["index.html", "guide/writing.html"] {
        let html = std::fs::read_to_string(dir.path().join("out").join(page)).unwrap();
        assert!(
            html.contains("data:image/svg+xml;base64,"),
            "{page} should embed its generated figure:\n{html}"
        );
        assert!(
            !html.contains("figures/chunk-"),
            "{page} should not reference a figure path that the output never contains:\n{html}"
        );
    }
}

#[test]
fn website_title_from_imported_template_content_reaches_navigation() {
    if !has_command("typst") {
        return;
    }

    let dir = typst_accessible_tempdir();
    let site = dir.path().join("site");
    std::fs::create_dir_all(site.join(".pages")).unwrap();
    std::fs::write(site.join("calepin.toml"), "title = \"Templates\"\n").unwrap();
    std::fs::write(
        site.join(".pages/usecase.typ"),
        r##"#let usecase(name: [Placeholder], body) = {
  context [
    #set document(title: name)
    #metadata((title: name)) <website-metadata>
    #title()
    #body
  ]
}
"##,
    )
    .unwrap();
    std::fs::write(
        site.join("using.typ"),
        r##"#import "/.pages/usecase.typ": usecase
#show: usecase.with(name: [Using *the* template])

Body text.
"##,
    )
    .unwrap();
    std::fs::write(site.join("index.typ"), "Home page.\n").unwrap();

    let build = Command::new(calepin_bin())
        .args(["compile", "site", "out", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to build website");
    assert!(
        build.status.success(),
        "website build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );

    let page = std::fs::read_to_string(dir.path().join("out/using.html")).unwrap();
    assert!(
        page.contains("<title>Using the template</title>"),
        "page title should come from the template's content title:\n{page}"
    );
    let home = std::fs::read_to_string(dir.path().join("out/index.html")).unwrap();
    assert!(
        home.contains("Using the template"),
        "navigation should list the template's content title:\n{home}"
    );
}

#[test]
fn plain_typst_preview_tolerates_chunk_added_after_last_run() {
    if !has_command("typst") || !has_command("python3") || !has_pdftotext() {
        return;
    }

    let dir = typst_accessible_tempdir();
    let paper = dir.path().join("paper.typ");
    std::fs::write(
        &paper,
        "#import \"/.calepin/calepin.typ\" as calepin\n#show: calepin.document\n\n```python\nprint(40 + 2)\n```\n",
    )
    .unwrap();
    let run = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin");
    assert!(
        run.status.success(),
        "calepin compile failed:\n{}",
        String::from_utf8_lossy(&run.stderr)
    );

    let typst_compile = |extra: &[&str]| {
        Command::new("typst")
            .args(["compile", "paper.typ", "preview.pdf"])
            .args(extra)
            .current_dir(dir.path())
            .output()
            .expect("failed to run typst")
    };

    // Chunks added since the run have no stored result yet: an echoed one, a
    // hidden-source figure that prose references, and a relocation. The plain
    // preview should still compile, honour `#| echo: false`, and keep the
    // figure reference resolvable.
    let mut source = std::fs::read_to_string(&paper).unwrap();
    source.push_str(concat!(
        "\n```python\nprint('new-visible')\n```\n",
        "\n```python\n#| label: fig-new\n#| echo: false\nprint('new-hidden')\n```\n",
        "\nSee @fig-new.\n",
        "\n#calepin.results(\"chunk-2\")\n",
    ));
    std::fs::write(&paper, &source).unwrap();
    let preview = typst_compile(&[]);
    assert!(
        preview.status.success(),
        "plain typst preview failed:\n{}",
        String::from_utf8_lossy(&preview.stderr)
    );
    let text = Command::new("pdftotext")
        .args(["preview.pdf", "-"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&text.stdout);
    assert!(text.contains("42"), "stored output should remain:\n{text}");
    assert!(
        text.contains("new-visible"),
        "echoed source should show:\n{text}"
    );
    assert!(
        !text.contains("new-hidden"),
        "`#| echo: false` source should stay hidden:\n{text}"
    );

    // Under Calepin itself a missing result is still an error, not a silently
    // empty chunk.
    let managed = typst_compile(&["--input", "calepin-mode=render"]);
    assert!(
        !managed.status.success(),
        "a managed render with a missing result should fail"
    );

    // A relocation naming no chunk at all is still an error.
    source.push_str("\n#calepin.results(\"no-such-chunk\")\n");
    std::fs::write(&paper, &source).unwrap();
    let typo = typst_compile(&[]);
    assert!(!typo.status.success(), "unknown label should fail");
    assert!(
        String::from_utf8_lossy(&typo.stderr).contains("no-such-chunk"),
        "error should name the unknown label:\n{}",
        String::from_utf8_lossy(&typo.stderr)
    );
}

// Output written for a terminal (colour codes, a `\r` progress line) reaches
// the document as the text a terminal would show: HTML cannot hold the escape
// character at all, and PDF would show the codes as junk (issue #137).
/// Typst can only replace a fence from inside the styles it gives code. The
/// output of the chunk must still take the style of the text around it: the
/// document's font, size, and language rather than small English monospace.
#[test]
fn fenced_chunk_output_takes_the_surrounding_text_style() {
    if !has_command("typst") || !has_command("python3") || !has_pdftotext() {
        return;
    }

    let dir = typst_accessible_tempdir();
    let chunk = |name: &str| {
        format!(
            r#"```python
#| results: typst
#| echo: false
print('#context [{name}: #text.size #text.lang #par.justify #(text.font == "new computer modern")]')
```
"#
        )
    };
    std::fs::write(dir.path().join("part.typ"), chunk("included")).unwrap();
    // The style is set after the document rule, where it is usually written.
    std::fs::write(
        dir.path().join("paper.typ"),
        format!(
            "#import \".calepin/calepin.typ\" as calepin\n#show: calepin.document\n\
             #set text(font: \"New Computer Modern\", size: 13pt, lang: \"fr\")\n\
             #set par(justify: true)\n\n{}\n#include \"part.typ\"\n",
            chunk("direct")
        ),
    )
    .unwrap();

    let run = |program: &Path, args: &[&str]| {
        let output = Command::new(program)
            .args(args)
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?} failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    run(
        calepin_bin(),
        &["compile", "paper.typ", "compiled.pdf", "--quiet"],
    );
    // What an editor preview does: Typst alone, reading the stored results.
    run(
        Path::new("typst"),
        &["compile", "--root", ".", "paper.typ", "preview.pdf"],
    );

    for pdf in ["compiled.pdf", "preview.pdf"] {
        let text = run(Path::new("pdftotext"), &[pdf, "-"]);
        for name in ["direct", "included"] {
            let expected = format!("{name}: 13pt fr true true");
            assert!(text.contains(&expected), "{pdf}: {text}");
        }
    }
}

#[test]
fn terminal_control_in_output_renders_as_plain_text() {
    if !has_command("typst") || !has_command("python3") || !has_pdftotext() {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        concat!(
            "#import \"/.calepin/calepin.typ\" as calepin\n",
            "#show: calepin.document\n",
            "#set document(title: [Escapes])\n\n",
            "```python\n",
            "#| echo: false\n",
            "GREEN, BOLD, RED, RESET = \"\\033[92m\", \"\\033[1m\", \"\\033[91m\", \"\\033[0m\"\n",
            "print(f\"{GREEN}Success:{RESET} Operation completed.\")\n",
            "print(f\"{BOLD}{RED}Error:{RESET} Something went wrong.\")\n",
            "print(\"loading  10%\\rloading 100%\")\n",
            "```\n",
        ),
    )
    .unwrap();

    for output in ["paper.html", "paper.pdf"] {
        let run = Command::new(calepin_bin())
            .args(["compile", "paper.typ", output, "--quiet"])
            .current_dir(dir.path())
            .output()
            .expect("failed to run calepin");
        assert!(
            run.status.success(),
            "calepin compile to {output} failed:\n{}",
            String::from_utf8_lossy(&run.stderr)
        );
    }

    let html = std::fs::read_to_string(dir.path().join("paper.html")).unwrap();
    let pdf = Command::new("pdftotext")
        .args(["paper.pdf", "-"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    let pdf = String::from_utf8_lossy(&pdf.stdout).into_owned();
    for (format, text) in [("HTML", &html), ("PDF", &pdf)] {
        assert!(
            text.contains("Success: Operation completed.")
                && text.contains("Error: Something went wrong.")
                && text.contains("loading 100%"),
            "{format} should show the printed words:\n{text}"
        );
        assert!(
            !text.contains('\u{1b}')
                && !text.contains("[92m")
                && !text.contains("[0m")
                && !text.contains("loading  10%"),
            "{format} should not show terminal control:\n{text}"
        );
    }
}

// A plain Typst preview matches stored results to unlabeled chunks by position
// (issue #136). Each result is only shown while its stored source still matches
// the chunk's code, so this has to hold for every fence shape Calepin accepts:
// otherwise correct output would vanish from the preview.
#[test]
fn plain_typst_preview_shows_results_only_for_unchanged_chunk_source() {
    if !has_command("typst") || !has_command("python3") || !has_pdftotext() {
        return;
    }

    let dir = typst_accessible_tempdir();
    let paper = dir.path().join("paper.typ");
    let original = concat!(
        "#import \"/.calepin/calepin.typ\" as calepin\n",
        "#show: calepin.document\n\n",
        "```python\nprint(1000 + 11)\n```\n\n",
        "```python\n#| echo: true\n\nprint(1000 + 12)\n```\n\n",
        "```python\n\nprint(1000 + 13)\n```\n\n",
        "```python\nprint(1000 + 14)\n\n```\n\n",
        "- item\n  ```python\n  if True:\n      print(1000 + 15)\n  ```\n\n",
        "```python\nprint(1000 + 16)\n```<named>\n\n",
        "#calepin.chunk[```python\nprint(1000 + 17)\n```]\n\n",
        "#calepin.results(\"chunk-2\")\n",
    );
    std::fs::write(&paper, original).unwrap();
    let run = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin");
    assert!(
        run.status.success(),
        "calepin compile failed (an indented fence must run dedented):\n{}",
        String::from_utf8_lossy(&run.stderr)
    );

    let preview = || {
        let out = Command::new("typst")
            .args(["compile", "paper.typ", "preview.pdf"])
            .current_dir(dir.path())
            .output()
            .expect("failed to run typst");
        assert!(
            out.status.success(),
            "plain typst preview failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let text = Command::new("pdftotext")
            .args(["preview.pdf", "-"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        String::from_utf8_lossy(&text.stdout).into_owned()
    };

    // Unchanged document: every stored result still matches its chunk.
    let text = preview();
    for value in 1011..=1017 {
        assert!(
            text.contains(&value.to_string()),
            "output {value} should show in an unchanged preview:\n{text}"
        );
    }

    // Insert an unlabeled chunk after the first one without re-running.
    let edited = original.replacen(
        "```python\n#| echo: true",
        "```python\nprint(1000 + 505)\n```\n\n```python\n#| echo: true",
        1,
    );
    std::fs::write(&paper, edited).unwrap();
    let text = preview();
    assert!(
        text.contains("1011"),
        "chunk above the insertion keeps its output:\n{text}"
    );
    assert!(
        text.contains("1016"),
        "labeled chunk keeps its output:\n{text}"
    );
    assert!(
        text.contains("1000 + 505"),
        "inserted chunk shows its own source:\n{text}"
    );
    assert!(
        !text.contains("1505"),
        "inserted chunk has no output yet:\n{text}"
    );
    assert_eq!(
        text.matches("1000 + 12").count(),
        1,
        "the shifted chunk's source shows once, not also in the new chunk's place:\n{text}"
    );
    for value in [1012, 1013, 1014, 1015, 1017] {
        assert!(
            !text.contains(&value.to_string()),
            "shifted chunk must not show another chunk's output {value}:\n{text}"
        );
    }
}

#[test]
fn notebook_root_and_execute_dir_are_independent() {
    if !has_command("typst") || !has_command("python3") || !has_pdftotext() {
        return;
    }

    let dir = typst_accessible_tempdir();
    let project = dir.path().join("project");
    std::fs::create_dir_all(project.join("chapters")).unwrap();
    std::fs::write(project.join("lib.typ"), "#let shared = [Shared text.]\n").unwrap();
    std::fs::write(
        project.join("chapters/intro.typ"),
        concat!(
            "#import \"/.calepin/calepin.typ\" as calepin\n",
            "#import \"../lib.typ\": shared\n",
            "#show: calepin.document\n",
            "#shared\n\n",
            "```python\nimport os\nprint('cwd=' + os.path.basename(os.getcwd()))\n```\n",
        ),
    )
    .unwrap();

    let compile = |extra: &[&str]| {
        let output = Command::new(calepin_bin())
            .arg("compile")
            .args(extra)
            .args(["chapters/intro.typ", "--quiet"])
            .current_dir(&project)
            .output()
            .expect("failed to run calepin");
        assert!(
            output.status.success(),
            "calepin compile {extra:?} failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let text = Command::new("pdftotext")
            .args(["chapters/intro.pdf", "-"])
            .current_dir(&project)
            .output()
            .unwrap();
        String::from_utf8_lossy(&text.stdout).into_owned()
    };

    // `--root` lets the notebook import from above its folder and keeps the
    // artifacts at the project root, but code still runs beside the notebook.
    let text = compile(&["--root", "."]);
    assert!(
        text.contains("Shared text."),
        "import should resolve:\n{text}"
    );
    assert!(
        text.contains("cwd=chapters"),
        "code should run in chapters/:\n{text}"
    );
    assert!(
        project
            .join(".calepin/chapters/intro/results.ipynb")
            .is_file(),
        "artifacts should live under the project root"
    );

    // `--execute-dir` moves only where code runs.
    let text = compile(&["--root", ".", "--execute-dir", "."]);
    assert!(
        text.contains("cwd=project"),
        "code should run in project/:\n{text}"
    );

    // A relative output path stays beside the notebook under `--root`.
    let explicit = Command::new(calepin_bin())
        .args([
            "compile",
            "--root",
            "..",
            "intro.typ",
            "report.pdf",
            "--quiet",
        ])
        .current_dir(project.join("chapters"))
        .output()
        .unwrap();
    assert!(
        explicit.status.success(),
        "compile with explicit output failed:\n{}",
        String::from_utf8_lossy(&explicit.stderr)
    );
    assert!(project.join("chapters/report.pdf").is_file());
    assert!(!project.join("report.pdf").exists());

    // Script extraction runs no code, so a not-yet-created execution
    // directory is no obstacle; running chunks is.
    let script = Command::new(calepin_bin())
        .args([
            "compile",
            "--root",
            ".",
            "--execute-dir",
            "not-yet",
            "chapters/intro.typ",
            "--format",
            "script",
            "--quiet",
        ])
        .current_dir(&project)
        .output()
        .unwrap();
    assert!(
        script.status.success(),
        "script extraction failed:\n{}",
        String::from_utf8_lossy(&script.stderr)
    );
    let run = Command::new(calepin_bin())
        .args([
            "compile",
            "--root",
            ".",
            "--execute-dir",
            "not-yet",
            "chapters/intro.typ",
            "--force",
            "--quiet",
        ])
        .current_dir(&project)
        .output()
        .unwrap();
    assert!(!run.status.success(), "running chunks needs the directory");

    // A website's root is its source directory.
    std::fs::create_dir_all(project.join("site")).unwrap();
    std::fs::write(project.join("site/calepin.toml"), "title = \"Site\"\n").unwrap();
    let website = Command::new(calepin_bin())
        .args(["compile", "site", "--root", "."])
        .current_dir(&project)
        .output()
        .unwrap();
    assert!(
        !website.status.success(),
        "--root should be rejected for a website"
    );
}

fn typst_accessible_tempdir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("calepin-typst-test-")
        .tempdir_in(env!("CARGO_MANIFEST_DIR"))
        .unwrap()
}

#[test]
fn script_format_extracts_languages_without_executing_chunks() {
    if !has_command("typst") {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r#"#import ".calepin/calepin.typ" as calepin

#calepin.setup(fenced-chunks: true)

```python
raise RuntimeError("must not execute")
```

```r
#| eval: false
stop("must not execute")
```

```julia
error("must not execute")
```

```rust
fn main() {}
```

```mystery
BEGIN UNKNOWN END
```
"#,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "--format", "script", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to extract scripts");

    assert!(
        output.status.success(),
        "script extraction failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let python = std::fs::read_to_string(dir.path().join("paper.py")).unwrap();
    let r = std::fs::read_to_string(dir.path().join("paper.R")).unwrap();
    let julia = std::fs::read_to_string(dir.path().join("paper.jl")).unwrap();
    let rust = std::fs::read_to_string(dir.path().join("paper.rs")).unwrap();
    let unknown = std::fs::read_to_string(dir.path().join("paper.txt")).unwrap();
    assert!(python.contains("raise RuntimeError"));
    assert!(!python.contains("stop("));
    assert!(r.contains("stop(\"must not execute\")"));
    assert!(!r.contains("RuntimeError"));
    assert!(julia.contains("error(\"must not execute\")"));
    assert_eq!(julia.matches("error(\"must not execute\")").count(), 1);
    assert!(rust.starts_with("// ---- chunk-"));
    assert_eq!(rust.matches("fn main() {}").count(), 1);
    assert_eq!(unknown, "BEGIN UNKNOWN END\n");
    assert!(!dir.path().join(".calepin/paper/results.ipynb").exists());
}

#[test]
fn script_format_routes_and_excludes_chunks() {
    if !has_command("typst") {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r#"#import ".calepin/calepin.typ" as calepin

#calepin.setup(fenced-chunks: true, script: false)

```python
#| label: first
#| script: scripts/first.py
print("first")
```

```python
#| label: omitted
print("omitted")
```

```python
#| label: first-continuation
#| script: scripts/first.py
print("first continuation")
```

```python
#| label: second
#| script: scripts/second.py
print("second")
```

```python
#| label: default
#| script: true
print("default")
```

#calepin.chunk(
  "python",
  label: "function-call",
  script: "scripts/function.py",
)[```python
print("function")
```]
"#,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "--format", "script", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to extract routed scripts");

    assert!(
        output.status.success(),
        "script extraction failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let first = std::fs::read_to_string(dir.path().join("scripts/first.py")).unwrap();
    let second = std::fs::read_to_string(dir.path().join("scripts/second.py")).unwrap();
    let function = std::fs::read_to_string(dir.path().join("scripts/function.py")).unwrap();
    let default = std::fs::read_to_string(dir.path().join("paper.py")).unwrap();
    assert!(first.contains("print(\"first\")"));
    assert!(first.contains("print(\"first continuation\")"));
    assert!(
        first.find("print(\"first\")") < first.find("print(\"first continuation\")"),
        "chunks targeting one script should retain document order"
    );
    assert!(second.contains("print(\"second\")"));
    assert!(function.contains("print(\"function\")"));
    assert!(default.contains("print(\"default\")"));
    assert!(!first.contains("omitted"));
    assert!(!second.contains("omitted"));
    assert!(!default.contains("omitted"));
}

#[test]
fn compile_config_asset_dir_writes_no_dot_calepin_directory() {
    if !has_command("typst") {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("tmp.typ"),
        r#"#import "/_calepin/calepin.typ" as calepin

= Runtime dir test
"#,
    )
    .unwrap();
    std::fs::write(
        dir.path().join("tmp.toml"),
        r#"asset-dir = "_calepin"
"#,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "tmp.typ", "--config", "tmp.toml", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");

    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(dir.path().join("_calepin/calepin.typ").exists());
    assert!(dir.path().join("_calepin/tmp/calepin.typ").exists());
    assert!(!dir.path().join(".calepin").exists());

    // Entry files are staged beside the document while it renders and removed
    // once the render succeeds.
    let leftovers = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .filter(|name| name.starts_with(".calepin-entry."))
        .collect::<Vec<_>>();
    assert!(
        leftovers.is_empty(),
        "left behind entry files: {leftovers:?}"
    );

    let preview = Command::new("typst")
        .args(["compile", "tmp.typ", "preview.pdf", "--root", "."])
        .current_dir(dir.path())
        .output()
        .expect("failed to compile with the custom generated runtime");
    assert!(
        preview.status.success(),
        "plain Typst compile failed:\n{}",
        String::from_utf8_lossy(&preview.stderr)
    );
}

#[test]
fn preprocess_writes_runtime_and_results() {
    if !has_command("typst") || !has_command("python3") {
        return;
    }

    let dir = typst_accessible_tempdir();
    let input = dir.path().join("paper.typ");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.chunk("python", echo: false)[```
x = 41
print(x + 1)
```]
"##,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");

    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(dir.path().join(".calepin/calepin.typ").exists());
    assert!(dir.path().join(".calepin/paper/calepin.typ").exists());

    // The library files calepin generated must be valid on their own, not
    // just as part of the compile above.
    let active_compile = Command::new("typst")
        .args([
            "compile",
            ".calepin/paper/calepin.typ",
            "active-preview.pdf",
            "--root",
            ".",
        ])
        .current_dir(dir.path())
        .output()
        .expect("failed to compile the generated entry file with Typst");
    assert!(
        active_compile.status.success(),
        "generated .calepin/paper/calepin.typ failed to compile standalone:\n{}",
        String::from_utf8_lossy(&active_compile.stderr)
    );

    let results_path = dir.path().join(".calepin/paper/results.ipynb");
    let results: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(results_path).unwrap()).unwrap();
    assert_eq!(results["metadata"]["calepin"]["schema"], 1);
    assert_eq!(
        cell(&results, "chunk-1")["metadata"]["calepin"]["engine"],
        "python"
    );
    assert!(cell(&results, "chunk-1")["metadata"]["calepin"]
        .get("cached")
        .is_none());
    assert_eq!(
        cell(&results, "chunk-1")["outputs"][0]["output_type"],
        "stream"
    );
    assert_eq!(cell(&results, "chunk-1")["outputs"][0]["text"], "42\n");

    let preview = Command::new("typst")
        .args(["compile", "paper.typ", "preview.pdf", "--root", "."])
        .current_dir(dir.path())
        .output()
        .expect("failed to compile the original source with Typst");
    assert!(
        preview.status.success(),
        "plain Typst compile failed:\n{}",
        String::from_utf8_lossy(&preview.stderr)
    );
}

#[test]
fn preprocess_carries_setup_figure_defaults_into_chunk_results() {
    if !has_command("typst") {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r##"#import ".calepin/calepin.typ"

#calepin.setup(
  fig-height: 8cm,
  fig-link: "https://example.com/default",
  fig-caption: [Default caption],
  fig-cap-location: top,
  fig-alt-text: "Default alt",
  fig-subcaptions: ("Left", "Right"),
  fig-layout-columns: 2,
  fig-layout-rows: 1,
  kind: "figure",
  fenced-chunks: "julia-1.2",
)

#calepin.chunk("python", label: "inherits", eval: false)[`print("INHERITED")`]
#calepin.chunk(
  "python",
  label: "clears",
  eval: false,
  fig-link: none,
  fig-caption: none,
  fig-alt-text: none,
  fig-subcaptions: none,
)[`print("CLEARED")`]

#calepin.chunk(label: "versioned", eval: false)[```julia-1.2
.2
x = 41
```]

```julia-1.2
#| label: bare-versioned
#| eval: false
.2
x = 42
```

Setup defaults integration test.
"##,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let results: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join(".calepin/paper/results.ipynb")).unwrap(),
    )
    .unwrap();
    let inherited = &cell(&results, "inherits")["metadata"]["calepin"];
    assert_eq!(cell(&results, "inherits")["source"], "print(\"INHERITED\")");
    assert_ne!(inherited["options"]["fig-height"], serde_json::Value::Null);
    assert_eq!(
        inherited["options"]["fig-link"],
        "https://example.com/default"
    );
    assert_eq!(inherited["options"]["fig-caption"], "Default caption");
    assert_eq!(inherited["options"]["fig-cap-location"], "top");
    assert_eq!(inherited["options"]["fig-alt-text"], "Default alt");
    assert_eq!(
        inherited["options"]["fig-subcaptions"],
        serde_json::json!(["Left", "Right"])
    );
    assert_eq!(inherited["options"]["fig-layout-columns"], 2);
    assert_eq!(inherited["options"]["fig-layout-rows"], 1);
    assert_eq!(inherited["options"]["kind"], "figure");

    let cleared = &cell(&results, "clears")["metadata"]["calepin"]["options"];
    assert_eq!(cleared["fig-link"], serde_json::Value::Null);
    assert_eq!(cleared["fig-caption"], serde_json::Value::Null);
    assert_eq!(cleared["fig-alt-text"], serde_json::Value::Null);
    assert_eq!(cleared["fig-subcaptions"], serde_json::Value::Null);
    assert_eq!(cleared["fig-layout-columns"], 2);
    assert_eq!(cleared["fig-layout-rows"], 1);

    let versioned = &cell(&results, "versioned")["metadata"]["calepin"];
    assert_eq!(versioned["engine"], "julia-1.2");
    assert_eq!(cell(&results, "versioned")["source"], ".2\nx = 41");

    let bare_versioned = &cell(&results, "bare-versioned")["metadata"]["calepin"];
    assert_eq!(bare_versioned["engine"], "julia-1.2");
    assert_eq!(cell(&results, "bare-versioned")["source"], ".2\nx = 42");
}

#[test]
fn compile_bootstraps_notebook_facade_for_plain_typst_preview() {
    if !has_command("typst") || !has_command("python3") || !has_pdftotext() {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r#"#import "/.calepin/paper/calepin.typ" as calepin
#show: calepin.document

#calepin.setup(echo: false, fenced-chunks: true)

```python
print("bound preview output")
```

#calepin.chunk("python", echo: false)[```python
print("explicit bound output")
```]
"#,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "Calepin compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let preview = Command::new("typst")
        .args(["compile", "paper.typ", "preview.pdf", "--root", "."])
        .current_dir(dir.path())
        .output()
        .expect("failed to compile the original source with Typst");
    assert!(
        preview.status.success(),
        "plain Typst compile failed:\n{}",
        String::from_utf8_lossy(&preview.stderr)
    );

    let text = Command::new("pdftotext")
        .args(["preview.pdf", "-"])
        .current_dir(dir.path())
        .output()
        .expect("failed to extract preview text");
    assert!(text.status.success());
    let text = String::from_utf8_lossy(&text.stdout);
    assert!(text.contains("bound preview output"), "{text}");
    assert!(text.contains("explicit bound output"), "{text}");
}

#[test]
fn compile_cache_refreshes_render_only_chunk_options() {
    if !has_command("typst") || !has_command("python3") {
        return;
    }

    let dir = typst_accessible_tempdir();
    let input = dir.path().join("paper.typ");
    let write_source = |fig_width: &str| {
        std::fs::write(
            &input,
            format!(
                r#"#import ".calepin/calepin.typ"

#calepin.setup(echo: false)

```python
#| fig-width: {fig_width}
from pathlib import Path
counter = Path("cache-runs.txt")
_ = counter.write_text(str(int(counter.read_text()) + 1 if counter.exists() else 1))
print("cached")
```
"#
            ),
        )
        .unwrap();
    };

    write_source("70%");
    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    write_source("10%");
    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let results_path = dir.path().join(".calepin/paper/results.ipynb");
    let results: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(results_path).unwrap()).unwrap();
    assert_eq!(
        cell(&results, "chunk-1")["metadata"]["calepin"]["options"]["fig-width"],
        "10%"
    );
    assert_eq!(cell(&results, "chunk-1")["outputs"][0]["text"], "cached\n");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("cache-runs.txt")).unwrap(),
        "1"
    );
}

#[test]
fn compile_recovers_from_damaged_artifacts() {
    if !has_command("typst") || !has_command("python3") {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r#"#import ".calepin/calepin.typ"
#show: calepin.document

```python
print("computed", 6 * 7)
```
"#,
    )
    .unwrap();
    let compile = || {
        let output = Command::new(calepin_bin())
            .args(["compile", "paper.typ", "paper.html", "--quiet"])
            .current_dir(dir.path())
            .output()
            .expect("failed to run calepin compile");
        assert!(
            output.status.success(),
            "compile failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        std::fs::read_to_string(dir.path().join("paper.html")).unwrap()
    };

    assert!(compile().contains("computed 42"));

    // Artifacts are not fsynced, so a power loss can leave any of them empty
    // or zero-filled beside an otherwise valid cache. These are the ones read
    // back before Calepin has a chance to rewrite them.
    for artifact in [
        "paper/results.ipynb",
        "paper/calepin.typ",
        "runtime/active.typ",
    ] {
        for damaged in [&b""[..], &[0u8; 64][..]] {
            std::fs::write(dir.path().join(".calepin").join(artifact), damaged).unwrap();
            assert!(compile().contains("computed 42"), "{artifact}");
        }
    }
}

#[test]
fn compile_rewrites_preview_package_import_to_local_runtime() {
    if !has_command("typst") || !has_command("python3") || !has_pdftotext() {
        return;
    }

    let dir = typst_accessible_tempdir();
    let input = dir.path().join("paper.typ");
    std::fs::write(
        &input,
        r##"#import "@preview/calepin:0.1.0" as cp

#cp.chunk("python", echo: false, results: "typst")[```
print("preview import executed")
```]
"##,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");

    assert!(
        output.status.success(),
        "compile failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = Command::new("pdftotext")
        .args(["paper.pdf", "-"])
        .current_dir(dir.path())
        .output()
        .expect("failed to extract pdf text");
    assert!(text.status.success());
    let text = String::from_utf8_lossy(&text.stdout);
    assert!(text.contains("preview import executed"), "{text}");
}

#[test]
fn compile_runs_preprocess_and_typst_compile() {
    if !has_command("typst") || !has_command("python3") {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r##"#import ".calepin/calepin.typ"

= Calepin

#calepin.chunk("python", echo: false, results: "typst")[```
print("#strong[42]")
```]
"##,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");

    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let pdf = dir.path().join("paper.pdf");
    assert!(pdf.exists());
    assert!(std::fs::metadata(pdf).unwrap().len() > 0);
}

#[test]
fn compile_html_uses_default_theme() {
    if !has_command("typst") {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r##"#import ".calepin/calepin.typ"

#calepin.setup(
  eval: false,
)

Theme is a compile-time concern.
"##,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args([
            "compile",
            "paper.typ",
            "paper.html",
            "--format",
            "html",
            "--quiet",
        ])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");

    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let html = std::fs::read_to_string(dir.path().join("paper.html")).unwrap();
    assert!(
        !html.contains("cdn.jsdelivr.net/npm/@picocss/pico@2/css/pico.min.css"),
        "{html}"
    );
    assert!(html.contains("calepin-document-main"), "{html}");
    assert!(html.contains("Theme is a compile-time concern."), "{html}");
}

#[test]
fn compile_html_assigns_safe_ids_to_all_heading_forms() {
    if !has_command("typst") {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r##"#import ".calepin/calepin.typ"

#calepin.setup(eval: false)

= #html.elem("i", "", attrs: (class: "icon")) Labeled Research <research>

= #html.elem("i", "", attrs: (class: "icon")) Slugged Research

#heading[Dynamic label] #label("x\" onmouseover=\"alert(1)")

====== Deep heading <deep>
"##,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args([
            "compile",
            "paper.typ",
            "paper.html",
            "--format",
            "html",
            "--quiet",
        ])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");

    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let html = std::fs::read_to_string(dir.path().join("paper.html")).unwrap();
    assert!(html.contains(r#"id="research""#), "{html}");
    assert!(html.contains(r#"id="slugged-research""#), "{html}");

    // A label containing an attribute-injection payload must be escaped
    // into the id, never land as a live attribute on the element.
    assert!(
        html.contains("x&quot; onmouseover=&quot;alert(1)") && html.contains("Dynamic label"),
        "expected the injected label to be escaped into the heading id:\n{html}"
    );
    assert!(
        !html.contains(r#"onmouseover="alert(1)""#),
        "the injected label must never appear as a live attribute:\n{html}"
    );

    // A heading level beyond h6 still gets a semantic role, level and id.
    assert!(html.contains(r#"role="heading""#), "{html}");
    assert!(html.contains(r#"aria-level="7""#), "{html}");
    assert!(
        html.contains(r#"id="deep""#) && html.contains("Deep heading"),
        "{html}"
    );
    assert!(!html.contains("calepin-heading-anchor"), "{html}");
}

#[test]
fn compile_html_respects_canonical_figure_display_dimensions() {
    if !has_command("typst")
        || Command::new("dot")
            .arg("-V")
            .output()
            .map(|output| !output.status.success())
            .unwrap_or(true)
    {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r##"#import ".calepin/calepin.typ"

See @fig-graph.

#calepin.chunk(
  "dot",
  label: "fig-graph",
  echo: false,
  fig-width: "37%",
  fig-height: "44px",
  fig-caption: [HTML graph],
)[```
digraph {
  a -> b
}
```]
"##,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args([
            "compile",
            "paper.typ",
            "paper.html",
            "--format",
            "html",
            "--quiet",
        ])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");

    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let html = std::fs::read_to_string(dir.path().join("paper.html")).unwrap();
    assert!(
        html.contains("width: 37%"),
        "expected display width on captioned figure in HTML output:\n{html}"
    );
    assert!(
        html.contains(r##"href="#fig-graph""##) && html.contains("Figure"),
        "expected labeled HTML figure cross-reference to resolve:\n{html}"
    );
    assert!(
        html.contains("data:image/svg+xml;base64,"),
        "expected captioned figure image to be embedded as a data URI:\n{html}"
    );
    assert!(
        html.contains("height: 44px"),
        "expected display height in HTML output:\n{html}"
    );
    assert!(
        !html.contains("figures/chunk-1.svg"),
        "HTML compile should inline generated figure assets rather than reference them on disk:\n{html}"
    );
    assert!(html.contains("HTML graph"));
}

#[test]
fn compile_accepts_canonical_figure_options() {
    if !has_command("typst") || !has_command("python3") || !has_python_module("matplotlib") {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r##"#import ".calepin/calepin.typ"

#calepin.chunk(
  "python",
  label: "fig-line",
  echo: false,
  fig-device-format: "png",
  fig-device-width: 4,
  fig-device-height: 3,
  fig-device-aspect: 0.75,
  fig-device-dpi: 100,
  fig-width: 60%,
  fig-align: center,
  fig-responsive: true,
  fig-link: "https://example.com",
  fig-caption: [Canonical caption],
  fig-cap-location: top,
  fig-alt-text: "Line plot alt text",
  fig-subcaptions: ("A", "B"),
  fig-layout-columns: (1fr, 1fr),
  fig-layout-rows: auto,
)[` 
import matplotlib.pyplot as plt
plt.plot([1, 2, 3], [1, 4, 9])
`]
"##,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");

    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    assert!(dir.path().join("paper.pdf").exists());
    assert!(!dir.path().join(".calepin/paper/figures").exists());
    let results_path = dir.path().join(".calepin/paper/results.ipynb");
    let results: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(results_path).unwrap()).unwrap();
    assert!(
        cell(&results, "fig-line")["outputs"][0]["data"]["image/png"]
            .as_str()
            .unwrap()
            .starts_with("iVBOR")
    );

    if has_pdftotext() {
        let text = Command::new("pdftotext")
            .arg(dir.path().join("paper.pdf"))
            .arg("-")
            .output()
            .expect("failed to run pdftotext");
        assert!(text.status.success());
        let extracted = String::from_utf8(text.stdout).unwrap();
        assert!(extracted.contains("Canonical caption"), "{extracted}");
    }
}

#[test]
fn compile_captures_returned_matplotlib_figure_expression() {
    if !has_command("typst") || !has_command("python3") || !has_python_module("matplotlib") {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r##"#import ".calepin/calepin.typ"

#calepin.chunk("python", label: "fig-returned", echo: false, fig-caption: [Returned figure])[
```
from matplotlib.figure import Figure

fig = Figure()
ax = fig.subplots()
ax.plot([1, 2, 3], [1, 4, 9])
fig
```
]
"##,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args([
            "compile",
            "paper.typ",
            "paper.html",
            "--format",
            "html",
            "--quiet",
        ])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");

    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    assert!(!dir.path().join(".calepin/paper/figures").exists());
    let results_path = dir.path().join(".calepin/paper/results.ipynb");
    let results: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(results_path).unwrap()).unwrap();
    assert!(
        cell(&results, "fig-returned")["outputs"][0]["data"]["image/svg+xml"]
            .as_str()
            .unwrap()
            .contains("<svg")
    );
    let html = std::fs::read_to_string(dir.path().join("paper.html")).unwrap();
    assert!(
        html.contains(r#"<img src="data:image/svg+xml;base64,"#),
        "{html}"
    );
    assert!(!html.contains(r#"src="/.calepin/paper/figures/fig-returned.svg""#));
    assert!(
        !html.contains("&lt;Figure size"),
        "figure repr should not be rendered as text:\n{html}"
    );
}

#[test]
fn compile_resolves_captionless_fig_label_crossref() {
    if !has_command("typst")
        || !has_command("python3")
        || !has_pdftotext()
        || !has_python_module("matplotlib")
    {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r##"#import ".calepin/calepin.typ"

See @fig-cross.

#calepin.chunk("python", label: "fig-cross", echo: false)[```
import matplotlib.pyplot as plt
plt.plot([1, 2, 3], [1, 4, 9])
```
]
"##,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");

    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let results_path = dir.path().join(".calepin/paper/results.ipynb");
    let results: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(results_path).unwrap()).unwrap();
    assert_eq!(
        cell(&results, "fig-cross")["metadata"]["calepin"]["crossref-labels"][0]["name"],
        "fig-cross"
    );
    assert_eq!(
        cell(&results, "fig-cross")["metadata"]["calepin"]["crossref-labels"][0]["kind"],
        "fig"
    );

    let text = Command::new("pdftotext")
        .arg(dir.path().join("paper.pdf"))
        .arg("-")
        .output()
        .expect("failed to run pdftotext");
    assert!(text.status.success());
    let extracted = String::from_utf8(text.stdout).unwrap();
    assert!(extracted.contains("See Figure 1."), "{extracted}");
}

#[test]
fn compile_resolves_trailing_fence_fig_label_crossref() {
    if !has_command("typst")
        || !has_command("python3")
        || !has_pdftotext()
        || !has_python_module("matplotlib")
    {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r##"#import ".calepin/calepin.typ"

See @fig-trailing.

```python
import matplotlib.pyplot as plt
plt.plot([1, 2, 3], [1, 4, 9])
```<fig-trailing>
"##,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");

    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let results_path = dir.path().join(".calepin/paper/results.ipynb");
    let results: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(results_path).unwrap()).unwrap();
    assert_eq!(
        cell(&results, "fig-trailing")["metadata"]["calepin"]["crossref-labels"][0]["name"],
        "fig-trailing"
    );
    assert_eq!(
        cell(&results, "fig-trailing")["metadata"]["calepin"]["crossref-labels"][0]["kind"],
        "fig"
    );

    let text = Command::new("pdftotext")
        .arg(dir.path().join("paper.pdf"))
        .arg("-")
        .output()
        .expect("failed to run pdftotext");
    assert!(text.status.success());
    let extracted = String::from_utf8(text.stdout).unwrap();
    assert!(extracted.contains("See Figure 1."), "{extracted}");
}

#[test]
fn compile_runs_bare_fences_with_document_raw_show_rule() {
    if !has_command("typst") || !has_command("python3") || !has_pdftotext() {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r##"#import ".calepin/calepin.typ"

#show raw.where(block: true): set text(size: .5em)

#calepin.setup(echo: false, results: "verbatim")

```python
print("BARE_RAW_SHOW_12345")
```

#calepin.chunk("python", echo: false, results: "verbatim")[
```python
print("EXPLICIT_RAW_SHOW_12345")
```
]
"##,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");

    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let text = Command::new("pdftotext")
        .arg(dir.path().join("paper.pdf"))
        .arg("-")
        .output()
        .expect("failed to run pdftotext");
    assert!(text.status.success());
    let extracted = String::from_utf8(text.stdout).unwrap();
    // Each fence's output must render exactly once: if the bare-fence
    // rewrite also touched the explicit `calepin.chunk(...)` call (or vice
    // versa), the chunk would run twice and its output would be duplicated.
    assert_eq!(
        extracted.matches("BARE_RAW_SHOW_12345").count(),
        1,
        "bare fence output should render exactly once:\n{extracted}"
    );
    assert_eq!(
        extracted.matches("EXPLICIT_RAW_SHOW_12345").count(),
        1,
        "explicit chunk output should render exactly once:\n{extracted}"
    );
    assert!(
        !extracted.contains("print(\"BARE_RAW_SHOW_12345\")"),
        "{extracted}"
    );
}

#[test]
fn compile_honors_hashpipe_options_on_bare_fences() {
    if !has_command("typst") || !has_command("python3") || !has_pdftotext() {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r##"#import ".calepin/calepin.typ"

#calepin.setup(echo: true, results: "verbatim")

```python
#| echo: false
print("HASHPIPE_ECHO_MARK")
```

```python
#| results: hide
print("HASHPIPE_HIDE_MARK")
```
"##,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let text = Command::new("pdftotext")
        .arg(dir.path().join("paper.pdf"))
        .arg("-")
        .output()
        .expect("failed to run pdftotext");
    assert!(text.status.success());
    let extracted = String::from_utf8(text.stdout).unwrap();

    // `#| echo: false` hides the source even though the document default is
    // `echo: true`; the chunk still runs and shows its output.
    assert!(extracted.contains("HASHPIPE_ECHO_MARK"), "{extracted}");
    assert!(
        !extracted.contains("print(\"HASHPIPE_ECHO_MARK\")"),
        "`#| echo: false` should hide the source:\n{extracted}"
    );

    // `#| results: hide` keeps the echoed source (default echo) but suppresses
    // the output, so the marker appears exactly once (in the source listing).
    assert_eq!(
        extracted.matches("HASHPIPE_HIDE_MARK").count(),
        1,
        "`#| results: hide` should suppress the output:\n{extracted}"
    );
}

#[test]
fn compile_renders_inline_output_in_surrounding_text() {
    if !has_command("typst") || !has_command("python3") || !has_pdftotext() {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r##"#import ".calepin/calepin.typ"

#let py = calepin.inline.with("python")

The inline result is #py[`print("#strong[INLINEVALUE12345]")`] right here.
"##,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");

    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let text = Command::new("pdftotext")
        .arg(dir.path().join("paper.pdf"))
        .arg("-")
        .output()
        .expect("failed to run pdftotext");

    assert!(text.status.success());
    let extracted = String::from_utf8(text.stdout).unwrap();
    assert!(
        extracted.contains("The inline result is #strong[INLINEVALUE12345] right here."),
        "{}",
        extracted
    );
    assert!(
        !extracted.contains("print(\"#strong[INLINEVALUE12345]\")"),
        "{}",
        extracted
    );
}

#[test]
fn compile_rejects_inline_labels() {
    if !has_command("typst") || !has_command("python3") {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r##"#import ".calepin/calepin.typ"

#let py = calepin.inline.with("python")

#py(label: "not-allowed")[
`
print(42)
`
]
"##,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");

    assert!(!output.status.success(), "compile unexpectedly succeeded");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("unexpected argument"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn r_chunks_execute_live_without_cache_state() {
    if !has_command("typst") || !has_command("Rscript") {
        return;
    }

    let dir = typst_accessible_tempdir();
    let input = dir.path().join("paper.typ");
    std::fs::write(
        &input,
        r##"#import ".calepin/calepin.typ"

#calepin.chunk("r", echo: false)[```
x <- 41
```]

#calepin.chunk("r", echo: false)[```
cat(x + 1)
```]
"##,
    )
    .unwrap();

    let first = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        first.status.success(),
        "first compile failed:\n{}",
        String::from_utf8_lossy(&first.stderr)
    );

    let source = std::fs::read_to_string(&input).unwrap();
    std::fs::write(&input, source.replace("cat(x + 1)", "cat(x + 2)")).unwrap();

    let second = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        second.status.success(),
        "second compile failed:\n{}",
        String::from_utf8_lossy(&second.stderr)
    );

    let results_path = dir.path().join(".calepin/paper/results.ipynb");
    let results: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(results_path).unwrap()).unwrap();
    assert!(cell(&results, "chunk-1")["metadata"]["calepin"]
        .get("cached")
        .is_none());
    assert!(cell(&results, "chunk-2")["metadata"]["calepin"]
        .get("cached")
        .is_none());
    assert_eq!(cell(&results, "chunk-2")["outputs"][0]["text"], "43");
}

#[test]
fn python_chunks_execute_without_cache_state() {
    if !has_command("typst") || !has_command("python3") {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r##"#import ".calepin/calepin.typ"

#calepin.chunk("python", echo: false)[```
print(42)
```]
"##,
    )
    .unwrap();

    for run in ["first", "second"] {
        let output = Command::new(calepin_bin())
            .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
            .current_dir(dir.path())
            .output()
            .unwrap_or_else(|error| panic!("failed to run {run} compile: {error}"));
        assert!(
            output.status.success(),
            "{run} compile failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let results_path = dir.path().join(".calepin/paper/results.ipynb");
    let results: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(results_path).unwrap()).unwrap();
    assert!(cell(&results, "chunk-1")["metadata"]["calepin"]
        .get("cached")
        .is_none());
}

#[test]
fn compile_injects_document_store_into_python() {
    if !has_command("typst") || !has_command("python3") {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r##"#import ".calepin/calepin.typ"

#calepin.store.set("region", "NY")
#calepin.store.set("min_count", 25)

#calepin.chunk("python", echo: false, store-get: ("region", "min_count"))[```
print(region, min_count)
```]
"##,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let results: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join(".calepin/paper/results.ipynb")).unwrap(),
    )
    .unwrap();
    assert_eq!(cell(&results, "chunk-1")["outputs"][0]["text"], "NY 25\n");
    assert_eq!(results["metadata"]["calepin"]["store"]["region"], "NY");
    assert!(!dir.path().join(".calepin/paper/vars.json").exists());
}

#[test]
fn typst_store_set_is_bound_without_rewriting_string_literals() {
    if !has_command("typst") {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r##"#import "/.calepin/calepin.typ" as calepin

#let literal = "#calepin.store.set(\"wrong\", 1)"
#calepin.store.set("region", "NY")
#assert(calepin.store.get("region", default: "NY") == "NY")
#literal
"##,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let results: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join(".calepin/paper/results.ipynb")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        results["metadata"]["calepin"]["store"],
        serde_json::json!({"region": "NY"})
    );
}

#[test]
fn compile_store_override_beats_document_initializer() {
    if !has_command("typst") || !has_command("python3") {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r##"#import ".calepin/calepin.typ"

#calepin.store.set("region", "NY")

#calepin.chunk("python", echo: false, store-get: "region")[```
print(region)
```]
"##,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args([
            "compile",
            "paper.typ",
            "paper.pdf",
            "--set",
            "store.region=CA",
            "--quiet",
        ])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let results: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join(".calepin/paper/results.ipynb")).unwrap(),
    )
    .unwrap();
    assert_eq!(cell(&results, "chunk-1")["outputs"][0]["text"], "CA\n");
}

#[test]
fn computed_store_values_expand_later_chunks() {
    if !has_command("typst") || !has_command("python3") {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r##"#import ".calepin/calepin.typ"

#calepin.chunk("python", store-set: "labels", results: "hide")[
```python
from pathlib import Path
counter = Path("writer-runs.txt")
_ = counter.write_text(str(int(counter.read_text()) + 1 if counter.exists() else 1))
labels = ["A", "B"]
```
]

#for label in calepin.store.get("labels", default: ()) {
  calepin.chunk("python", raw("print(" + json.encode(label) + ")"), echo: false)
}
"##,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let cached = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run cached calepin compile");
    assert!(
        cached.status.success(),
        "cached compile failed:\n{}",
        String::from_utf8_lossy(&cached.stderr)
    );

    let results: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join(".calepin/paper/results.ipynb")).unwrap(),
    )
    .unwrap();
    let manifest: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join(".calepin/paper/expansion.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        results["metadata"]["calepin"]["store"]["labels"],
        serde_json::json!(["A", "B"])
    );
    assert_eq!(results["cells"].as_array().unwrap().len(), 3);
    assert_eq!(cell(&results, "chunk-2")["outputs"][0]["text"], "A\n");
    assert_eq!(cell(&results, "chunk-3")["outputs"][0]["text"], "B\n");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("writer-runs.txt")).unwrap(),
        "1"
    );
    assert_eq!(
        results["metadata"]["calepin"]["generation"],
        manifest["generation"]
    );
}

#[test]
fn computed_store_values_refresh_minijinja_query_theme() {
    if !has_command("typst") || !has_command("python3") {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::create_dir_all(dir.path().join("mytheme/layouts")).unwrap();
    std::fs::write(
        dir.path().join("mytheme/theme.toml"),
        "extends = \"typst\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("mytheme/layouts/pdf.typ"),
        r#"{% if store.enable_followup | default(false) %}
#let theme-enables-followup = true
{% else %}
#let theme-enables-followup = false
{% endif %}
{{ doc.body }}
"#,
    )
    .unwrap();
    std::fs::write(dir.path().join("paper.toml"), "theme = \"mytheme/\"\n").unwrap();
    std::fs::write(
        dir.path().join("paper.typ"),
        r##"#import "/.calepin/calepin.typ" as calepin

#calepin.chunk("python", store-set: "enable_followup", results: "hide")[
```python
enable_followup = True
```
]

#if theme-enables-followup {
  calepin.chunk(
    "python",
    raw("print('THEME_STORE_OK')", block: true),
    echo: false,
  )
}
"##,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args([
            "compile",
            "paper.typ",
            "paper.pdf",
            "--config",
            "paper.toml",
            "--quiet",
        ])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let results: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join(".calepin/paper/results.ipynb")).unwrap(),
    )
    .unwrap();
    assert_eq!(results["cells"].as_array().unwrap().len(), 2);
    assert_eq!(
        cell(&results, "chunk-2")["outputs"][0]["text"],
        "THEME_STORE_OK\n"
    );
}

#[test]
fn r_store_preserves_whole_valued_doubles() {
    if !has_command("typst") || !has_command("Rscript") {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r##"#import "/.calepin/calepin.typ" as calepin

#calepin.chunk("r", store-set: "answer", results: "hide")[
```r
answer <- 2.0
```
]
"##,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let results: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join(".calepin/paper/results.ipynb")).unwrap(),
    )
    .unwrap();
    assert!(
        results["metadata"]["calepin"]["store"]["answer"]
            .as_f64()
            .is_some()
            && results["metadata"]["calepin"]["store"]["answer"]
                .as_i64()
                .is_none()
    );
}

#[test]
fn a_store_capture_leaves_nothing_behind_in_the_chunk_namespace() {
    if !has_command("typst") || !has_command("python3") {
        return;
    }

    // The store adapter runs in the same namespace as the user's own chunks,
    // so the names it needs must not outlive it.
    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r##"#import "/.calepin/calepin.typ" as calepin

#calepin.chunk("python", store-set: "answer", results: "hide")[
```python
answer = 42
```
]

#calepin.chunk("python")[
```python
print("LEAKED:", sorted(k for k in globals() if "calepin" in k.lower()))
```
]
"##,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let results: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join(".calepin/paper/results.ipynb")).unwrap(),
    )
    .unwrap();
    assert_eq!(results["metadata"]["calepin"]["store"]["answer"], 42);
    let reported = results.to_string();
    assert!(reported.contains("LEAKED: []"), "{reported}");
}

#[test]
fn compile_rejects_removed_setup_vars() {
    if !has_command("typst") {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r##"#import ".calepin/calepin.typ"

#calepin.setup(vars: (bad: red))

Body text.
"##,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");

    assert!(!output.status.success(), "compile unexpectedly succeeded");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("unexpected argument") && stderr.contains("vars"),
        "{stderr}"
    );
}

#[test]
fn compile_relocates_hidden_chunk_output_by_plain_label() {
    if !has_command("typst") || !has_command("python3") || !has_pdftotext() {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r##"#import ".calepin/calepin.typ"

#calepin.chunk("python", label: "summary", echo: false, results: "hide")[```
print("RELOCATED_OUTPUT_42")
```]

Body text in between.

#calepin.results("summary")
"##,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let text = Command::new("pdftotext")
        .arg(dir.path().join("paper.pdf"))
        .arg("-")
        .output()
        .unwrap();
    let extracted = String::from_utf8(text.stdout).unwrap();
    let count = extracted.matches("RELOCATED_OUTPUT_42").count();
    assert_eq!(
        count, 1,
        "expected hidden output to appear once at the relocation: {extracted}"
    );
}

#[test]
fn adjacent_display_fences_keep_distinct_auto_chunk_results() {
    if !has_command("typst") || !has_pdftotext() {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r#"#import ".calepin/calepin.typ" as calepin

#calepin.setup(echo: true, eval: true)

```toml
#| eval: false
PREVIOUS_TOML_BLOCK = true
```

```sh
#| eval: false
echo CURRENT_SHELL_BLOCK
```
"#,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let text = Command::new("pdftotext")
        .arg(dir.path().join("paper.pdf"))
        .arg("-")
        .output()
        .expect("failed to run pdftotext");
    let extracted = String::from_utf8(text.stdout).unwrap();
    assert!(
        extracted.contains("PREVIOUS_TOML_BLOCK = true"),
        "{extracted}"
    );
    assert!(
        extracted.contains("echo CURRENT_SHELL_BLOCK"),
        "{extracted}"
    );
    assert_eq!(extracted.matches("PREVIOUS_TOML_BLOCK = true").count(), 1);
}

#[test]
fn document_body_can_call_theme_exported_helpers() {
    if !has_command("typst") || !has_pdftotext() {
        return;
    }

    // A theme that hands the author a vocabulary: a `#let` defined in the theme
    // preamble. The body inlines at the theme's `{{ doc.body }}` seam and shares
    // its file scope, so it can call the helper. The body is evaluated in both
    // the query and render passes, so this only works because both passes use
    // the same themed wrapper.
    let dir = typst_accessible_tempdir();
    std::fs::create_dir_all(dir.path().join("mytheme/layouts")).unwrap();
    std::fs::write(
        dir.path().join("mytheme/theme.toml"),
        "extends = \"typst\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("mytheme/layouts/pdf.typ"),
        "#let theme-badge(body) = [BADGE: #body]\n\n{{ doc.body }}\n",
    )
    .unwrap();
    std::fs::write(dir.path().join("paper.toml"), "theme = \"mytheme/\"\n").unwrap();
    std::fs::write(
        dir.path().join("paper.typ"),
        r#"#import "/.calepin/calepin.typ" as calepin

#theme-badge[VOCAB_OK]
"#,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "--config", "paper.toml", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let text = Command::new("pdftotext")
        .arg(dir.path().join("paper.pdf"))
        .arg("-")
        .output()
        .unwrap();
    let extracted = String::from_utf8(text.stdout).unwrap();
    assert!(
        extracted.contains("BADGE: VOCAB_OK"),
        "body should be able to call a theme-exported helper: {extracted}"
    );
}

#[test]
fn typst_theme_emits_no_chunk_chrome_but_still_executes_chunks() {
    // The engine is incidental here: the point is that the theme decides the
    // chrome and never decides whether a chunk runs. `python` is the engine CI
    // has natively, and it avoids `sh`, which is a Jupyter kernel name like
    // any other non-native language and needs a kernelspec called `sh`.
    if !has_command("typst") || !has_command("python3") {
        return;
    }

    // `theme = "typst"` injects no bundle, so nothing opts into the default
    // chunk chrome and packages such as codly own the chrome around code.
    // Chunk execution is driven by the generated wrapper, not by the theme, so
    // it must be unaffected.
    let compile = |theme: &str, dir: &std::path::Path| -> String {
        std::fs::write(dir.join("paper.toml"), format!("theme = \"{theme}\"\n")).unwrap();
        std::fs::write(
            dir.join("paper.typ"),
            r#"#import "/.calepin/calepin.typ" as calepin

#calepin.setup(echo: true)

#calepin.chunk("python")[
```python
print("CHUNK_RAN")
```
]
"#,
        )
        .unwrap();
        let output = Command::new(calepin_bin())
            .args([
                "compile",
                "paper.typ",
                "paper.svg",
                "--format",
                "svg",
                "--config",
                "paper.toml",
                "--quiet",
            ])
            .current_dir(dir)
            .output()
            .expect("failed to run calepin compile");
        assert!(
            output.status.success(),
            "compile failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        std::fs::read_to_string(dir.join("paper.svg")).unwrap()
    };

    let themed_dir = typst_accessible_tempdir();
    let themed = compile("calepin", themed_dir.path());
    assert!(
        themed.contains("#f7f7f5"),
        "the default theme should draw input chrome: {themed}"
    );

    let bare_dir = typst_accessible_tempdir();
    let bare = compile("typst", bare_dir.path());
    assert!(
        !bare.contains("#f7f7f5") && !bare.contains("#fbfbfa"),
        "theme = \"typst\" should emit no Calepin chunk chrome: {bare}"
    );

    // Both documents ran the chunk: the printed marker reaches the page.
    let results = std::fs::read_to_string(bare_dir.path().join(".calepin/paper/results.ipynb"))
        .expect("results.ipynb should exist for a `typst` themed document");
    assert!(
        results.contains("CHUNK_RAN"),
        "fenced chunks must still execute under theme = \"typst\": {results}"
    );
}

#[test]
fn document_body_target_helper_compiles_under_notebook_theme() {
    if !has_command("typst") {
        return;
    }

    // The wrapper used to import the whole runtime facade with `#import ...:
    // *` into the same scope the document body is inlined into by a notebook
    // theme. That bound `target` to an internal module, so a document body
    // calling the bare `target()` convenience (the same pattern
    // `docs-src/assets/design.typ` had to hand-roll around this bug) failed
    // to compile with "expected function, found module". The wrapper now
    // provides `target()` itself as a plain function.
    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        "#if target() == \"html\" [HTML_TARGET_MARKER] else [PAGED_TARGET_MARKER]\n",
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args([
            "compile",
            "paper.typ",
            "paper.html",
            "--format",
            "html",
            "--quiet",
        ])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let html = std::fs::read_to_string(dir.path().join("paper.html")).unwrap();
    assert!(html.contains("HTML_TARGET_MARKER"), "{html}");
}

/// Fences reach the library in two ways: the ones at the top level are replaced
/// in the source, the others are found while Typst runs.
#[test]
fn fences_run_wherever_they_are_written() {
    if !has_command("typst") || !has_command("python3") || !has_pdftotext() {
        return;
    }

    let run = |theme: &str, setup: &str| {
        let dir = typst_accessible_tempdir();
        std::fs::write(
            dir.path().join("paper.toml"),
            format!("theme = \"{theme}\"\n"),
        )
        .unwrap();
        let paper = r#"
```python
print("ran", "top")
```
- An item
  ```python
  print("ran", "list")
  ```
#block[Text ```python
print("ran", "block")
```]
```typ
#print("never")
```
#include "chapter.typ"
"#;
        std::fs::write(dir.path().join("paper.typ"), format!("{setup}{paper}")).unwrap();
        std::fs::write(
            dir.path().join("chapter.typ"),
            "```python\nprint(\"ran\", \"chapter\")\n``` <named>\n",
        )
        .unwrap();
        let output = Command::new(calepin_bin())
            .args(["compile", "paper.typ", "--config", "paper.toml", "--quiet"])
            .current_dir(dir.path())
            .output()
            .expect("failed to run calepin compile");
        assert!(
            output.status.success(),
            "compile failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let text = Command::new("pdftotext")
            .args(["paper.pdf", "-"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        let record = std::fs::read(dir.path().join(".calepin/paper/results.ipynb")).unwrap();
        let record: serde_json::Value = serde_json::from_slice(&record).unwrap();
        (
            String::from_utf8_lossy(&text.stdout).into_owned(),
            record["cells"].as_array().unwrap().len(),
            record,
        )
    };

    for theme in ["calepin", "typst"] {
        let (text, cells, record) = run(theme, "");
        assert_eq!(cells, 4, "{theme}");
        for place in ["top", "list", "block", "chapter"] {
            assert!(text.contains(&format!("ran {place}")), "{theme}: {text}");
        }
        cell(&record, "named");
    }
    let (text, cells, _) = run("calepin", "#calepin.setup(fenced-chunks: \"r\")\n");
    assert_eq!(cells, 0);
    assert!(!text.contains("ran top"), "{text}");
}

#[test]
fn typst_theme_themes_generic_raw_blocks_with_a_recognized_lang() {
    if !has_command("typst") {
        return;
    }

    // The body has to be runnable Python, not just any text: `fenced-chunks`
    // defaults to true, so a raw block with a recognized lang is a chunk
    // whatever built it, and this one executes wherever python3 exists. It
    // read `x`, which raised NameError and failed the compile on any machine
    // with an interpreter installed.
    let dir = typst_accessible_tempdir();
    std::fs::write(dir.path().join("paper.toml"), "theme = \"typst\"\n").unwrap();
    std::fs::write(
        dir.path().join("paper.typ"),
        "#raw(\"x = 1\", block: true, lang: \"python\")\n",
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args([
            "compile",
            "paper.typ",
            "paper.svg",
            "--format",
            "svg",
            "--config",
            "paper.toml",
            "--quiet",
        ])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A `.tmTheme` that paints numeric literals a color no built-in palette uses,
/// so its presence in rendered output is unambiguous. Only scope rules show up:
/// Typst leaves unscoped tokens on the surrounding text fill rather than the
/// theme's global foreground.
const SIGNATURE_SYNTAX_THEME: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>name</key>
  <string>Signature</string>
  <key>settings</key>
  <array>
    <dict>
      <key>settings</key>
      <dict>
        <key>foreground</key>
        <string>#000000</string>
      </dict>
    </dict>
    <dict>
      <key>scope</key>
      <string>constant.numeric</string>
      <key>settings</key>
      <dict>
        <key>foreground</key>
        <string>#ff00ff</string>
      </dict>
    </dict>
  </array>
</dict>
</plist>
"#;

fn compile_svg_with_signature_theme(dir: &std::path::Path, body: &str) -> String {
    std::fs::write(dir.join("signature.tmTheme"), SIGNATURE_SYNTAX_THEME).unwrap();
    std::fs::write(
        dir.join("paper.toml"),
        "highlight-light = \"signature.tmTheme\"\n",
    )
    .unwrap();
    std::fs::write(dir.join("paper.typ"), body).unwrap();
    let output = Command::new(calepin_bin())
        .args([
            "compile",
            "paper.typ",
            "paper.svg",
            "--format",
            "svg",
            "--config",
            "paper.toml",
            "--quiet",
        ])
        .current_dir(dir)
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    std::fs::read_to_string(dir.join("paper.svg")).unwrap()
}

#[test]
fn highlight_config_applies_to_paged_output() {
    if !has_command("typst") {
        return;
    }

    // `highlight-light` is not HTML-only: it is the palette paged code is
    // painted with, for a single document as much as for a website.
    let dir = typst_accessible_tempdir();
    let svg = compile_svg_with_signature_theme(
        dir.path(),
        r#"#import "/.calepin/calepin.typ" as calepin

#calepin.setup(echo: true)

```python
x = 41
```
"#,
    );

    assert!(
        svg.contains("#ff00ff"),
        "the configured highlight theme should paint paged chunk source: {svg}"
    );
}

#[test]
fn syntax_theme_artifact_gives_packages_the_chunk_palette() {
    if !has_command("typst") {
        return;
    }

    // Calepin renders every fenced block it recognises, including one in a
    // language it does not run, and paints it from the generated palette. A
    // package that renders `raw` itself still reshapes the block, but the
    // colors are already Calepin's, so pointing `set raw` at the palette adds
    // nothing. The show rule below stands in for such a package: it rebuilds
    // the block from its pre-highlighted lines, the way codly does, without
    // pulling a package into the test.
    let document = |prelude: &str| {
        format!(
            r#"#import "/.calepin/calepin.typ" as calepin

#calepin.setup(echo: true)
{prelude}
#show raw.where(block: true): it => it.lines.map(line => line.body).join(linebreak())

```python
x = 41
```

```rust
let x = 41;
```
"#
        )
    };

    let matched_dir = typst_accessible_tempdir();
    let matched = compile_svg_with_signature_theme(
        matched_dir.path(),
        &document("#set raw(theme: \"/.calepin/syntax.tmTheme\")"),
    );
    assert!(
        matched_dir.path().join(".calepin/syntax.tmTheme").is_file(),
        "the palette should be written where documents name it"
    );

    let default_dir = typst_accessible_tempdir();
    let default = compile_svg_with_signature_theme(default_dir.path(), &document(""));

    // Both documents theme the chunk and the unrun block alike, so `set raw`
    // pointed at the generated palette makes no difference to either.
    let matched_hits = matched.matches("#ff00ff").count();
    let default_hits = default.matches("#ff00ff").count();
    assert!(
        default_hits > 0,
        "chunk source carries Calepin's palette either way: {default}"
    );
    assert_eq!(
        matched_hits, default_hits,
        "naming the generated palette should change nothing, since Calepin \
         already painted both blocks: {matched}"
    );
}

/// A fence in a language Calepin cannot run still has to consume its slot in
/// the automatic `chunk-N` numbering, in the query pass and the render pass
/// alike. When only one pass counted it, every later chunk rendered its
/// predecessor's source (issue #108).
///
/// Both themes are exercised because they install different `raw` show rules:
/// the notebook theme adds the default chunk chrome, `theme = "typst"` leaves
/// the carriers bare.
#[test]
fn unrunnable_fences_do_not_shift_later_chunk_sources() {
    if !has_command("typst") || !has_pdftotext() {
        return;
    }

    for theme in ["typst", "calepin"] {
        let dir = typst_accessible_tempdir();
        std::fs::write(
            dir.path().join("paper.toml"),
            format!("theme = {theme:?}\n"),
        )
        .unwrap();
        std::fs::write(
            dir.path().join("paper.typ"),
            r#"#import "/.calepin/calepin.typ" as calepin

#show: calepin.document
#calepin.setup(echo: true)

// Stand in for packages such as Codly, which claim and rebuild raw blocks.
#show raw.where(block: true): it => context {
  it.lines.map(line => line.body).join(linebreak())
}

```rust
RUST_SOURCE_MARKER
```

```python
PYTHON_SOURCE_MARKER = 1
```

// Not rewritten in the staged source, so this one reaches the show rules as an
// ordinary raw element.
#block[
```rust
NESTED_SOURCE_MARKER
```
]
"#,
        )
        .unwrap();

        let output = Command::new(calepin_bin())
            .args([
                "compile",
                "paper.typ",
                "paper.pdf",
                "--config",
                "paper.toml",
                "--quiet",
            ])
            .current_dir(dir.path())
            .output()
            .expect("failed to run calepin compile");
        assert!(
            output.status.success(),
            "compile failed under theme {theme}:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );

        let text = Command::new("pdftotext")
            .arg(dir.path().join("paper.pdf"))
            .arg("-")
            .output()
            .expect("failed to run pdftotext");
        let extracted = String::from_utf8(text.stdout).unwrap();
        for marker in [
            "RUST_SOURCE_MARKER",
            "PYTHON_SOURCE_MARKER",
            "NESTED_SOURCE_MARKER",
        ] {
            assert_eq!(
                extracted.matches(marker).count(),
                1,
                "`{marker}` under theme {theme}: {extracted}"
            );
        }
    }
}

/// Blocks Calepin does not run are rendered by Calepin rather than handed back
/// untouched. Handing them back needed a flag flipped around where the element
/// sat on the page, and a flag read by position cannot settle when the position
/// is what the layout is still deciding: Typst ran out of attempts and took
/// whichever branch its last pass happened to hold, so the same source could
/// render a block as a chunk or as plain code.
#[test]
fn unrun_fences_do_not_stall_layout_convergence() {
    if !has_command("typst") {
        return;
    }

    let dir = typst_accessible_tempdir();
    let mut source = String::from(
        r#"#import "/.calepin/calepin.typ" as calepin

#show: calepin.document
#calepin.setup(echo: true)

= Tokens
"#,
    );
    // Several unrun languages, spaced out enough to span more than one page:
    // the failure only appeared once blocks moved between pages across passes.
    for body in [
        "```css\n:root { --a: #f6f7f9; }\n```",
        "```text\none\ntwo\n```",
        "```toml\nextends = \"typst\"\n```",
        "```html\n<main class=\"page\"></main>\n```",
        "```sh\ncalepin compile notebook.typ\n```",
    ] {
        source.push_str("\n#lorem(60)\n\n");
        source.push_str(body);
        source.push('\n');
    }
    source.push_str("\n#lorem(60)\n");
    std::fs::write(dir.path().join("paper.typ"), source).unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("did not converge"),
        "unrun fences left the document unconverged:\n{stderr}"
    );
}

#[test]
fn compile_resolves_relative_paths_from_the_document_directory() {
    if !has_command("typst") || !has_pdftotext() {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::create_dir_all(dir.path().join("lib")).unwrap();
    std::fs::write(
        dir.path().join("helpers.typ"),
        "#let shout(body) = upper(body)\n",
    )
    .unwrap();
    std::fs::write(dir.path().join("lib/deep.typ"), "#let depth = [NESTED]\n").unwrap();
    std::fs::write(dir.path().join("numbers.csv"), "value\nCSVCELL\n").unwrap();
    std::fs::write(
        dir.path().join("paper.typ"),
        r#"#import "helpers.typ": shout
#import "lib/deep.typ": depth

#shout[sibling] #depth #csv("numbers.csv").at(1).at(0)
"#,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let text = Command::new("pdftotext")
        .arg(dir.path().join("paper.pdf"))
        .arg("-")
        .output()
        .unwrap();
    let extracted = String::from_utf8(text.stdout).unwrap();
    for expected in ["SIBLING", "NESTED", "CSVCELL"] {
        assert!(
            extracted.contains(expected),
            "relative path should resolve next to the document, missing {expected}: {extracted}"
        );
    }
}

#[test]
fn panels_of_a_multi_plot_chunk_are_individually_referenceable() {
    // Each panel is a sub-figure lettered within its parent, so `@fig-x-2`
    // resolves to "Figure 1b" and the parent keeps a single figure number.
    if !has_command("typst") || !has_command("Rscript") || !has_pdftotext() {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r#"#import ".calepin/calepin.typ" as calepin

#show: calepin.document
#calepin.setup(echo: false, eval: true)

We mention @fig-diag, @fig-diag-1 and @fig-diag-2.

#calepin.chunk(
  label: "fig-diag",
  fig-caption: [PARENTCAPTION],
  fig-subcaptions: ("Residuals", "QQ"),
)[```r
plot(1:3)
plot(3:1)
```]

#calepin.chunk(fig-caption: [LATERCAPTION])[```r
plot(1:5)
```]
"#,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "panel references should resolve:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let text = Command::new("pdftotext")
        .arg(dir.path().join("paper.pdf"))
        .arg("-")
        .output()
        .unwrap();
    let extracted = String::from_utf8_lossy(&text.stdout).to_string();
    assert!(
        extracted.contains("Figure 1a") && extracted.contains("Figure 1b"),
        "a panel reference should carry both the parent number and its letter: {extracted}"
    );
    assert!(
        extracted.contains("(a) Residuals") && extracted.contains("(b) QQ"),
        "a panel caption should letter the text it was given: {extracted}"
    );
    assert!(
        extracted.contains("Figure 2: LATERCAPTION"),
        "panels should not consume their parent's figure numbers: {extracted}"
    );
}

#[test]
fn multi_plot_chunk_without_labels_or_subcaptions_gets_no_panel_letters() {
    // Panels only become sub-figures when they can be referenced or captioned.
    // A plain multi-plot chunk keeps its bare grid.
    if !has_command("typst") || !has_command("Rscript") || !has_pdftotext() {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r#"#import ".calepin/calepin.typ" as calepin

#calepin.setup(echo: false, eval: true)

#calepin.chunk(fig-caption: [PLAINCAPTION])[```r
plot(1:3)
plot(3:1)
```]
"#,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let text = Command::new("pdftotext")
        .arg(dir.path().join("paper.pdf"))
        .arg("-")
        .output()
        .unwrap();
    let extracted = String::from_utf8_lossy(&text.stdout).to_string();
    assert!(
        extracted.contains("PLAINCAPTION"),
        "the parent caption should still render: {extracted}"
    );
    assert!(
        !extracted.contains("(a)") && !extracted.contains("(b)"),
        "an unlabeled, uncaptioned grid should get no panel letters: {extracted}"
    );
}

#[test]
fn tbl_and_lst_labels_resolve_with_their_own_counters() {
    // `tbl-` anchors the chunk's non-image output as a table; `lst-` anchors the
    // echoed source as a listing. Each uses its own Typst counter, so a document
    // with one of each has both a "Table 1" and a "Listing 1".
    if !has_command("typst") || !has_command("Rscript") || !has_pdftotext() {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r#"#import ".calepin/calepin.typ" as calepin

#calepin.setup(echo: true, eval: true)

We mention @tbl-nums and @lst-code here.

#calepin.chunk(label: "tbl-nums", tbl-caption: [TABLECAPTION], echo: false)[```r
cat("a,b\n1,2\n")
```]

#calepin.chunk(label: "lst-code", lst-caption: [LISTINGCAPTION])[```r
x <- 1 + 1
```]
"#,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "tbl-/lst- labels should resolve:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let text = Command::new("pdftotext")
        .arg(dir.path().join("paper.pdf"))
        .arg("-")
        .output()
        .unwrap();
    let extracted = String::from_utf8_lossy(&text.stdout).to_string();
    assert!(
        extracted.contains("Table 1") && extracted.contains("Listing 1"),
        "each kind should number from its own counter: {extracted}"
    );
    assert!(
        extracted.contains("TABLECAPTION") && extracted.contains("LISTINGCAPTION"),
        "both captions should render: {extracted}"
    );
}

#[test]
fn chunk_printing_its_own_figure_keeps_the_document_numbering_consecutive() {
    // Packages such as tinytable print a complete `#figure(kind: table)` of
    // their own. Wrapping that in a second figure would take a counter step,
    // numbering the reference and the printed caption one apart, so the chunk
    // labels the figure its code produced instead.
    if !has_command("typst") || !has_command("Rscript") || !has_pdftotext() {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r#"#import ".calepin/calepin.typ" as calepin

#calepin.setup(echo: false, eval: true)

#calepin.chunk(label: "tbl-own", results: "typst")[```r
cat('#figure(table(columns: 1, [a]), caption: [INNERCAPTION], kind: table)\n')
```]

#figure(table(columns: 1, [b]), caption: [NEXTCAPTION], kind: table) <tbl-next>

We mention @tbl-own and @tbl-next here.
"#,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "a chunk that prints its own figure should still resolve its label:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let text = Command::new("pdftotext")
        .arg(dir.path().join("paper.pdf"))
        .arg("-")
        .output()
        .unwrap();
    let extracted = String::from_utf8_lossy(&text.stdout).to_string();
    assert!(
        extracted.contains("Table 1: INNERCAPTION"),
        "the chunk's own figure should carry the first table number: {extracted}"
    );
    assert!(
        extracted.contains("Table 2: NEXTCAPTION"),
        "the next table should follow it: {extracted}"
    );
    assert!(
        extracted.contains("Table 1 and Table 2"),
        "both references should resolve to the numbers shown: {extracted}"
    );
}

#[test]
fn chunks_without_tbl_or_lst_labels_render_no_extra_figures() {
    // The listing and table wrappers must not appear unless the chunk asks for
    // them: an ordinary chunk keeps its plain code block and output.
    if !has_command("typst") || !has_command("Rscript") || !has_pdftotext() {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r#"#import ".calepin/calepin.typ" as calepin

#calepin.setup(echo: true, eval: true)

#calepin.chunk()[```r
cat("PLAINOUTPUT\n")
```]
"#,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let text = Command::new("pdftotext")
        .arg(dir.path().join("paper.pdf"))
        .arg("-")
        .output()
        .unwrap();
    let extracted = String::from_utf8_lossy(&text.stdout).to_string();
    assert!(
        extracted.contains("PLAINOUTPUT"),
        "the chunk should still render its output: {extracted}"
    );
    assert!(
        !extracted.contains("Table 1") && !extracted.contains("Listing 1"),
        "an unlabeled chunk should consume no table or listing number: {extracted}"
    );
}

#[test]
fn labeled_chunk_with_output_between_plots_is_one_referenceable_figure() {
    // A chunk that prints between two plots splits its images into separate
    // batches. Each batch used to attach the chunk's cross-reference label, so
    // Typst refused the reference as ambiguous and the document failed to
    // compile. R flushes `cat()` between plot calls, which is what interleaves
    // the items; Python buffers its stdout ahead of the plots.
    if !has_command("typst") || !has_command("Rscript") || !has_pdftotext() {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r#"#import ".calepin/calepin.typ" as calepin

#calepin.setup(echo: false, eval: true)

We mention @fig-split here.

#calepin.chunk(label: "fig-split", fig-caption: [SPLITCAPTION])[```r
plot(1:3)
cat("BETWEEN\n")
plot(3:1)
```]
"#,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "a labeled chunk with output between plots should compile:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let text = Command::new("pdftotext")
        .arg(dir.path().join("paper.pdf"))
        .arg("-")
        .output()
        .unwrap();
    let extracted = String::from_utf8_lossy(&text.stdout).to_string();
    assert_eq!(
        extracted.matches("SPLITCAPTION").count(),
        1,
        "the chunk's caption names one figure, so it should appear once: {extracted}"
    );
    assert!(
        extracted.contains("Figure 1"),
        "the reference should resolve to the single figure: {extracted}"
    );
}

#[test]
fn captioned_chunk_with_output_between_plots_numbers_one_figure() {
    // Same split, without a label: no compile error, but the caption used to be
    // rendered once per batch and consume two figure numbers.
    if !has_command("typst") || !has_command("Rscript") || !has_pdftotext() {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r#"#import ".calepin/calepin.typ" as calepin

#calepin.setup(echo: false, eval: true)

#calepin.chunk(fig-caption: [ONLYCAPTION])[```r
plot(1:3)
cat("BETWEEN\n")
plot(3:1)
```]

#calepin.chunk(fig-caption: [NEXTCAPTION])[```r
plot(1:3)
```]
"#,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let text = Command::new("pdftotext")
        .arg(dir.path().join("paper.pdf"))
        .arg("-")
        .output()
        .unwrap();
    let extracted = String::from_utf8_lossy(&text.stdout).to_string();
    assert_eq!(
        extracted.matches("ONLYCAPTION").count(),
        1,
        "the caption should be rendered once: {extracted}"
    );
    assert!(
        extracted.contains("Figure 2: NEXTCAPTION"),
        "the split chunk should consume one figure number, not two: {extracted}"
    );
}

#[test]
fn compile_leaves_no_entry_files_behind_even_after_a_stray_run() {
    if !has_command("typst") {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(dir.path().join("paper.typ"), "Hello\n").unwrap();
    // A run killed mid-render, or one that failed and kept its entry files so
    // Typst error spans stayed resolvable, leaves these behind.
    let stray = dir.path().join(".calepin-entry.paper.source.typ");
    std::fs::write(&stray, "#let leftover = 1\n").unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    assert!(
        !stray.exists(),
        "a successful build should leave no generated entry files behind"
    );
}

#[test]
fn compile_keeps_entry_files_when_asked() {
    if !has_command("typst") {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(dir.path().join("paper.typ"), "Hello\n").unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "--quiet", "--keep-intermediates"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let kept = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|entry| entry.ok())
        .any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".calepin-entry.")
        });
    assert!(
        kept,
        "--keep-intermediates should leave the generated Typst source in place"
    );
}

#[test]
fn script_extraction_leaves_no_entry_files_behind() {
    // Script extraction still runs the preprocessor, which resolves `typst`
    // to read its version, so this needs the binary like its neighbours do.
    if !has_command("typst") {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(dir.path().join("paper.typ"), "```{python}\nprint(1)\n```\n").unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "--format", "script", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "script extraction failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let leaked = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|entry| entry.ok())
        .any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".calepin-entry.")
        });
    assert!(
        !leaked,
        "script extraction never renders, so it should stage nothing permanently"
    );
}

#[test]
fn website_build_resolves_relative_paths_from_each_page_directory() {
    if !has_command("typst") {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::create_dir_all(dir.path().join("sub")).unwrap();
    std::fs::write(
        dir.path().join("calepin.toml"),
        "title = \"Relative paths\"\n\n[pages]\nexclude = [\"shared.typ\", \"sub/local.typ\"]\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("shared.typ"),
        "#let shared = [SHAREDHELPER]\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("sub/local.typ"),
        "#let local = [LOCALHELPER]\n",
    )
    .unwrap();
    std::fs::write(dir.path().join("index.typ"), "= Home\n").unwrap();
    std::fs::write(
        dir.path().join("sub/page.typ"),
        r#"#import "../shared.typ": shared
#import "local.typ": local

= Page

#shared #local
"#,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", ".", "_site", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "website build failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let page = std::fs::read_to_string(dir.path().join("_site/sub/page.html")).unwrap();
    assert!(
        page.contains("SHAREDHELPER"),
        "parent-relative import should resolve: {page}"
    );
    assert!(
        page.contains("LOCALHELPER"),
        "sibling import should resolve: {page}"
    );

    let entry_files = collect_entry_files_recursively(dir.path());
    assert!(
        entry_files.is_empty(),
        "website build should clean up its entry files: {entry_files:?}"
    );
}

#[test]
fn fig_align_places_captioned_figures_in_paged_output() {
    // Regression for GitHub issue #103
    // (https://github.com/vincentarelbundock/calepin/issues/103):
    // `fig-align: left`/`right` was ignored in PDF output
    // for captioned/labeled chunks, because a Typst `figure` centers itself and
    // ignores an outer `align()`. Assert the observable behavior: a left-aligned
    // figure's caption sits further left than a right-aligned one's.
    if !has_command("typst") || !has_command("Rscript") || !has_pdftotext() {
        return;
    }

    let dir = typst_accessible_tempdir();
    std::fs::write(
        dir.path().join("paper.typ"),
        r#"#import ".calepin/calepin.typ" as calepin

#calepin.setup(echo: false, eval: true)

#calepin.chunk(fig-align: left, fig-width: 40%, fig-caption: [LEFTALIGNEDCAPTION])[```r
plot(1:10)
```]

#calepin.chunk(fig-align: right, fig-width: 40%, fig-caption: [RIGHTALIGNEDCAPTION])[```r
plot(1:10)
```]
"#,
    )
    .unwrap();

    let output = Command::new(calepin_bin())
        .args(["compile", "paper.typ", "paper.pdf", "--quiet"])
        .current_dir(dir.path())
        .output()
        .expect("failed to run calepin compile");
    assert!(
        output.status.success(),
        "compile failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let text = Command::new("pdftotext")
        .arg("-layout")
        .arg(dir.path().join("paper.pdf"))
        .arg("-")
        .output()
        .expect("failed to run pdftotext");
    let extracted = String::from_utf8(text.stdout).unwrap();

    // `-layout` preserves horizontal position as leading whitespace, so the
    // caption's indentation tracks the figure's alignment.
    let indent = |needle: &str| -> usize {
        let line = extracted
            .lines()
            .find(|line| line.contains(needle))
            .unwrap_or_else(|| panic!("caption {needle} not found in:\n{extracted}"));
        line.len() - line.trim_start().len()
    };

    let left_indent = indent("LEFTALIGNEDCAPTION");
    let right_indent = indent("RIGHTALIGNEDCAPTION");
    assert!(
        left_indent < right_indent,
        "left-aligned caption ({left_indent}) should sit further left than \
         right-aligned caption ({right_indent}):\n{extracted}"
    );
}

fn collect_entry_files_recursively(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries.filter_map(|entry| entry.ok()) {
        let path = entry.path();
        if path.is_dir() {
            out.extend(collect_entry_files_recursively(&path));
        } else if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with(".calepin-entry."))
        {
            out.push(path);
        }
    }
    out
}

#[test]
fn included_chunk_images_in_execution_directory_invalidate_export_and_compile() {
    if !has_command("typst") || !has_command("python3") {
        return;
    }
    let dir = typst_accessible_tempdir();
    let root = dir.path();
    std::fs::create_dir(root.join("data")).unwrap();
    std::fs::write(
        root.join("paper.typ"),
        r#"#import "/.calepin/calepin.typ" as calepin
#show: calepin.document
#include "part.typ"
"#,
    )
    .unwrap();
    std::fs::write(
        root.join("part.typ"),
        r#"```python
from pathlib import Path
print(Path('a.svg').stat().st_size + Path("b.svg").stat().st_size)
```
"#,
    )
    .unwrap();
    let svg = r#"<svg width="10" height="10"/>"#;
    for name in ["a.svg", "b.svg"] {
        std::fs::write(root.join("data").join(name), svg).unwrap();
    }
    let run = |command: &str| {
        Command::new(calepin_bin())
            .args([command, "paper.typ", "--execute-dir", "data"])
            .current_dir(root)
            .output()
            .unwrap()
    };
    for (index, name) in ["a.svg", "b.svg"].into_iter().enumerate() {
        let compiled = run("compile");
        assert!(
            compiled.status.success(),
            "{}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        std::fs::write(root.join("data").join(name), format!("{svg} ")).unwrap();
        let stale = run("export");
        assert!(!stale.status.success());
        assert!(String::from_utf8_lossy(&stale.stderr).contains("stale"));
        let compiled = run("compile");
        assert!(
            compiled.status.success(),
            "{}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        let record: serde_json::Value = serde_json::from_slice(
            &std::fs::read(root.join(".calepin/paper/results.ipynb")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            record["cells"][0]["outputs"][0]["text"],
            format!("{}\n", 2 * svg.len() + index + 1)
        );
    }
}
