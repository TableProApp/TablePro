use tablepro_core::meta::TableRef;
use tablepro_storage::DraftId;

use super::structure_target::StructureTarget;
use crate::ui::browse_tab::{InitialSort, TableFilter};
use crate::workspace::{DiagramPlace, EditorFileRecord};

/// A tab to open. Every way a tab opens builds one of these: the sidebar,
/// the overview's new-tab button, a restore and a reopen.
#[derive(Debug, Clone)]
pub(crate) enum TabSpec {
    Editor {
        initial_query: Option<String>,
        /// The draft a restored tab keeps writing to. `None` gives a new
        /// tab a new draft, written at once.
        draft: Option<DraftId>,
        /// The `.sql` file a restored or reopened tab is saved to.
        file: Option<EditorFileRecord>,
        /// The database the editor bar moved a restored tab to.
        database: Option<String>,
        name: Option<String>,
        // Kept only while no open tab has it, so two tabs never share a number.
        ordinal: Option<usize>,
        untitled: bool,
    },
    Table {
        table: TableRef,
        page: TablePage,
        filter: TableFilter,
    },
    Structure {
        target: StructureTarget,
    },
    /// The ER diagram of a schema, or of the default one of an engine
    /// without schemas.
    Diagram {
        schema: Option<String>,
        /// Where the user put tables, for a restored or reopened tab.
        places: Vec<DiagramPlace>,
    },
    /// A key-value engine's key, by the name the sidebar lists it as.
    Key {
        key: String,
    },
    /// The session's Server Processes view.
    Processes,
    #[cfg_attr(
        not(feature = "terminal"),
        expect(dead_code, reason = "a build without the terminal never opens one")
    )]
    Terminal {
        open: TerminalOpen,
    },
}

// The account's shell, the session's own client by name, where None is the first client the session offers, or a shell
// on the SSH server of the session's tunnel.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    not(feature = "terminal"),
    expect(dead_code, reason = "a build without the terminal never opens one")
)]
pub(crate) enum TerminalOpen {
    Shell,
    Client {
        name: Option<String>,
        // The file the client runs, and a Reopen runs again; None opens its prompt.
        #[cfg(feature = "terminal")]
        script: Option<std::sync::Arc<tablepro_terminal::CliScript>>,
    },
    SshShell,
}

impl TabSpec {
    pub(crate) fn new_editor(initial_query: Option<String>) -> Self {
        Self::Editor {
            initial_query,
            draft: None,
            file: None,
            database: None,
            name: None,
            ordinal: None,
            untitled: false,
        }
    }
}

/// Where a table tab opens in its rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TablePage {
    pub offset: u64,
    pub page_size: u64,
    pub sort: InitialSort,
}

impl TablePage {
    pub(crate) fn first(page_size: u64) -> Self {
        Self {
            offset: 0,
            page_size,
            sort: InitialSort::Default,
        }
    }
}
