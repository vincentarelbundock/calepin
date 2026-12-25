use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use typst_syntax::ast::{self, AstNode};
use typst_syntax::{parse, LinkedNode, SyntaxKind, SyntaxNode};

use crate::config::TocConfig;
use crate::typst::preprocess::read_page_meta_in_dir;
use crate::utils::typst_source::{plain_text, push_plain_text, visit};

use super::util::clean_optional_string;

/// Per-page metadata exposed through the `<website-metadata>` Typst label,
/// extracted during preprocessing and persisted under `.calepin/`. `title`,
/// `pdf`, `layout`, `translation_key`, `slug`, `url`, and `toc` are the keys
/// calepin interprets; `raw` carries the author's whole dictionary verbatim
/// for the pages index.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct PageMeta {
    pub(super) title: Option<String>,
    pub(super) pdf: Option<bool>,
    pub(super) layout: Option<String>,
    pub(super) translation_key: Option<String>,
    pub(super) slug: Option<String>,
    pub(super) url: Option<String>,
    /// Social-card image for this page: an absolute URL, or a path relative to
    /// the output root.
    pub(super) image: Option<String>,
    /// Old routes that should redirect to this page.
    pub(super) redirect_from: Vec<String>,
    pub(super) toc: Option<TocConfig>,
    pub(super) raw: serde_json::Value,
    /// First prose paragraph of the page source, derived when the author did
    /// not supply `summary` or `description` in `<website-metadata>`.
    pub(super) excerpt: Option<String>,
}

pub(super) type PageMetaMap = BTreeMap<PathBuf, PageMeta>;

/// Reads the page metadata persisted by preprocessing. Missing or stale
/// entries degrade to an empty `PageMeta` rather than failing the build.
pub(super) fn load_page_meta(
    src_dir: &Path,
    typ_files: &[PathBuf],
    asset_dir: &Path,
) -> PageMetaMap {
    typ_files
        .iter()
        .map(|path| {
            let mut meta = read_page_meta_in_dir(path, Some(src_dir), asset_dir)
                .map(|value| page_meta_from_value(&value))
                .unwrap_or_default();
            let source = fs::read_to_string(path).ok();
            if meta.title.is_none() {
                meta.title = source.as_deref().and_then(extract_document_title);
            }
            if meta.excerpt.is_none() {
                meta.excerpt = source.as_deref().and_then(extract_excerpt);
            }
            (path.clone(), meta)
        })
        .collect()
}

/// The title in `#set document(title: ...)`, when it is written out there.
pub(super) fn extract_document_title(source: &str) -> Option<String> {
    let mut title = None;
    visit(&LinkedNode::new(&parse(source)), &mut |node| {
        if title.is_some() || node.prev_sibling_kind() != Some(SyntaxKind::Hash) {
            return;
        }
        let Some(rule) = node.cast::<ast::SetRule>() else {
            return;
        };
        if !matches!(rule.target(), ast::Expr::Ident(name) if name.get() == "document") {
            return;
        }
        title = rule.args().items().find_map(|arg| match arg {
            ast::Arg::Named(named) if named.name().get() == "title" => {
                let text = match named.expr() {
                    ast::Expr::Str(value) => value.get().to_string(),
                    value => plain_text(value.to_untyped()),
                };
                clean_optional_string(Some(&text))
            }
            _ => None,
        });
    });
    title
}

/// Upper bound on a derived excerpt, in characters. Long enough for a feed
/// blurb or a listing subtitle, short enough that a whole paragraph never
/// lands in a `<summary>` element.
const EXCERPT_MAX_CHARS: usize = 280;

/// Derives a one-paragraph excerpt from a page's Typst source: the first run
/// of lines that open with prose, without markup, code, labels or comments.
pub(super) fn extract_excerpt(source: &str) -> Option<String> {
    let mut paragraph = String::new();
    let mut starts_line = true;
    let mut skips_line = false;
    for node in parse(source).children() {
        let newline = match node.kind() {
            SyntaxKind::Parbreak if !paragraph.trim().is_empty() => break,
            SyntaxKind::Parbreak => true,
            SyntaxKind::Space => node.leaf_text().contains('\n'),
            _ => false,
        };
        if starts_line && !newline && !opens_prose(node) {
            if !paragraph.trim().is_empty() {
                break;
            }
            skips_line = true;
        }
        if !skips_line {
            push_plain_text(node, &mut paragraph);
        }
        starts_line = newline;
        skips_line &= !newline;
    }
    let text = paragraph.split_whitespace().collect::<Vec<_>>().join(" ");
    clean_optional_string(Some(&text)).map(|text| truncate_excerpt(&text, EXCERPT_MAX_CHARS))
}

/// Code, headings, lists, displayed math and comments hold no sentence that
/// introduces a page. A line that opens in bold is usually a label.
fn opens_prose(node: &SyntaxNode) -> bool {
    match node.kind() {
        SyntaxKind::Raw => !node.cast::<ast::Raw>().is_some_and(ast::Raw::block),
        kind => matches!(
            kind,
            SyntaxKind::Text
                | SyntaxKind::Emph
                | SyntaxKind::Escape
                | SyntaxKind::Shorthand
                | SyntaxKind::SmartQuote
                | SyntaxKind::Link
                | SyntaxKind::Ref
                | SyntaxKind::Space
        ),
    }
}

/// Truncates on a word boundary so an excerpt never ends mid-word.
fn truncate_excerpt(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut kept = String::new();
    for word in text.split_whitespace() {
        let projected = kept.chars().count() + word.chars().count() + usize::from(!kept.is_empty());
        if projected > max_chars {
            break;
        }
        if !kept.is_empty() {
            kept.push(' ');
        }
        kept.push_str(word);
    }
    if kept.is_empty() {
        kept = text.chars().take(max_chars).collect();
    }
    let trimmed = kept.trim_end_matches(['.', ',', ';', ':', ' ']);
    format!("{trimmed}…")
}

pub(super) fn page_meta_from_value(value: &serde_json::Value) -> PageMeta {
    PageMeta {
        title: string_field(value, "title"),
        pdf: value.get("pdf").and_then(|pdf| pdf.as_bool()),
        layout: string_field(value, "layout"),
        translation_key: string_field(value, "translation_key")
            .or_else(|| string_field(value, "translationKey")),
        slug: string_field(value, "slug"),
        url: string_field(value, "url"),
        image: string_field(value, "image"),
        redirect_from: string_list_field(value, "redirect-from")
            .or_else(|| string_list_field(value, "redirect_from"))
            .unwrap_or_default(),
        toc: value.get("toc").and_then(toc_field),
        raw: if value.is_object() {
            value.clone()
        } else {
            serde_json::json!({})
        },
        // Derived from the page source by `load_page_meta`, not from
        // `<website-metadata>`.
        excerpt: None,
    }
}

/// Parses a `toc: (enabled: ..., depth: ..., floating: ...)` page-metadata entry leniently:
/// malformed or out-of-range fields are ignored (left `None`) rather than
/// failing the whole page, matching the rest of this lenient metadata parser.
fn toc_field(value: &serde_json::Value) -> Option<TocConfig> {
    let object = value.as_object()?;
    let enabled = object.get("enabled").and_then(serde_json::Value::as_bool);
    let floating = object.get("floating").and_then(serde_json::Value::as_bool);
    let depth = object
        .get("depth")
        .and_then(serde_json::Value::as_u64)
        .and_then(|depth| usize::try_from(depth).ok())
        .filter(|depth| {
            (crate::config::TOC_MIN_DEPTH..=crate::config::TOC_MAX_DEPTH).contains(depth)
        });
    if enabled.is_none() && depth.is_none() && floating.is_none() {
        return None;
    }
    Some(TocConfig {
        enabled,
        depth,
        floating,
    })
}

/// Reads a list-valued string field. A bare string is accepted as a one-element
/// list, and non-string entries are dropped rather than failing the page.
fn string_list_field(value: &serde_json::Value, key: &str) -> Option<Vec<String>> {
    let field = value.get(key)?;
    if let Some(single) = field.as_str() {
        return Some(clean_optional_string(Some(single)).into_iter().collect());
    }
    let entries = field
        .as_array()?
        .iter()
        .filter_map(|entry| entry.as_str())
        .filter_map(|entry| clean_optional_string(Some(entry)))
        .collect();
    Some(entries)
}

fn string_field(value: &serde_json::Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(|field| field.as_str())
        .and_then(|field| clean_optional_string(Some(field)))
}

#[cfg(test)]
mod toc_field_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn page_meta_parses_toc_enabled_depth_and_floating() {
        let meta =
            page_meta_from_value(&json!({"toc": {"enabled": false, "depth": 2, "floating": true}}));

        assert_eq!(
            meta.toc,
            Some(TocConfig {
                enabled: Some(false),
                depth: Some(2),
                floating: Some(true),
            })
        );
    }

    #[test]
    fn page_meta_keeps_partial_toc_overrides() {
        let meta = page_meta_from_value(&json!({"toc": {"depth": 2}}));

        assert_eq!(
            meta.toc,
            Some(TocConfig {
                enabled: None,
                depth: Some(2),
                floating: None,
            })
        );
    }

    #[test]
    fn page_meta_ignores_out_of_range_toc_depth() {
        let meta = page_meta_from_value(&json!({"toc": {"depth": 99}}));

        assert_eq!(meta.toc, None);
    }

    #[test]
    fn page_meta_ignores_malformed_toc_value() {
        let meta = page_meta_from_value(&json!({"toc": "yes"}));

        assert_eq!(meta.toc, None);
    }

    #[test]
    fn page_meta_without_toc_key_is_none() {
        let meta = page_meta_from_value(&json!({"title": "Hello"}));

        assert_eq!(meta.toc, None);
    }
}
