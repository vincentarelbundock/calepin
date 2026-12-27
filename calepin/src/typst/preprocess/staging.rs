use std::path::PathBuf;

use anyhow::{Context, Result};
use serde_json::Value;

use crate::theme::{notebook_source, NotebookTemplateContext, ThemeSelection};
use crate::typst::io::write_if_changed;
use crate::typst::model::LayoutPaths;
use crate::typst::paths::{slash_path, QUERY_ENTRY, RENDER_ENTRY};
use crate::typst::runtime::typst_string;
use crate::typst::source_rewrite::{adapt_document, adapt_theme, LIBRARY_ALIAS};

/// Writes the Typst files that Calepin compiles in place of a document. Each
/// holds the theme with the document's text in it, so that the text can use
/// what the theme defines.
#[derive(Debug, Clone, Default)]
pub(super) struct EntryWriter {
    library: String,
    body: String,
}

impl EntryWriter {
    /// Reads the document once, so that one build sees one version of it.
    pub(super) fn new(layout: &LayoutPaths, library: String) -> Result<Self> {
        let source = std::fs::read_to_string(&layout.input)
            .with_context(|| format!("failed to read {}", layout.input.display()))?;
        Ok(Self {
            body: adapt_document(&source, &library),
            library,
        })
    }

    pub(super) fn write_query(
        &self,
        layout: &LayoutPaths,
        theme: &ThemeSelection,
        store: &Value,
    ) -> Result<PathBuf> {
        self.write(layout, QUERY_ENTRY, theme, &Value::Null, store, None)
    }

    /// `generation` identifies the results this file belongs to. A preview that
    /// reads newer results stops instead of mixing them with older text.
    pub(super) fn write_render(
        &self,
        layout: &LayoutPaths,
        theme: &ThemeSelection,
        page_meta: &Value,
        store: &Value,
        generation: &str,
    ) -> Result<PathBuf> {
        let generation = Some(generation);
        self.write(layout, RENDER_ENTRY, theme, page_meta, store, generation)
    }

    fn write(
        &self,
        layout: &LayoutPaths,
        name: &str,
        theme: &ThemeSelection,
        page_meta: &Value,
        store: &Value,
        generation: Option<&str>,
    ) -> Result<PathBuf> {
        let input = &layout.input_rel;
        let context = NotebookTemplateContext {
            input_path: slash_path(input),
            input_dir: input.parent().map(slash_path).unwrap_or_default(),
            input_stem: input
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default(),
            title: page_meta
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            body: self.body.clone(),
            page_meta: page_meta.clone(),
            store: store.clone(),
        };
        let themed = notebook_source(theme, &context)?;
        let chrome = themed.is_some();
        let text = match themed {
            // An empty layout adds nothing around the document.
            Some(theme) if theme.source.trim().is_empty() => context.body,
            Some(theme) => adapt_theme(&theme.source, &self.library),
            None => context.body,
        };
        let generation = generation.map_or("none".to_string(), typst_string);
        let library = typst_string(&self.library);
        // The library has a name of its own here. Importing its contents would
        // hide Typst functions and names that the document chooses.
        let entry = format!(
            "#import {library} as {LIBRARY_ALIAS}\n\
             #let target = {LIBRARY_ALIAS}._target-name\n\
             #show: {LIBRARY_ALIAS}._entry.with(chrome: {chrome}, generation: {generation})\n\
             \n{text}\n"
        );
        let relative = layout.entry_relative_path(name);
        write_if_changed(&layout.root.join(&relative), entry)?;
        Ok(relative)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::typst::testfixtures;

    #[test]
    fn query_and_render_entries_are_separate_files() {
        let dir = tempfile::tempdir().unwrap();
        let layout = testfixtures::layout(dir.path());
        std::fs::write(&layout.input, "Text").unwrap();
        let writer = EntryWriter::new(&layout, "/.calepin/calepin.typ".into()).unwrap();
        let theme = ThemeSelection::Typst;

        let query = writer.write_query(&layout, &theme, &Value::Null).unwrap();
        let render = writer
            .write_render(&layout, &theme, &Value::Null, &Value::Null, "g")
            .unwrap();

        assert_ne!(query, render);
        assert!(layout.root.join(query).is_file());
        assert!(layout.root.join(render).is_file());
    }
}
