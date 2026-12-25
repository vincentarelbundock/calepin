use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use typst_syntax::ast;

use super::source::{display_rel, resolve_local_reference_target};
use super::{HealthCheck, HealthStatus, QualitySource};
use crate::utils::path::slash_path;
use crate::utils::typst_source::{first_string, line_number, text_calls};
use crate::utils::url::output_href_with_extension;

#[derive(Debug, Clone, PartialEq, Eq)]
struct ImageOccurrence {
    source: PathBuf,
    line: usize,
    target: String,
    alt: AltState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AltState {
    Present,
    Empty,
    Missing,
}

pub(super) fn image_check(root: &Path, sources: &[QualitySource]) -> HealthCheck {
    let ImageSummary {
        files,
        images,
        missing,
        alt_warnings,
        details,
    } = check_images(root, sources);

    let status = if missing > 0 {
        HealthStatus::Error
    } else if alt_warnings > 0 {
        HealthStatus::Warning
    } else {
        HealthStatus::Ok
    };
    let message = if missing == 0 && alt_warnings == 0 {
        format!("checked {images} literal image(s) in {files} Typst file(s)")
    } else {
        format!(
            "{missing} missing image target(s), {alt_warnings} alt text warning(s) among {images} literal image(s)"
        )
    };
    let hint = if missing > 0 {
        Some("fix missing image files or paths".to_string())
    } else if alt_warnings > 0 {
        Some("add non-empty `alt:` text to content images".to_string())
    } else {
        None
    };
    HealthCheck::new("images", status, message)
        .with_path(root.display().to_string())
        .with_optional_hint(hint)
        .with_details(details)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ImageSummary {
    files: usize,
    images: usize,
    missing: usize,
    alt_warnings: usize,
    details: Vec<String>,
}

fn check_images(root: &Path, sources: &[QualitySource]) -> ImageSummary {
    let mut images = 0usize;
    let mut missing = 0usize;
    let mut alt_warnings = 0usize;
    let mut details = Vec::new();

    for source in sources {
        for image in extract_literal_images(&source.path, &source.text) {
            images += 1;
            if let Some(message) = validate_local_image(root, &image) {
                missing += 1;
                details.push(message);
            }
            match image.alt {
                AltState::Present => {}
                AltState::Empty => {
                    alt_warnings += 1;
                    details.push(format!(
                        "{}:{} image `{}` has empty alt text",
                        display_rel(root, &image.source),
                        image.line,
                        image.target
                    ));
                }
                AltState::Missing => {
                    alt_warnings += 1;
                    details.push(format!(
                        "{}:{} image `{}` is missing alt text",
                        display_rel(root, &image.source),
                        image.line,
                        image.target
                    ));
                }
            }
        }
    }

    ImageSummary {
        files: sources.len(),
        images,
        missing,
        alt_warnings,
        details,
    }
}

fn extract_literal_images(source_path: &Path, source: &str) -> Vec<ImageOccurrence> {
    let mut images = Vec::new();
    text_calls(source, "image", |node, args| {
        images.extend(first_string(args).map(|target| ImageOccurrence {
            source: source_path.to_path_buf(),
            line: line_number(source, node.offset()),
            target,
            alt: alt_argument_state(args),
        }));
    });
    images
}

fn alt_argument_state(args: ast::Args) -> AltState {
    let alt = args.items().find_map(|arg| match arg {
        ast::Arg::Named(named) if named.name().get() == "alt" => Some(named.expr()),
        _ => None,
    });
    match alt {
        None | Some(ast::Expr::None(_)) => AltState::Missing,
        Some(ast::Expr::Str(value)) if value.get().trim().is_empty() => AltState::Empty,
        Some(_) => AltState::Present,
    }
}

fn validate_local_image(root: &Path, image: &ImageOccurrence) -> Option<String> {
    let candidate = resolve_local_reference_target(root, &image.source, &image.target)?;
    let candidate = match candidate {
        Ok(candidate) => candidate,
        Err(_) => {
            return Some(format!(
                "{}:{} image `{}` escapes the project root",
                display_rel(root, &image.source),
                image.line,
                image.target
            ));
        }
    };
    if candidate.is_file() {
        return None;
    }

    Some(format!(
        "{}:{} missing image target `{}`",
        display_rel(root, &image.source),
        image.line,
        image.target
    ))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PageRoute {
    source: PathBuf,
    line: usize,
    key: &'static str,
    value: String,
    href: String,
}

pub(super) fn slug_check(root: &Path, sources: &[QualitySource]) -> HealthCheck {
    let RouteSummary {
        files,
        routes,
        problems,
    } = check_page_routes(root, sources);

    let status = if problems.is_empty() {
        HealthStatus::Ok
    } else {
        HealthStatus::Error
    };
    let message = if problems.is_empty() {
        format!("checked {routes} explicit page route(s) in {files} Typst file(s)")
    } else {
        format!(
            "{} duplicate or invalid page route(s) among {routes} explicit page route(s)",
            problems.len()
        )
    };
    HealthCheck::new("slugs", status, message)
        .with_path(root.display().to_string())
        .with_optional_hint(
            (!problems.is_empty())
                .then(|| "give each page a unique `slug` or `url` output route".to_string()),
        )
        .with_details(problems)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RouteSummary {
    files: usize,
    routes: usize,
    problems: Vec<String>,
}

fn check_page_routes(root: &Path, sources: &[QualitySource]) -> RouteSummary {
    let mut routes_by_href: BTreeMap<String, Vec<PageRoute>> = BTreeMap::new();
    let mut problems = Vec::new();
    let mut routes = 0usize;

    for source in sources {
        for route in extract_page_routes(root, &source.path, &source.text) {
            routes += 1;
            if !is_safe_output_route(route_value_for_safety(&route)) {
                problems.push(format!(
                    "{}:{} `{}` route `{}` escapes the output directory",
                    display_rel(root, &route.source),
                    route.line,
                    route.key,
                    route.value
                ));
                continue;
            }
            routes_by_href
                .entry(route.href.clone())
                .or_default()
                .push(route);
        }
    }

    for (href, routes) in routes_by_href {
        if routes.len() <= 1 {
            continue;
        }
        let sources = routes
            .iter()
            .map(|route| {
                format!(
                    "{}:{} `{}` = `{}`",
                    display_rel(root, &route.source),
                    route.line,
                    route.key,
                    route.value
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        problems.push(format!("duplicate page route `{href}` from {sources}"));
    }

    RouteSummary {
        files: sources.len(),
        routes,
        problems,
    }
}

fn extract_page_routes(root: &Path, source_path: &Path, source: &str) -> Vec<PageRoute> {
    let mut routes = Vec::new();
    text_calls(source, "metadata", |node, args| {
        let label = node.next_sibling();
        let label = label.as_ref().and_then(|node| node.cast::<ast::Label>());
        let Some(ast::Arg::Pos(ast::Expr::Dict(page))) = args.items().next() else {
            return;
        };
        if label.is_none_or(|label| label.get() != "website-metadata") {
            return;
        }
        let entry = |name: &str| {
            page.items().find_map(|item| match item {
                ast::DictItem::Named(named) if named.name().get() == name => match named.expr() {
                    ast::Expr::Str(value) => Some(value.get().to_string()),
                    _ => None,
                },
                _ => None,
            })
        };
        let (key, value, href) = if let Some(url) = entry("url") {
            let href = output_href_with_extension(&url, "html");
            ("url", url, href)
        } else if let Some(slug) = entry("slug") {
            let page = source_path.strip_prefix(root).unwrap_or(source_path);
            let mut href = page.with_file_name(&slug);
            href.set_extension("html");
            ("slug", slug, slash_path(&href))
        } else {
            return;
        };
        routes.push(PageRoute {
            source: source_path.to_path_buf(),
            line: line_number(source, node.offset()),
            key,
            value,
            href,
        });
    });
    routes
}

fn route_value_for_safety(route: &PageRoute) -> &str {
    if route.key == "url" {
        route
            .value
            .trim()
            .trim_start_matches('/')
            .trim_start_matches("./")
    } else {
        route.value.as_str()
    }
}

fn is_safe_output_route(value: &str) -> bool {
    let path = Path::new(value);
    !path.is_absolute()
        && path.components().all(|component| {
            matches!(
                component,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn image_check_reports_missing_targets_and_alt_text() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(
            root.join("index.typ"),
            r#"
#image("missing.png")
#image("present.png", alt: "Diagram")
"#,
        )
        .unwrap();
        fs::write(root.join("present.png"), "").unwrap();

        let sources = super::super::collect_quality_sources(root, None).unwrap();
        let summary = check_images(root, &sources);

        assert_eq!(summary.images, 2);
        assert_eq!(summary.missing, 1);
        assert_eq!(summary.alt_warnings, 1);
        assert!(summary
            .details
            .iter()
            .any(|detail| detail.contains("missing.png")));
    }

    #[test]
    fn slug_check_reports_duplicate_output_routes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(
            root.join("one.typ"),
            r#"#metadata((slug: "same")) <website-metadata>"#,
        )
        .unwrap();
        fs::write(
            root.join("two.typ"),
            r#"#metadata((url: "same.html")) <website-metadata>"#,
        )
        .unwrap();

        let sources = super::super::collect_quality_sources(root, None).unwrap();
        let summary = check_page_routes(root, &sources);

        assert_eq!(summary.routes, 2);
        assert_eq!(summary.problems.len(), 1);
        assert!(summary.problems[0].contains("duplicate page route `same.html`"));
    }

    #[test]
    fn slug_check_allows_same_slug_in_different_directories() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("blog")).unwrap();
        fs::write(
            root.join("guide.typ"),
            r#"#metadata((slug: "index")) <website-metadata>"#,
        )
        .unwrap();
        fs::write(
            root.join("blog").join("post.typ"),
            r#"#metadata((slug: "index")) <website-metadata>"#,
        )
        .unwrap();

        let sources = super::super::collect_quality_sources(root, None).unwrap();
        let summary = check_page_routes(root, &sources);

        assert_eq!(summary.routes, 2);
        assert!(summary.problems.is_empty());
    }
}
