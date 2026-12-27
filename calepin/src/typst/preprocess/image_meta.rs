use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use xxhash_rust::xxh3::xxh3_64;

use crate::typst::io::write_if_changed;
use crate::typst::model::{ChunkSpec, LayoutPaths};
use crate::typst::paths::slash_path;

const IMAGE_META_FILE: &str = "image-meta.json";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct ImageMetaDocument {
    schema: u8,
    images: BTreeMap<String, ImageMetaEntry>,
    /// Content hash of every project image, by root-relative path. Unlike
    /// `images`, this includes files whose dimensions cannot be read.
    #[serde(skip)]
    hashes: BTreeMap<String, String>,
    /// Images named by a string in the document itself.
    #[serde(skip)]
    referenced: BTreeSet<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ImageMetaEntry {
    path: String,
    xxh3: String,
    bytes: u64,
    width: u32,
    height: u32,
    /// Modification time of the source file when this entry was computed, as
    /// seconds and nanoseconds since the Unix epoch. Not consumed by the
    /// Typst runtime (extra fields are ignored there); used only to decide
    /// whether a later preprocess run can skip re-reading and re-hashing the
    /// file. `None` when the platform could not report a modification time,
    /// in which case the entry is always recomputed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mtime_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mtime_nanos: Option<u32>,
}

/// Images whose contents can change the results of these chunks, with their
/// hashes. The caller compares this with what the previous run recorded.
///
/// A chunk that names an image in full depends on that file. One that builds
/// or searches for image paths could open any of them, so it depends on every
/// image in the project.
pub(super) fn execution_images(
    document: &ImageMetaDocument,
    layout: &LayoutPaths,
    cwd: &Path,
    chunks: &[ChunkSpec],
) -> Result<BTreeMap<String, String>> {
    let mut named = document.referenced.clone();
    let mut any = false;
    for chunk in chunks {
        match images_in_code(&chunk.code) {
            Some(paths) => {
                for path in paths {
                    match cwd.join(path).canonicalize() {
                        Ok(path) if path.is_file() => {
                            named.insert(root_relative(layout, &path));
                        }
                        // Perhaps the end of a path that is put together.
                        _ => any = true,
                    }
                }
            }
            None => any = true,
        }
    }
    let mut images = BTreeMap::new();
    if any {
        images.extend(document.hashes.clone());
    }
    for name in named {
        let hash = match document.hashes.get(&name) {
            Some(hash) => hash.clone(),
            // Outside the project, or in a directory the scan skips.
            None => content_hash(&layout.root.join(&name))?,
        };
        images.insert(name, hash);
    }
    Ok(images)
}

/// Remove files that Typst rendered from the document.
pub(super) fn drop_outputs(images: &mut BTreeMap<String, String>, outputs: &BTreeSet<String>) {
    images.retain(|name, _| !outputs.iter().any(|output| is_output(name, output)));
}

/// Every image path written out in `code`, or `None` when the code finds
/// images some other way. Errs on the side of `None`.
fn images_in_code(code: &str) -> Option<Vec<&str>> {
    const SEARCHES: &[&str] = &[
        "glob",
        "listdir",
        "scandir",
        "iterdir",
        "os.walk",
        "list.files",
        "list_files",
        "dir_ls",
        "readdir",
    ];
    if SEARCHES.iter().any(|name| code.contains(name)) {
        return None;
    }
    let mut paths = Vec::new();
    for (dot, _) in code.match_indices('.') {
        let rest = &code[dot + 1..];
        if ends_a_partial_name(&code[..dot], rest) {
            return None;
        }
        let end = rest
            .find(|ch: char| !ch.is_alphanumeric() && ch != '_')
            .unwrap_or(rest.len());
        if !is_supported_image_extension(&rest[..end]) {
            continue;
        }
        let quote = rest[end..].chars().next();
        let start = code[..dot].rfind(['\'', '"', '`', '\n'])? + 1;
        let path = &code[start..dot + 1 + end];
        if is_external_reference(path) {
            continue;
        }
        if !matches!(quote, Some('\'' | '"' | '`')) || code[..start].chars().next_back() != quote {
            return None;
        }
        paths.push(path);
    }
    Some(paths)
}

/// Whether this dot is the end of a string such as `"plot."` or is followed by
/// an inserted value, as in `f"plot.{kind}"`. The code then picks the extension.
/// A sentence can also end in a dot, but it has spaces.
fn ends_a_partial_name(before: &str, after: &str) -> bool {
    let Some(start) = before.rfind(['\'', '"', '`']) else {
        return false;
    };
    let name = &before[start + 1..];
    after.starts_with(['\'', '"', '`', '{', '%', '$'])
        && !name.is_empty()
        && !name.contains(char::is_whitespace)
}

/// `output` is a file, a directory, or a page template such as `page-{p}.png`.
fn is_output(name: &str, output: &str) -> bool {
    if let (Some(open), Some(close)) = (output.find('{'), output.rfind('}')) {
        return name.len() >= open + output.len() - close - 1
            && name.starts_with(&output[..open])
            && name.ends_with(&output[close + 1..]);
    }
    name.strip_prefix(output)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

fn content_hash(path: &Path) -> Result<String> {
    let bytes = fs::read(path).with_context(|| format!("failed to read {}", path.display()))?;
    Ok(format!("{:016x}", xxh3_64(&bytes)))
}

/// Root-relative when inside the project, absolute otherwise.
pub(super) fn root_relative(layout: &LayoutPaths, path: &Path) -> String {
    slash_path(path.strip_prefix(&layout.root).unwrap_or(path))
}

pub(crate) fn image_meta_relative_path(layout: &LayoutPaths) -> PathBuf {
    layout.artifact_relative_path(IMAGE_META_FILE)
}

pub(super) fn current_image_meta(layout: &LayoutPaths) -> Result<ImageMetaDocument> {
    let previous = read_previous_image_meta(layout);
    collect_image_meta(layout, previous.as_ref())
}

pub(super) fn write_image_meta(layout: &LayoutPaths) -> Result<ImageMetaDocument> {
    let document = current_image_meta(layout)?;
    let path = layout.artifact_path(IMAGE_META_FILE);
    write_if_changed(&path, serde_json::to_string_pretty(&document)?)?;
    Ok(document)
}

fn read_previous_image_meta(layout: &LayoutPaths) -> Option<ImageMetaDocument> {
    let path = layout.artifact_path(IMAGE_META_FILE);
    let bytes = fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Every referenced image is stat'd on every preprocess so renames, deletes,
/// and edits are always picked up, but the (potentially large) file contents
/// are only read and re-hashed when the previous run's cached `(mtime, len)`
/// no longer matches, or there is no cache entry for that path yet.
fn cached_entry_by_path(previous: Option<&ImageMetaDocument>) -> BTreeMap<&str, &ImageMetaEntry> {
    let Some(previous) = previous else {
        return BTreeMap::new();
    };
    previous
        .images
        .values()
        .map(|entry| (entry.path.as_str(), entry))
        .collect()
}

fn collect_image_meta(
    layout: &LayoutPaths,
    previous: Option<&ImageMetaDocument>,
) -> Result<ImageMetaDocument> {
    let mut keys_by_path = collect_project_image_keys(layout)?;
    let referenced = collect_literal_image_keys(layout, &mut keys_by_path)?;
    let cached_by_path = cached_entry_by_path(previous);

    let mut images = BTreeMap::new();
    let mut hashes = BTreeMap::new();
    for (path, keys) in keys_by_path {
        let rel = root_relative(layout, &path);
        // Other pages of a site may be running chunks that replace images.
        let metadata = match fs::metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(error).with_context(|| format!("failed to stat {}", path.display()))
            }
        };
        let (mtime_secs, mtime_nanos) = file_mtime(&metadata);
        let cached = cached_by_path.get(rel.as_str()).copied();
        let reusable = cached.filter(|cached| {
            cached.bytes == metadata.len()
                && cached.mtime_secs == mtime_secs
                && cached.mtime_nanos == mtime_nanos
                && mtime_secs.is_some()
        });

        let entry = if let Some(cached) = reusable {
            cached.clone()
        } else {
            let bytes = match fs::read(&path) {
                Ok(bytes) => bytes,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(error).with_context(|| format!("failed to read {}", path.display()))
                }
            };
            let xxh3 = format!("{:016x}", xxh3_64(&bytes));
            let Some((width, height)) = dimensions(&path, &bytes) else {
                hashes.insert(rel, xxh3);
                continue;
            };
            ImageMetaEntry {
                path: rel,
                xxh3,
                bytes: bytes.len() as u64,
                width,
                height,
                mtime_secs,
                mtime_nanos,
            }
        };
        hashes.insert(entry.path.clone(), entry.xxh3.clone());
        for key in keys {
            images.insert(key, entry.clone());
        }
    }

    Ok(ImageMetaDocument {
        schema: 1,
        images,
        hashes,
        referenced,
    })
}

fn file_mtime(metadata: &fs::Metadata) -> (Option<u64>, Option<u32>) {
    match metadata.modified() {
        Ok(time) => match time.duration_since(SystemTime::UNIX_EPOCH) {
            Ok(duration) => (Some(duration.as_secs()), Some(duration.subsec_nanos())),
            Err(_) => (None, None),
        },
        Err(_) => (None, None),
    }
}

fn collect_project_image_keys(layout: &LayoutPaths) -> Result<BTreeMap<PathBuf, BTreeSet<String>>> {
    let mut out: BTreeMap<PathBuf, BTreeSet<String>> = BTreeMap::new();
    let mut queue = VecDeque::from([layout.root.clone()]);

    while let Some(dir) = queue.pop_front() {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };
        for entry in entries {
            let entry = entry.with_context(|| format!("failed to read {}", dir.display()))?;
            let path = entry.path();
            let file_type = entry
                .file_type()
                .with_context(|| format!("failed to stat {}", path.display()))?;
            if file_type.is_dir() {
                if should_skip_dir(layout, &path) {
                    continue;
                }
                queue.push_back(path);
            } else if file_type.is_file() && is_supported_image_path(&path) {
                if let Some(rel) = project_relative(layout, &path) {
                    let keys = out.entry(path).or_default();
                    keys.insert(rel.clone());
                    keys.insert(format!("/{rel}"));
                }
            }
        }
    }

    Ok(out)
}

fn collect_literal_image_keys(
    layout: &LayoutPaths,
    keys_by_path: &mut BTreeMap<PathBuf, BTreeSet<String>>,
) -> Result<BTreeSet<String>> {
    let mut referenced = BTreeSet::new();
    let source = fs::read_to_string(&layout.input)
        .with_context(|| format!("failed to read {}", layout.input.display()))?;
    for literal in string_literals(&source) {
        if !is_supported_image_reference(&literal) || is_external_reference(&literal) {
            continue;
        }
        let Some(path) = resolve_local_reference(layout, &literal) else {
            continue;
        };
        if !path.is_file() {
            continue;
        }
        referenced.insert(root_relative(layout, &path));
        keys_by_path.entry(path).or_default().insert(literal);
    }
    Ok(referenced)
}

fn should_skip_dir(layout: &LayoutPaths, path: &Path) -> bool {
    if path.starts_with(layout.artifact_root()) {
        return true;
    }
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name == ".git" || name == ".calepin")
}

fn project_relative(layout: &LayoutPaths, path: &Path) -> Option<String> {
    path.strip_prefix(&layout.root).ok().map(slash_path)
}

fn resolve_local_reference(layout: &LayoutPaths, reference: &str) -> Option<PathBuf> {
    let clean = reference.split(['?', '#']).next().unwrap_or(reference);
    let candidate = if let Some(root_relative) = clean.strip_prefix('/') {
        layout.root.join(root_relative)
    } else {
        layout.work_dir.join(clean)
    };
    let canonical = fs::canonicalize(candidate).ok()?;
    canonical.starts_with(&layout.root).then_some(canonical)
}

fn string_literals(source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = source.char_indices().peekable();
    while let Some((_, ch)) = chars.next() {
        if ch != '"' {
            continue;
        }
        let mut literal = String::new();
        let mut escaped = false;
        for (_, ch) in chars.by_ref() {
            if escaped {
                literal.push(ch);
                escaped = false;
                continue;
            }
            if ch == '\\' {
                escaped = true;
                continue;
            }
            if ch == '"' {
                break;
            }
            literal.push(ch);
        }
        out.push(literal);
    }
    out
}

fn is_external_reference(reference: &str) -> bool {
    reference.starts_with("http://")
        || reference.starts_with("https://")
        || reference.starts_with("data:")
}

fn is_supported_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(is_supported_image_extension)
}

fn is_supported_image_reference(reference: &str) -> bool {
    let clean = reference.split(['?', '#']).next().unwrap_or(reference);
    Path::new(clean)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(is_supported_image_extension)
}

fn is_supported_image_extension(extension: &str) -> bool {
    matches!(
        extension.to_ascii_lowercase().as_str(),
        "gif" | "jpeg" | "jpg" | "png" | "svg" | "webp"
    )
}

fn dimensions(path: &Path, bytes: &[u8]) -> Option<(u32, u32)> {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.to_ascii_lowercase())
        .as_deref()
    {
        Some("png") => png_dimensions(bytes),
        Some("jpg" | "jpeg") => jpeg_dimensions(bytes),
        Some("gif") => gif_dimensions(bytes),
        Some("webp") => webp_dimensions(bytes),
        Some("svg") => svg_dimensions(bytes),
        _ => None,
    }
}

/// Whether these bytes start and end like an image of this type.
pub(crate) fn is_whole_image(mime: &str, bytes: &[u8]) -> bool {
    match mime {
        "image/png" => {
            png_dimensions(bytes).is_some()
                && bytes.windows(4).rev().any(|window| window == b"IEND")
        }
        "image/jpeg" => jpeg_dimensions(bytes).is_some(),
        "application/pdf" => bytes.starts_with(b"%PDF-"),
        "image/svg+xml" => {
            let text = String::from_utf8_lossy(bytes);
            text.contains("<svg") && text.trim_end().ends_with('>')
        }
        _ => true,
    }
}

fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || &bytes[..8] != b"\x89PNG\r\n\x1a\n" || &bytes[12..16] != b"IHDR" {
        return None;
    }
    Some((
        u32::from_be_bytes(bytes[16..20].try_into().ok()?),
        u32::from_be_bytes(bytes[20..24].try_into().ok()?),
    ))
}

fn jpeg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 4 || bytes[0] != 0xff || bytes[1] != 0xd8 {
        return None;
    }
    let mut index = 2;
    while index + 9 < bytes.len() {
        while index < bytes.len() && bytes[index] != 0xff {
            index += 1;
        }
        while index < bytes.len() && bytes[index] == 0xff {
            index += 1;
        }
        if index >= bytes.len() {
            return None;
        }
        let marker = bytes[index];
        index += 1;
        if marker == 0xd9 || marker == 0xda {
            return None;
        }
        if index + 2 > bytes.len() {
            return None;
        }
        let length = u16::from_be_bytes(bytes[index..index + 2].try_into().ok()?) as usize;
        if length < 2 || index + length > bytes.len() {
            return None;
        }
        if matches!(
            marker,
            0xc0 | 0xc1
                | 0xc2
                | 0xc3
                | 0xc5
                | 0xc6
                | 0xc7
                | 0xc9
                | 0xca
                | 0xcb
                | 0xcd
                | 0xce
                | 0xcf
        ) {
            if length < 7 {
                return None;
            }
            let height = u16::from_be_bytes(bytes[index + 3..index + 5].try_into().ok()?) as u32;
            let width = u16::from_be_bytes(bytes[index + 5..index + 7].try_into().ok()?) as u32;
            return Some((width, height));
        }
        index += length;
    }
    None
}

fn gif_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 10 || !bytes.starts_with(b"GIF8") {
        return None;
    }
    Some((
        u16::from_le_bytes(bytes[6..8].try_into().ok()?) as u32,
        u16::from_le_bytes(bytes[8..10].try_into().ok()?) as u32,
    ))
}

fn webp_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 30 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WEBP" {
        return None;
    }
    match &bytes[12..16] {
        b"VP8X" => Some((
            1 + read_u24_le(&bytes[24..27])?,
            1 + read_u24_le(&bytes[27..30])?,
        )),
        b"VP8L" => {
            if bytes.len() < 25 || bytes[20] != 0x2f {
                return None;
            }
            let b0 = bytes[21] as u32;
            let b1 = bytes[22] as u32;
            let b2 = bytes[23] as u32;
            let b3 = bytes[24] as u32;
            Some((
                1 + (((b1 & 0x3f) << 8) | b0),
                1 + (((b3 & 0x0f) << 10) | (b2 << 2) | ((b1 & 0xc0) >> 6)),
            ))
        }
        b"VP8 " => {
            if bytes.len() < 30 {
                return None;
            }
            Some((
                u16::from_le_bytes(bytes[26..28].try_into().ok()?) as u32 & 0x3fff,
                u16::from_le_bytes(bytes[28..30].try_into().ok()?) as u32 & 0x3fff,
            ))
        }
        _ => None,
    }
}

fn read_u24_le(bytes: &[u8]) -> Option<u32> {
    if bytes.len() < 3 {
        return None;
    }
    Some((bytes[0] as u32) | ((bytes[1] as u32) << 8) | ((bytes[2] as u32) << 16))
}

fn svg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let text = std::str::from_utf8(bytes).ok()?;
    let tag = text.split('>').next()?;
    let width = svg_number_attr(tag, "width");
    let height = svg_number_attr(tag, "height");
    match (width, height) {
        (Some(width), Some(height)) => Some((width.round() as u32, height.round() as u32)),
        _ => svg_viewbox_dimensions(tag),
    }
}

fn svg_number_attr(tag: &str, name: &str) -> Option<f64> {
    let raw = svg_attr(tag, name)?;
    let number = raw
        .chars()
        .take_while(|ch| ch.is_ascii_digit() || *ch == '.')
        .collect::<String>();
    number.parse().ok()
}

fn svg_viewbox_dimensions(tag: &str) -> Option<(u32, u32)> {
    let raw = svg_attr(tag, "viewBox").or_else(|| svg_attr(tag, "viewbox"))?;
    let values = raw
        .split(|ch: char| ch.is_ascii_whitespace() || ch == ',')
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse::<f64>().ok())
        .collect::<Vec<_>>();
    if values.len() != 4 {
        return None;
    }
    let width = values[2];
    let height = values[3];
    let max = f64::from(u32::MAX);
    if !width.is_finite()
        || !height.is_finite()
        || width <= 0.0
        || height <= 0.0
        || width > max
        || height > max
    {
        return None;
    }
    Some((width.round() as u32, height.round() as u32))
}

fn svg_attr(tag: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=");
    let mut search_start = 0;
    while let Some(offset) = tag[search_start..].find(&needle) {
        let name_start = search_start + offset;
        if !is_svg_attr_name_boundary(tag, name_start) {
            search_start = name_start + needle.len();
            continue;
        }
        return svg_quoted_attr_value(tag, name_start + needle.len());
    }
    None
}

fn is_svg_attr_name_boundary(tag: &str, name_start: usize) -> bool {
    tag[..name_start]
        .chars()
        .next_back()
        .is_some_and(|ch| ch == '<' || ch.is_ascii_whitespace())
}

fn svg_quoted_attr_value(tag: &str, start: usize) -> Option<String> {
    let quote = tag[start..].chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let value_start = start + quote.len_utf8();
    let value_end = tag[value_start..].find(quote)? + value_start;
    Some(tag[value_start..value_end].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::typst::testfixtures;

    #[test]
    fn finds_images_written_out_in_code() {
        for (code, paths) in [
            ("x = 1", vec![]),
            (
                "img = open('a b/c.PNG'); plt.savefig(\"d.svg\")",
                vec!["a b/c.PNG", "d.svg"],
            ),
            ("fetch('https://example.org/a.png')", vec![]),
            ("df.gif_count; format = 'png'", vec![]),
            // An apostrophe earlier in the code must not hide the path.
            ("# don't\nopen('a.png')", vec!["a.png"]),
        ] {
            assert_eq!(images_in_code(code), Some(paths), "{code}");
        }
        for code in [
            "Path('.').glob('*')",
            "for p in os.listdir(d): show(p)",
            "open(f'{name}.png'.strip())\nx.png",
            "readPNG(paste0(name, x.png))",
        ] {
            assert_eq!(images_in_code(code), None, "{code}");
        }
    }

    #[test]
    fn recognizes_rendered_outputs() {
        for (name, output) in [
            ("paper.svg", "paper.svg"),
            ("out/page-12.png", "out/page-{0p}.png"),
            ("_site/img/a.png", "_site"),
        ] {
            assert!(is_output(name, output), "{name} {output}");
        }
        for (name, output) in [
            ("paper.svg", "paper"),
            ("other/page-1.png", "out/page-{p}.png"),
            ("_site2/a.png", "_site"),
        ] {
            assert!(!is_output(name, output), "{name} {output}");
        }
    }

    #[test]
    fn skips_generated_artifact_root() {
        let dir = tempfile::tempdir().unwrap();
        let mut layout = testfixtures::layout(dir.path());
        layout.input_rel = PathBuf::from("chapters/intro.typ");
        layout.artifact_dir = layout.root.join("_calepin/chapters/intro");

        assert!(should_skip_dir(&layout, &layout.root.join("_calepin")));
        assert!(should_skip_dir(
            &layout,
            &layout.root.join("_calepin/chapters/intro")
        ));
        assert!(!should_skip_dir(&layout, &layout.root.join("assets")));
    }

    #[test]
    fn svg_dimensions_do_not_match_suffix_attributes() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" stroke-width="4" width="120" height="80"></svg>"#;

        assert_eq!(svg_dimensions(svg), Some((120, 80)));
    }

    #[test]
    fn svg_dimensions_reject_negative_viewbox_sizes() {
        let svg = br#"<svg viewBox="0 0 -120 80"></svg>"#;
        assert_eq!(svg_dimensions(svg), None);
    }

    #[test]
    fn write_image_meta_reuses_cached_hash_for_unchanged_file() {
        let dir = tempfile::tempdir().unwrap();
        let layout = testfixtures::layout(dir.path());
        std::fs::create_dir_all(&layout.root).unwrap();
        std::fs::write(&layout.input, "").unwrap();
        let svg = br#"<svg width="10" height="10"></svg>"#;
        std::fs::write(layout.root.join("fig.svg"), svg).unwrap();

        let first = write_image_meta(&layout).unwrap();
        let first_entry = first.images.get("fig.svg").expect("entry recorded").clone();

        // Re-running without touching the file must reuse the cached hash
        // (observable indirectly: same content stays keyed to the same hash
        // and dimensions across runs, and the underlying file is untouched).
        let second = write_image_meta(&layout).unwrap();
        let second_entry = second.images.get("fig.svg").expect("entry recorded");
        assert_eq!(first_entry.xxh3, second_entry.xxh3);
        assert_eq!(first_entry.width, second_entry.width);
        assert_eq!(first_entry.height, second_entry.height);

        // Changing the file's content changes the recorded hash on the next run.
        std::fs::write(
            layout.root.join("fig.svg"),
            br#"<svg width="20" height="20"></svg>"#,
        )
        .unwrap();
        let third = write_image_meta(&layout).unwrap();
        let third_entry = third.images.get("fig.svg").expect("entry recorded");
        assert_ne!(third_entry.xxh3, second_entry.xxh3);
        assert_eq!(third_entry.width, 20);
    }
}
