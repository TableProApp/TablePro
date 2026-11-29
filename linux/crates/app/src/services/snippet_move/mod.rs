// The upgrade step that copies the snippets folder into saved queries once per install (Linux ADR 0050).

pub mod conversion;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::path::Path;

use gtk4::prelude::*;
use tablepro_linux_platform::AppSettings;
use tablepro_session::runtime::Tasks;
use tablepro_storage::SavedQueries;
use tablepro_storage::saved_queries::{ImportOutcome, ImportedQuery, NewSavedQuery};

use conversion::{GtkChunk, keyword_text};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderSnippet {
    pub language: String,
    pub trigger: String,
    pub name: Option<String>,
    pub chunks: Vec<GtkChunk>,
}

// Recorded only once the queries are written, so a launch that could not write them tries again.
pub async fn move_once(folder: &Path, store: SavedQueries, tasks: &Tasks, settings: &AppSettings) {
    if settings.snippets_moved() {
        return;
    }
    let queries = planned(read_folder(folder));
    if !queries.is_empty() {
        let importing = tasks.spawn_task(async move { store.import(&queries).await });
        match importing.await {
            Ok(Ok(outcomes)) => log_outcomes(&outcomes),
            Ok(Err(error)) => {
                tracing::warn!(code = error.code(), "the snippets were not saved as saved queries");
                return;
            }
            Err(failure) => {
                tracing::warn!(%failure, "saving the snippets as saved queries did not finish");
                return;
            }
        }
    }
    if let Err(error) = settings.set_snippets_moved(true) {
        tracing::warn!(%error, "the snippets move was not recorded");
    }
}

// GtkSourceView reads the files as the editor did, on the GTK thread its objects belong to.
pub fn read_folder(folder: &Path) -> Vec<FolderSnippet> {
    let Some(folder) = folder.to_str() else {
        tracing::warn!(folder = %folder.display(), "the snippets folder's path is not UTF-8");
        return Vec::new();
    };
    let manager = sourceview5::SnippetManager::builder()
        .search_path(vec![folder.to_owned()])
        .build();
    let all = manager.list_all();
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut snippets = Vec::new();
    for snippet in (0..all.n_items()).filter_map(|at| all.item(at).and_downcast::<sourceview5::Snippet>()) {
        let trigger = snippet.property::<Option<String>>("trigger");
        let language = snippet.property::<Option<String>>("language-id");
        let (Some(trigger), Some(language)) = (trigger, language) else {
            continue;
        };
        // The manager hands out the first snippet for a language and trigger, so a later one was never offered.
        if !seen.insert((language.clone(), trigger.clone())) {
            continue;
        }
        let chunks = (0..snippet.n_chunks())
            .map(|nth| {
                let chunk = snippet.nth_chunk(nth);
                GtkChunk {
                    spec: chunk.spec().map(|spec| spec.to_string()).unwrap_or_default(),
                    focus: chunk.focus_position(),
                }
            })
            .collect();
        snippets.push(FolderSnippet {
            language,
            trigger,
            name: snippet
                .property::<Option<String>>("name")
                .filter(|name| !name.trim().is_empty()),
            chunks,
        });
    }
    snippets
}

// A trigger's `sql` snippet goes first, so the one written for every engine keeps the keyword.
pub fn planned(mut snippets: Vec<FolderSnippet>) -> Vec<ImportedQuery> {
    snippets.sort_by(|left, right| {
        (&left.trigger, left.language != SQL_LANGUAGE, &left.language).cmp(&(
            &right.trigger,
            right.language != SQL_LANGUAGE,
            &right.language,
        ))
    });
    let mut written: HashSet<(String, String)> = HashSet::new();
    let mut queries = Vec::new();
    for snippet in snippets {
        let text = keyword_text(&snippet.chunks);
        if !written.insert((snippet.trigger.clone(), text.clone())) {
            continue;
        }
        queries.push(ImportedQuery {
            query: NewSavedQuery {
                name: snippet.name.unwrap_or_else(|| snippet.trigger.clone()),
                query: text,
                connection_id: None,
                connection_name: String::new(),
            },
            keyword: Some(snippet.trigger),
        });
    }
    queries
}

const SQL_LANGUAGE: &str = "sql";

fn log_outcomes(outcomes: &[ImportOutcome]) {
    for outcome in outcomes {
        match outcome {
            ImportOutcome::Added {
                id, dropped: Some(why), ..
            } => tracing::info!(%id, ?why, "a snippet became a saved query without its trigger"),
            ImportOutcome::Added { .. } => {}
            ImportOutcome::AlreadySaved => tracing::info!("a snippet was already a saved query"),
            ImportOutcome::TooLarge => tracing::warn!("a snippet too large for a saved query was not moved"),
        }
    }
    tracing::info!(count = outcomes.len(), "the snippets are saved queries now");
}
