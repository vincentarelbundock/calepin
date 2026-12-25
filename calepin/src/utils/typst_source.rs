//! Reads facts from Typst source with Typst's own parser, without running it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use typst_syntax::ast::{self, AstNode};
use typst_syntax::{parse, LinkedNode, SyntaxKind, SyntaxNode};

use crate::typst::runtime::GENERATED_HEADER;

pub fn visit(node: &LinkedNode, action: &mut impl FnMut(&LinkedNode)) {
    action(node);
    for child in node.children() {
        visit(&child, action);
    }
}

/// Calls to `name` in the text of a document, such as `#link(...)`.
pub fn text_calls(source: &str, name: &str, mut action: impl FnMut(&LinkedNode, ast::Args)) {
    let tree = parse(source);
    visit(&LinkedNode::new(&tree), &mut |node| {
        if node.prev_sibling_kind() != Some(SyntaxKind::Hash) {
            return;
        }
        if let Some(call) = node.cast::<ast::FuncCall>() {
            if matches!(call.callee(), ast::Expr::Ident(callee) if callee.get() == name) {
                action(node, call.args());
            }
        }
    });
}

/// The first argument, when it is a string written out in the source.
pub fn first_string(args: ast::Args) -> Option<String> {
    match args.items().next()? {
        ast::Arg::Pos(ast::Expr::Str(value)) => Some(value.get().to_string()),
        _ => None,
    }
}

/// Whether the chunks of a document could depend on its fonts, because it
/// measures something or asks where something is. Reads the document and the
/// local files that it includes or imports. When in doubt, the answer is yes.
pub fn depends_on_fonts(file: &Path, root: &Path) -> bool {
    let mut seen = BTreeSet::new();
    let mut files = vec![file.to_path_buf()];
    while let Some(file) = files.pop() {
        if !seen.insert(file.clone()) {
            continue;
        }
        let Ok(source) = std::fs::read_to_string(&file) else {
            return true;
        };
        // Calepin's own library measures things, but not to build chunks.
        if source.starts_with(GENERATED_HEADER) {
            continue;
        }
        let mut unknown = false;
        // Names that stand for a module, so importing from them reads no file.
        let mut modules: BTreeSet<String> = STANDARD_MODULES.map(String::from).into();
        visit(&LinkedNode::new(&parse(&source)), &mut |node| {
            let source = match node.kind() {
                SyntaxKind::Ident => {
                    unknown |= LAYOUT_FUNCTIONS.contains(&node.leaf_text().as_str());
                    return;
                }
                SyntaxKind::ModuleInclude => node.cast().map(ast::ModuleInclude::source),
                SyntaxKind::ModuleImport => node.cast().map(ast::ModuleImport::source),
                _ => return,
            };
            match source {
                Some(ast::Expr::Str(path)) => {
                    let path = path.get();
                    let package = path.starts_with("@preview/calepin:");
                    let calepin = package || path.ends_with("/calepin.typ");
                    if let Some(import) = node.cast::<ast::ModuleImport>() {
                        modules.extend(module_names(import, calepin));
                    }
                    if !path.starts_with('@') {
                        files.extend(local_file(&path, &file, root));
                    } else if !package {
                        unknown = true;
                    }
                }
                Some(source) if node.kind() == SyntaxKind::ModuleImport => {
                    let text = source.to_untyped().full_text();
                    let name = text.split('.').next().unwrap_or_default();
                    unknown |= !modules.contains(name);
                }
                // The path is only known once the document runs.
                _ => unknown = true,
            }
        });
        if unknown {
            return true;
        }
    }
    false
}

/// The ways to learn about the size or place of something, and `eval`, which
/// could hide any of them.
const LAYOUT_FUNCTIONS: [&str; 7] = [
    "measure", "layout", "here", "locate", "location", "counter", "eval",
];

const STANDARD_MODULES: [&str; 8] = ["calc", "emoji", "html", "math", "pdf", "std", "sym", "sys"];

/// The names that this import gives to modules. The library of Calepin also
/// contains modules, such as `elements`.
fn module_names(import: ast::ModuleImport, calepin: bool) -> Vec<String> {
    let mut names = Vec::new();
    match (import.new_name(), import.imports()) {
        (Some(name), _) => names.push(name.get().to_string()),
        (None, None) => names.extend(import.bare_name().ok().map(|name| name.to_string())),
        _ => {}
    }
    if let (true, Some(ast::Imports::Items(items))) = (calepin, import.imports()) {
        names.extend(items.iter().map(|item| item.bound_name().get().to_string()));
    }
    names
}

fn local_file(path: &str, from: &Path, root: &Path) -> Option<PathBuf> {
    match path.strip_prefix('/') {
        Some(path) => Some(root.join(path)),
        None => Some(from.parent()?.join(path)),
    }
}

pub fn line_number(source: &str, offset: usize) -> usize {
    source[..offset].matches('\n').count() + 1
}

/// The words a reader sees, on one line. Of a call such as
/// `#link("https://example.com")[a link]`, only the content remains.
pub fn plain_text(node: &SyntaxNode) -> String {
    let mut out = String::new();
    push_plain_text(node, &mut out);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn push_plain_text(node: &SyntaxNode, out: &mut String) {
    match node.kind() {
        SyntaxKind::Text | SyntaxKind::SmartQuote | SyntaxKind::Link => {
            out.push_str(node.leaf_text());
        }
        SyntaxKind::Space | SyntaxKind::Parbreak | SyntaxKind::Linebreak => out.push(' '),
        SyntaxKind::Escape => out.extend(node.cast::<ast::Escape>().map(ast::Escape::get)),
        SyntaxKind::Shorthand => {
            out.extend(node.cast::<ast::Shorthand>().map(ast::Shorthand::get));
        }
        SyntaxKind::Raw => {
            for line in node
                .cast::<ast::Raw>()
                .into_iter()
                .flat_map(ast::Raw::lines)
            {
                out.push_str(line.get());
                out.push(' ');
            }
            out.pop();
        }
        SyntaxKind::Ref | SyntaxKind::Equation => out.push_str(&node.full_text()),
        SyntaxKind::FuncCall => {
            let args = node.cast::<ast::FuncCall>().map(|call| call.args());
            let children = args.map(|args| args.to_untyped().children());
            let content = children.into_iter().flatten().rev();
            let content = content.take_while(|child| child.kind() == SyntaxKind::ContentBlock);
            for block in content.collect::<Vec<_>>().into_iter().rev() {
                push_plain_text(block, out);
            }
        }
        SyntaxKind::Markup
        | SyntaxKind::ContentBlock
        | SyntaxKind::Strong
        | SyntaxKind::Emph
        | SyntaxKind::Heading => {
            for child in node.children() {
                push_plain_text(child, out);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fonts_matter_only_where_something_is_measured() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("paper.typ");
        for (name, source) in [
            ("parts/plain.typ", "Text"),
            ("parts/measured.typ", "#context measure[Text].width"),
            (
                ".calepin/calepin.typ",
                &format!("{GENERATED_HEADER}#import \"runtime/lib.typ\": *"),
            ),
            ("lib/calepin.typ", "#let width = measure"),
        ] {
            let path = root.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, source).unwrap();
        }
        let library = "#import \"/.calepin/calepin.typ\"";
        for (source, expected) in [
            ("#set text(font: \"Inter\")\nI measure here.", false),
            ("#include \"parts/plain.typ\"", false),
            (library, false),
            (
                &format!("{library}: elements\n#import elements: card"),
                false,
            ),
            (&format!("{library}\n#import calepin.elements: card"), false),
            ("#import calc: sin", false),
            ("#import \"lib/calepin.typ\"", true),
            ("#import \"@preview/cetz:0.4.0\": *", true),
            ("#context here().page()", true),
            ("#include \"parts/measured.typ\"", true),
            ("#include \"/parts/measured.typ\"", true),
            ("#include \"parts/\" + name", true),
            ("#let part = \"parts/plain.typ\"\n#include part", true),
            ("#let part = \"parts/plain.typ\"\n#import part: *", true),
            ("#include \"missing.typ\"", true),
        ] {
            std::fs::write(&file, source).unwrap();
            let depends = depends_on_fonts(&file, root.path());
            assert_eq!(depends, expected, "{source}");
        }
    }
}
