use tablepro_core::meta::TableRef;

use super::editor_label::EditorLabel;
use super::structure_target::StructureTarget;

/// What a tab shows, as far as its title goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TabIdentity {
    Table(TableRef),
    Structure(StructureTarget),
    Editor(EditorLabel),
    NamedEditor {
        name: String,
        automatic: EditorLabel,
    },
    /// The ER diagram of a schema.
    Diagram(Option<String>),
    /// A key-value engine's key, by the name the sidebar lists it as.
    Key(String),
    /// The session's Server Processes view.
    Processes,
    // The title the program set, or empty before it set one, and the SSH server a shell runs on.
    Terminal {
        title: String,
        open: super::tab_spec::TerminalOpen,
        server: Option<String>,
    },
}
