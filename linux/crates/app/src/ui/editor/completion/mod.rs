//! Completion in the SQL editor: the session's schema catalog, the
//! keywords, the snippets and the saved queries that have a keyword.

mod fuzzy;
mod proposal_kind;
mod proposal_list;
mod proposal_list_imp;
mod saved_query_insertion;
mod sql_completion_provider;
mod sql_completion_provider_imp;
mod sql_proposal;
mod sql_proposal_imp;
#[cfg(test)]
mod tests;

#[cfg(test)]
pub(super) use tests::accept_builtin_snippet;

pub use sql_completion_provider::SqlCompletionProvider;
pub(crate) use tablepro_core::sql_syntax::completion::{CatalogHome, CompletionScope, tables_named};
pub(crate) use tablepro_session::completion::read_catalog;
