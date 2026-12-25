//! Reads facts from Typst source with Typst's own parser, without running it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use typst_syntax::ast::{self, AstNode};
use typst_syntax::{parse, LinkedNode, SyntaxKind, SyntaxNode};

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

/// Whether fonts could change which chunks a document has, or their code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontEffect {
    /// Nothing in the document measures text or asks where something is.
    None,
    /// The same, but it uses packages, which could.
    Packages,
    /// It measures text, or asks where something is on the page.
    Measured,
}

/// Reads the document and the local files that it includes or imports.
pub fn font_effect(file: &Path, root: &Path) -> FontEffect {
    let mut effect = FontEffect::None;
    let mut seen = BTreeSet::new();
    let mut files = vec![file.to_path_buf()];
    while let Some(file) = files.pop() {
        if !seen.insert(file.clone()) {
            continue;
        }
        let Ok(source) = std::fs::read_to_string(&file) else {
            return FontEffect::Measured;
        };
        let mut measured = false;
        visit(&LinkedNode::new(&parse(&source)), &mut |node| {
            let imported = match node.kind() {
                SyntaxKind::Ident => {
                    let name = node.leaf_text().as_str();
                    measured |= LAYOUT_FUNCTIONS.contains(&name);
                    return;
                }
                SyntaxKind::ModuleInclude => node.cast().map(ast::ModuleInclude::source),
                SyntaxKind::ModuleImport => node.cast().map(ast::ModuleImport::source),
                _ => return,
            };
            match imported {
                Some(ast::Expr::Str(path)) => {
                    let path = path.get();
                    // Calepin's own library measures nothing.
                    if path.ends_with("/calepin.typ") || path.starts_with("@preview/calepin:") {
                    } else if path.starts_with('@') {
                        effect = FontEffect::Packages;
                    } else {
                        files.extend(local_file(&path, &file, root));
                    }
                }
                // A module that is already imported, or a path from a variable.
                Some(ast::Expr::Ident(_) | ast::Expr::FieldAccess(_)) => {}
                _ => measured = true,
            }
        });
        if measured {
            return FontEffect::Measured;
        }
    }
    effect
}

/// The ways to learn about the size or place of something, and `eval`, which
/// could hide any of them.
const LAYOUT_FUNCTIONS: [&str; 7] = [
    "measure", "layout", "here", "locate", "location", "counter", "eval",
];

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
        std::fs::create_dir(root.path().join("parts")).unwrap();
        std::fs::write(root.path().join("parts/plain.typ"), "Text").unwrap();
        std::fs::write(
            root.path().join("parts/measured.typ"),
            "#context measure[Text].width",
        )
        .unwrap();
        for (source, effect) in [
            (
                "#set text(font: \"Inter\")\nI measure here.",
                FontEffect::None,
            ),
            ("#include \"parts/plain.typ\"", FontEffect::None),
            ("#import \"/.calepin/calepin.typ\"", FontEffect::None),
            ("#import \"@preview/cetz:0.4.0\": *", FontEffect::Packages),
            ("#context here().page()", FontEffect::Measured),
            ("#include \"parts/measured.typ\"", FontEffect::Measured),
            ("#include \"/parts/measured.typ\"", FontEffect::Measured),
            ("#include \"parts/\" + name", FontEffect::Measured),
            ("#include \"missing.typ\"", FontEffect::Measured),
        ] {
            std::fs::write(&file, source).unwrap();
            assert_eq!(font_effect(&file, root.path()), effect, "{source}");
        }
    }
}
