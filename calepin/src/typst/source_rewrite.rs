//! Adapts a document to the local library before Typst compiles it.
//!
//! Typst's own parser finds the places to change, so comments, strings and
//! listings are never mistaken for code. Everything else stays as written,
//! including line numbers.

use std::collections::HashSet;
use std::ops::Range;

use typst_syntax::ast::{self, AstNode};
use typst_syntax::{parse, LinkedNode, SyntaxKind};

use crate::typst::runtime::typst_string;
use crate::utils::typst_source::visit;

const RUNTIME_IMPORT_LEGACY: &str = "_calepin/calepin.typ";
/// The name of the library in the files that Calepin compiles.
pub(crate) const LIBRARY_ALIAS: &str = "calepin_runtime";
const DEFAULT_NAME: &str = "calepin";
const PREVIEW_IMPORT_PREFIX: &str = "@preview/calepin:";

/// Authors can call `calepin.setup` or `calepin.chunk` without an import. A
/// document that imports Calepin itself, under any name, is left as it is.
pub(crate) fn adapt_document(source: &str, library: &str) -> String {
    let (text, imports_calepin) = rewrite_source(source, library);
    if imports_calepin {
        return text;
    }
    format!(
        "#import {} as {DEFAULT_NAME}\n{text}",
        typst_string(library)
    )
}

pub(crate) fn adapt_theme(source: &str, library: &str) -> String {
    rewrite_source(source, library).0
}

/// Returns the new source, and whether it imports Calepin.
fn rewrite_source(source: &str, runtime_import: &str) -> (String, bool) {
    let mut source = lengthen_fences(source);
    let tree = parse(&source);
    let root = LinkedNode::new(&tree);
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();

    let (imports, stores) = calepin_imports(&root, runtime_import);
    let imports_calepin = !imports.is_empty();
    for path in imports {
        edits.push((path, typst_string(runtime_import)));
    }

    visit(&root, &mut |node| {
        if is_store_set(node, &stores) {
            edits.push((node.range().end..node.range().end, "_".to_string()));
        } else if let Some(fence) = Fence::find(node, &source) {
            fence.rewrite(&source, &mut edits);
        }
    });

    edits.sort_by_key(|(range, _)| (range.start, range.end));
    for (range, text) in edits.into_iter().rev() {
        source.replace_range(range, &text);
    }
    (source, imports_calepin)
}

/// Where the paths of the imports of Calepin are, and the names of its store.
fn calepin_imports(
    root: &LinkedNode,
    runtime_import: &str,
) -> (Vec<Range<usize>>, HashSet<String>) {
    let mut paths = Vec::new();
    let mut stores = HashSet::new();
    visit(root, &mut |node| {
        let Some(import) = node.cast::<ast::ModuleImport>() else {
            return;
        };
        let Some(path) = node.children().find(|child| child.is::<ast::Str>()) else {
            return;
        };
        let value = path.cast::<ast::Str>().expect("a string").get();
        if is_calepin_runtime_import(&value, runtime_import) {
            collect_store_names(import, &mut stores);
            paths.push(path.range());
        }
    });
    if paths.is_empty() {
        stores.insert(format!("{DEFAULT_NAME}.store"));
    }
    (paths, stores)
}

/// Matches `calepin.store.set`. `set` is a keyword, so the library cannot
/// define a function with that name, and calls it `set_`.
fn is_store_set(node: &LinkedNode, stores: &HashSet<String>) -> bool {
    node.cast::<ast::FieldAccess>().is_some_and(|access| {
        let target = access.target().to_untyped().full_text();
        access.field().get() == "set" && stores.contains(target.as_str())
    })
}

/// Whether the document uses `calepin.store.set`, which plain Typst rejects.
pub(crate) fn uses_store_set(source: &str) -> bool {
    let tree = parse(source);
    let root = LinkedNode::new(&tree);
    let (_, stores) = calepin_imports(&root, "");
    let mut found = false;
    visit(&root, &mut |node| found |= is_store_set(node, &stores));
    found
}

/// The names under which this import makes the store available.
fn collect_store_names(import: ast::ModuleImport, stores: &mut HashSet<String>) {
    if let Some(name) = import.new_name() {
        stores.insert(format!("{}.store", name.get()));
    }
    match import.imports() {
        None if import.new_name().is_none() => {
            stores.insert(format!("{DEFAULT_NAME}.store"));
        }
        None => {}
        Some(ast::Imports::Wildcard) => {
            stores.insert("store".to_string());
        }
        Some(ast::Imports::Items(items)) => stores.extend(
            items
                .iter()
                .filter(|item| item.original_name().get() == "store")
                .map(|item| item.bound_name().get().to_string()),
        ),
    }
}

/// A fenced block in the text of a document. Blocks passed to a function as
/// code are not included.
struct Fence<'a> {
    range: Range<usize>,
    ticks: usize,
    /// The word after the opening fence. Typst itself stops at a dot, so it
    /// reads `julia-1.2` as `julia-1`.
    tag: &'a str,
    /// Where the tag ends.
    tag_end: usize,
    lang: Option<String>,
    starts_line: bool,
    in_chunk_call: bool,
}

impl<'a> Fence<'a> {
    fn find(node: &LinkedNode, source: &'a str) -> Option<Self> {
        let raw = node.cast::<ast::Raw>()?;
        if !raw.block() || node.parent_kind() != Some(SyntaxKind::Markup) {
            return None;
        }
        let range = node.range();
        let text = &source[range.clone()];
        let ticks = leading_backtick_count(text);
        let opening = text[ticks..].lines().next().unwrap_or_default();
        let tag = opening.split_whitespace().next()?;
        let tag_end = range.start + ticks + opening.find(tag)? + tag.len();
        let mut ancestor = node.parent().cloned();
        let mut in_chunk_call = false;
        while let Some(parent) = ancestor {
            in_chunk_call |=
                parent
                    .cast::<ast::FuncCall>()
                    .is_some_and(|call| match call.callee() {
                        ast::Expr::Ident(name) => name.get() == "chunk",
                        ast::Expr::FieldAccess(access) => access.field().get() == "chunk",
                        _ => false,
                    });
            ancestor = parent.parent().cloned();
        }
        Some(Self {
            starts_line: line_before(source, range.start).trim().is_empty(),
            range,
            ticks,
            tag,
            tag_end,
            lang: raw.lang().map(|lang| lang.get().to_string()),
            in_chunk_call,
        })
    }

    /// Calls the library in place of the fence. This does not depend on show
    /// rules, so a document's own rules for listings cannot replace a chunk.
    fn rewrite(&self, source: &str, edits: &mut Vec<(Range<usize>, String)>) {
        let end = self.range.end;
        let (function, tail) = if self.in_chunk_call {
            if !self.tag.contains('.') {
                return;
            }
            ("_fence", end..end)
        } else if self.starts_line && !matches!(self.tag, "typ" | "typst") {
            ("_fenced-chunk", end..end)
        } else {
            return;
        };
        let label = (!self.in_chunk_call)
            .then(|| trailing_label(source, end))
            .flatten();
        let (tail, label) = match label {
            Some((name, label_end)) => (end..label_end, format!(", label: {}", typst_string(name))),
            None => (tail, String::new()),
        };
        edits.push((
            self.range.start..self.range.start,
            format!("#{LIBRARY_ALIAS}.{function}({}, ", typst_string(self.tag)),
        ));
        if self.lang.as_deref() != Some(self.tag) {
            // Any word Typst reads whole will do: the call names the engine.
            edits.push((self.range.start + self.ticks..self.tag_end, "x".to_string()));
        }
        edits.push((tail, format!("{label});")));
    }
}

/// The label that follows a closing fence, and where it ends.
fn trailing_label(source: &str, fence_end: usize) -> Option<(&str, usize)> {
    let tail = source[fence_end..].lines().next()?;
    let name = tail.trim().strip_prefix('<')?.strip_suffix('>')?;
    (!name.is_empty() && name.trim() == name && !name.contains(['<', '>']))
        .then(|| (name, fence_end + tail.trim_end().len()))
}

fn leading_backtick_count(value: &str) -> usize {
    value.chars().take_while(|ch| *ch == '`').count()
}

fn is_closing_fence(line: &str, fence_len: usize) -> bool {
    let closing_len = leading_backtick_count(line);
    let rest = line[closing_len..].trim_start();
    closing_len >= fence_len && (rest.is_empty() || rest.starts_with('<'))
}

fn line_before(source: &str, offset: usize) -> &str {
    &source[source[..offset].rfind('\n').map_or(0, |index| index + 1)..offset]
}

/// Code may contain backticks, as in `print("```")`. Typst ends the block there,
/// but Calepin has always looked for a closing fence on its own line. A longer
/// fence makes both agree.
pub(crate) fn lengthen_fences(source: &str) -> String {
    let mut source = source.to_string();
    let mut from = 0;
    loop {
        let tree = parse(&source);
        let mut early = None;
        visit(&LinkedNode::new(&tree), &mut |node| {
            if early.is_none() && node.offset() >= from {
                early = Fence::find(node, &source).and_then(|fence| fence.real_close(&source));
            }
        });
        let Some((opening, closing)) = early else {
            return source;
        };
        let longest = source[opening.end..closing.start]
            .split(|ch| ch != '`')
            .map(str::len)
            .max()
            .unwrap_or(0);
        let ticks = "`".repeat(longest + 1);
        from = opening.end;
        source.replace_range(closing, &ticks);
        source.replace_range(opening, &ticks);
    }
}

impl Fence<'_> {
    /// The opening and closing fences, when Typst ends this block too early.
    fn real_close(&self, source: &str) -> Option<(Range<usize>, Range<usize>)> {
        let end = self.range.end;
        if !self.starts_line || line_before(source, end - self.ticks).trim().is_empty() {
            return None;
        }
        let mut offset = end + source[end..].find('\n')? + 1;
        for line in source[offset..].split_inclusive('\n') {
            let trimmed = line.trim_start();
            let ticks = leading_backtick_count(trimmed);
            if ticks >= self.ticks {
                let start = offset + line.len() - trimmed.len();
                return is_closing_fence(trimmed, self.ticks).then_some((
                    self.range.start..self.range.start + self.ticks,
                    start..start + ticks,
                ));
            }
            offset += line.len();
        }
        None
    }
}

fn is_calepin_runtime_import(value: &str, runtime_import: &str) -> bool {
    // A Typst Universe import of the fallback shim is swapped for the local
    // runtime whenever Calepin drives the compile, so one import line serves
    // both plain `typst` and `calepin compile`.
    if value.strip_prefix(PREVIEW_IMPORT_PREFIX).is_some() {
        return true;
    }
    if matches!(
        value,
        ".calepin/calepin.typ"
            | RUNTIME_IMPORT_LEGACY
            | "/.calepin/calepin.typ"
            | "/_calepin/calepin.typ"
    ) || value == runtime_import
    {
        return true;
    }

    let Some(runtime_dir) = runtime_import.strip_suffix("calepin.typ") else {
        return false;
    };
    let absolute_value;
    let value = if value.starts_with('/') {
        value
    } else {
        absolute_value = format!("/{value}");
        &absolute_value
    };
    let Some(notebook_path) = value.strip_prefix(runtime_dir) else {
        return false;
    };
    let components = notebook_path.split('/').collect::<Vec<_>>();
    components.len() >= 2
        && components.last() == Some(&"calepin.typ")
        && components[..components.len() - 1]
            .iter()
            .all(|component| !component.is_empty() && !matches!(*component, "." | ".."))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIBRARY: &str = "/.calepin/calepin.typ";

    fn stage(source: &str) -> String {
        adapt_document(source, LIBRARY)
    }

    /// Nothing changed, apart from the import that every document receives.
    fn assert_untouched(source: &str) {
        let staged = stage(source);
        assert!(staged.ends_with(source), "{staged}");
        assert!(!staged.contains(LIBRARY_ALIAS), "{staged}");
    }

    #[test]
    fn every_way_to_import_calepin_reaches_the_local_library() {
        for path in [
            "@preview/calepin:0.1.0",
            "@preview/calepin:9.8.7",
            ".calepin/calepin.typ",
            "/.calepin/calepin.typ",
            "/_calepin/calepin.typ",
            "/custom/calepin.typ",
            "/custom/chapters/intro/calepin.typ",
        ] {
            for tail in ["", " as cp", ": chunk, inline", ": *"] {
                let source =
                    format!("#metadata(\"https://x.org\") #import \"{path}\"{tail}\nText\n");
                let staged = adapt_document(&source, "/custom/calepin.typ");
                let expected = format!(
                    "#metadata(\"https://x.org\") #import \"/custom/calepin.typ\"{tail}\nText\n"
                );
                assert_eq!(staged, expected);
            }
        }
    }

    #[test]
    fn other_imports_and_quoted_code_stay_as_written() {
        assert_untouched("#import \"@preview/other:1.0.0\" as other\n");
        assert_untouched("#import \"/.calepin/../other/calepin.typ\" as other\n");
        assert_untouched("// #import \"@preview/calepin:0.1.0\"\n");
        assert_untouched("/*\n#import \"@preview/calepin:0.1.0\"\n```python\n1\n```\n*/\n");
        assert_untouched("```typ\n#import \"@preview/calepin:0.1.0\"\n```\n");
        assert_untouched("````typ\n```r\nplot(1)\n```<fig-example>\n````\n");
        assert_untouched("```\nno language\n```\n");
        assert_untouched("#let marker = \"#calepin.store.set(1)\"\n`#calepin.store.set(1)`\n");
    }

    #[test]
    fn documents_without_an_import_receive_one() {
        let import = "#import \"/.calepin/calepin.typ\" as calepin\n";
        assert!(stage("#calepin.setup()\n").starts_with(import));
        assert!(stage("// #import \".calepin/calepin.typ\"\n").starts_with(import));
        let named = "#import \"/.calepin/calepin.typ\" as cp\n#cp.setup()\n";
        assert_eq!(stage(named), named);
    }

    #[test]
    fn store_set_follows_the_name_of_the_store() {
        for (import, call) in [
            ("", "calepin.store.set"),
            ("#import \".calepin/calepin.typ\"\n", "calepin.store.set"),
            ("#import \".calepin/calepin.typ\" as cp\n", "cp.store.set"),
            ("#import \".calepin/calepin.typ\": store\n", "store.set"),
            ("#import \".calepin/calepin.typ\": store as s\n", "s.set"),
            ("#import \".calepin/calepin.typ\": *\n", "store.set"),
        ] {
            let staged = stage(&format!(
                "{import}#{call}(\n  \"n\", 1)\n#{{ {call}(\"m\", 2) }}\n"
            ));
            assert_eq!(staged.matches(&format!("{call}_(")).count(), 2, "{staged}");
        }
        assert_untouched("#other.store.set(\"n\", 1)\n");
    }

    /// What the library receives for each fence: engine, label and code.
    fn fences(source: &str) -> Vec<(String, Option<String>, String)> {
        let staged = stage(source);
        let tree = parse(&staged);
        let mut found = Vec::new();
        visit(&LinkedNode::new(&tree), &mut |node| {
            let Some(call) = node.cast::<ast::FuncCall>() else {
                return;
            };
            let callee = call.callee().to_untyped().full_text();
            if !callee.starts_with(LIBRARY_ALIAS) {
                return;
            }
            let (mut engine, mut label, mut code) = (None, None, None);
            for argument in call.args().items() {
                match argument {
                    ast::Arg::Pos(ast::Expr::Str(value)) => engine = Some(value.get().to_string()),
                    ast::Arg::Pos(ast::Expr::Raw(raw)) => {
                        let lines = raw.lines().map(|line| line.get().to_string());
                        code = Some(lines.collect::<Vec<_>>().join("\n"));
                    }
                    ast::Arg::Named(named) => match named.expr() {
                        ast::Expr::Str(value) => label = Some(value.get().to_string()),
                        other => panic!("{other:?}"),
                    },
                    other => panic!("{other:?}"),
                }
            }
            found.push((engine.unwrap(), label, code.unwrap()));
        });
        found
    }

    fn chunk(engine: &str, label: Option<&str>, code: &str) -> (String, Option<String>, String) {
        (engine.into(), label.map(Into::into), code.into())
    }

    #[test]
    fn fences_reach_the_library_with_engine_label_and_code() {
        for engine in ["python", "r", "sh", "mermaid", "rust", "julia-1.2", "c++"] {
            assert_eq!(
                fences(&format!("Text\n```{engine}\n.2\n  1\n```\nText\n")),
                [chunk(engine, None, ".2\n  1")]
            );
        }
        assert_eq!(
            fences("``` r\nplot(1)\n``` <fig-plot>\n\n#block[\n  ```r\n  1\n  ```<plot>\n]\n"),
            [
                chunk("r", Some("fig-plot"), "plot(1)"),
                chunk("r", Some("plot"), "1")
            ]
        );
    }

    #[test]
    fn fences_stay_in_their_list_item() {
        let staged = adapt_document("- One\n\n  ```r\n  1\n  ```\n\n- Two\n", LIBRARY);
        let tree = parse(&staged);
        let mut inside = false;
        visit(&LinkedNode::new(&tree), &mut |node| {
            inside |= node.kind() == SyntaxKind::ListItem
                && node.get().full_text().contains(LIBRARY_ALIAS);
        });
        assert!(inside, "{staged}");
    }

    #[test]
    fn code_may_contain_fences() {
        assert_eq!(
            fences(
                "```python\nprint(\"```\")\nx = \"````\"\n``` <fig-a>\n\n```r\n1 # ```\n```\nText\n"
            ),
            [
                chunk("python", Some("fig-a"), "print(\"```\")\nx = \"````\""),
                chunk("r", None, "1 # ```")
            ]
        );
        // Closing a block at the end of its last line is valid Typst.
        assert_eq!(
            fences("```python\nprint(1)```\n\n```python\nprint(2)\n```\n"),
            [
                chunk("python", None, "print(1)"),
                chunk("python", None, "print(2)")
            ]
        );
    }

    #[test]
    fn explicit_chunks_keep_their_own_fence() {
        assert_untouched("#calepin.chunk(\"python\")[\n```python\n1\n```\n]\n");
        assert_untouched("#calepin.chunk(\"python\", [\n```python\n1\n```\n])\n");
        assert_eq!(
            fences("#python_figure()[```python\n1\n```]\n\n```python\n2\n```\n"),
            [chunk("python", None, "2")]
        );
        assert_eq!(
            fences("#calepin.chunk(label: \"v\")[```julia-1.2\n.2\n```]\n"),
            [chunk("julia-1.2", None, ".2")]
        );
    }
}
