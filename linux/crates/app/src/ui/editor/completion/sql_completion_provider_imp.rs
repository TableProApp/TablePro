use std::cell::OnceCell;
use std::future::Future;
use std::pin::Pin;

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use sourceview5::subclass::prelude::*;
use sourceview5::{CompletionCell, CompletionColumn, CompletionContext, CompletionProposal};

use super::fuzzy;
use super::proposal_kind::ProposalKind;
use super::saved_query_insertion::insert_saved_query;
use super::sql_completion_provider::{ProviderDeps, column_text, replace_word, replace_word_with_snippet};
use super::sql_proposal::SqlProposal;
use crate::services::snippet_library::SnippetOrigin;

/// Ahead of the document's own words.
const PRIORITY: i32 = 100;

#[derive(Default)]
pub struct SqlCompletionProvider {
    pub deps: OnceCell<ProviderDeps>,
    pub home: std::cell::RefCell<super::catalog_read::CatalogHome>,
    /// The session the window holds for the tab's database, whose catalog
    /// is that database's own.
    pub catalog_session: std::cell::RefCell<Option<std::sync::Arc<tablepro_session::Session>>>,
}

#[glib::object_subclass]
impl ObjectSubclass for SqlCompletionProvider {
    const NAME: &'static str = "TableProSqlCompletionProvider";
    type Type = super::sql_completion_provider::SqlCompletionProvider;
    type Interfaces = (sourceview5::CompletionProvider,);
}

impl ObjectImpl for SqlCompletionProvider {}

impl CompletionProviderImpl for SqlCompletionProvider {
    fn title(&self) -> Option<glib::GString> {
        Some(crate::i18n::pgettext("completion group", "Database").into())
    }

    fn priority(&self, _context: &CompletionContext) -> i32 {
        PRIORITY
    }

    fn is_trigger(&self, _iter: &gtk4::TextIter, c: char) -> bool {
        c == '.'
    }

    fn populate_future(
        &self,
        context: &CompletionContext,
    ) -> Pin<Box<dyn Future<Output = Result<gio::ListModel, glib::Error>>>> {
        let provider = self.obj().clone();
        let context = context.clone();
        Box::pin(async move {
            // sourceview5 polls this on a later turn of the main loop, and the context holds its view
            // weakly, so the view can be gone by now.
            let Some(view) = context.view() else {
                return Ok(provider.empty());
            };
            let Some((begin, _)) = context.bounds() else {
                return Ok(provider.empty());
            };
            let word = context.word();
            Ok(provider.proposals(&view.buffer(), begin.offset(), &word).await)
        })
    }

    fn refilter(&self, context: &CompletionContext, model: &gio::ListModel) {
        self.obj().refilter(&context.word(), model);
    }

    fn display(&self, context: &CompletionContext, proposal: &CompletionProposal, cell: &CompletionCell) {
        let Some(proposal) = proposal.downcast_ref::<SqlProposal>() else {
            return;
        };
        let word = context.word();
        match cell.column() {
            CompletionColumn::Icon => match proposal.kind().icon_name() {
                Some(icon) => cell.set_icon_name(icon),
                None => cell.set_text(None),
            },
            CompletionColumn::TypedText => {
                let text = proposal.shown_text(&word);
                match fuzzy::highlight(&text, &fuzzy::casefold(&word)) {
                    Some(attrs) => cell.set_text_with_attributes(&text, &attrs),
                    None => cell.set_text(Some(&text)),
                }
            }
            column => cell.set_text(column_text(proposal, column).as_deref()),
        }
    }

    fn activate(&self, context: &CompletionContext, proposal: &CompletionProposal) {
        let (Some(proposal), Some(buffer), Some((begin, end))) = (
            proposal.downcast_ref::<SqlProposal>(),
            context.buffer(),
            context.bounds(),
        ) else {
            return;
        };
        let word = context.word();
        // The rows for the last word stay until the ranking for this one
        // lands, and one this word does not match is never inserted.
        if !fuzzy::matches_word(proposal.label(), &word) {
            return;
        }
        if let ProposalKind::Snippet(offered) = proposal.kind() {
            let (Some(view), Some(deps)) = (context.view(), self.deps.get()) else {
                return;
            };
            match &offered.origin {
                SnippetOrigin::SavedQuery(query) => insert_saved_query(&view, query, begin, end),
                SnippetOrigin::BuiltIn(_) => {
                    if let Some(snippet) = deps.snippets.snippet(offered) {
                        replace_word_with_snippet(&view, &snippet, begin, end);
                    }
                }
            }
            return;
        }
        replace_word(buffer.upcast_ref(), begin, end, &proposal.insert_text(&word));
    }
}
