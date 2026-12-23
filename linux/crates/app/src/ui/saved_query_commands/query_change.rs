use tablepro_storage::StorageError;

use super::keyword_prompt::keyword_failure_text;
use crate::i18n::gettext;

#[derive(Debug, Clone, Copy)]
pub(crate) enum QueryChange {
    Rename,
    Keyword,
    Move,
    Delete,
}

impl QueryChange {
    // `None` for a change that never finished.
    pub(crate) fn failure_text(self, error: Option<&StorageError>) -> String {
        match (self, error) {
            (_, Some(StorageError::NotInitialised)) => unavailable_text(),
            (Self::Rename, Some(StorageError::NameTaken)) => {
                gettext("That name is already used by another saved query.")
            }
            (Self::Rename, Some(StorageError::TooLarge { .. })) => gettext("That name is too long."),
            (Self::Rename, Some(StorageError::EmptyName)) => gettext("Enter a name for the saved query."),
            (Self::Move, Some(StorageError::NotFound)) => {
                gettext("The saved query or destination folder was deleted elsewhere.")
            }
            (Self::Rename | Self::Delete, Some(StorageError::NotFound)) => {
                gettext("That saved query was deleted elsewhere.")
            }
            (Self::Keyword, Some(error)) => keyword_failure_text(error),
            (Self::Rename, _) => gettext("Could not rename that saved query."),
            (Self::Keyword, None) => gettext("The keyword could not be set."),
            (Self::Move, _) => gettext("Could not move that saved query."),
            (Self::Delete, _) => gettext("Could not delete that saved query."),
        }
    }
}

pub(crate) fn unavailable_text() -> String {
    gettext("Saved queries are unavailable. Restart TablePro to try again.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_change_says_what_went_wrong() {
        let said = |change: QueryChange, error: StorageError| change.failure_text(Some(&error));

        assert_eq!(
            said(QueryChange::Rename, StorageError::NameTaken),
            "That name is already used by another saved query."
        );
        for change in [QueryChange::Rename, QueryChange::Keyword, QueryChange::Delete] {
            assert_eq!(
                said(change, StorageError::NotFound),
                "That saved query was deleted elsewhere."
            );
        }
        assert_eq!(
            said(QueryChange::Move, StorageError::NotFound),
            "The saved query or destination folder was deleted elsewhere."
        );
        assert_eq!(
            said(QueryChange::Keyword, StorageError::KeywordTaken),
            "This keyword is already in use"
        );
    }

    #[test]
    fn a_failure_with_no_reason_of_its_own_names_the_change() {
        for (change, said) in [
            (QueryChange::Rename, "Could not rename that saved query."),
            (QueryChange::Keyword, "The keyword could not be set."),
            (QueryChange::Move, "Could not move that saved query."),
            (QueryChange::Delete, "Could not delete that saved query."),
        ] {
            assert_eq!(change.failure_text(None), said);
            assert_eq!(
                change.failure_text(Some(&StorageError::Schema("damaged".to_owned()))),
                said
            );
            assert_eq!(
                change.failure_text(Some(&StorageError::NotInitialised)),
                "Saved queries are unavailable. Restart TablePro to try again."
            );
        }
    }
}
