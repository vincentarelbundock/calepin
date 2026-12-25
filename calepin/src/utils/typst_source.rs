//! Reads facts from Typst source with Typst's own parser, without running it.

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
