use std::sync::Arc;

use libadwaita as adw;
use uuid::Uuid;

use super::super::browse_tab::BrowseTab;
use super::super::editor::SqlEditor;
use super::{editor_label, structure_target, tab_identity, tab_spec};

/// Snapshot of a tab the user just closed, which the shell keeps for
/// Ctrl+Shift+T, so a reopen builds its tab the way a restore does,
/// through a `TabSpec`. Pending edits are not kept: the close has
/// already cleared them.
#[derive(Debug, Clone)]
pub enum ClosedTabDescriptor {
    Editor {
        query: String,
        file: Option<crate::workspace::EditorFileRecord>,
        database: Option<String>,
        name: Option<String>,
        ordinal: usize,
        untitled: bool,
    },
    Table {
        schema: Option<String>,
        table: String,
        offset: u64,
        page_size: u64,
        sort: Option<(usize, bool)>,
        filter: tablepro_core::FilterSet,
    },
    Structure {
        schema: Option<String>,
        table: String,
    },
    Diagram {
        schema: Option<String>,
        places: Vec<crate::workspace::DiagramPlace>,
    },
    Key {
        key: String,
    },
}

pub(super) const CLOSED_TABS_CAPACITY: usize = 10;

pub struct EditorTabSlot {
    pub editor: SqlEditor,
    pub page: adw::TabPage,
    /// The file this tab's text is written to. The text itself lives in
    /// the buffer, not here.
    pub draft: tablepro_storage::DraftId,
    /// Its number among the editor tabs when it opened, which names it
    /// while it has no text.
    pub ordinal: usize,
    /// What the tab is named after, kept so titling the tabs again does
    /// not read the buffer.
    pub label: editor_label::EditorLabel,
    // Apart from `label`, which goes on following the text, so clearing the name brings back the current one.
    pub name: Option<String>,
}

impl EditorTabSlot {
    pub(crate) fn is_untitled(&self) -> bool {
        matches!(self.label, editor_label::EditorLabel::Untitled(_))
    }
}

pub struct StructureTabSlot {
    pub id: Uuid,
    pub structure: crate::ui::structure_tab::StructureTab,
    pub page: adw::TabPage,
    pub schema: Option<String>,
    /// Empty in `New` mode until SaveCompleted carries the canonical
    /// table name back from the driver. Edit mode populates from the
    /// sidebar click or restore record.
    pub table: String,
    pub mode: crate::ui::structure_tab::StructureMode,
}

/// A tab showing a schema's ER diagram.
pub struct DiagramTabSlot {
    pub page: adw::TabPage,
    pub schema: Option<String>,
    pub diagram: crate::ui::diagram::DiagramTab,
}

/// A tab showing one table's rows. The table's structure opens in a
/// tab of its own: one TabPage per surface, as GNOME Files and Builder
/// do.
pub struct TableTabSlot {
    pub id: Uuid,
    pub page: adw::TabPage,
    pub schema: Option<String>,
    pub table: String,
    pub browse: BrowseTab,
    pub structure: Option<crate::ui::structure_tab::StructureTab>,
}

/// A tab showing one key of a key-value engine.
pub struct KeyTabSlot {
    pub page: adw::TabPage,
    pub tab: crate::ui::key_tab::KeyTab,
}

// Never saved or reopened: opens live against the session's current process list.
pub struct ProcessesTabSlot {
    pub page: adw::TabPage,
    pub tab: crate::ui::processes_tab::ProcessesTab,
}

// Never saved, reopened or offered to the assistant: a shell ends with its workspace, a client with its connection.
pub struct TerminalTabSlot {
    pub page: adw::TabPage,
    pub tab: crate::ui::terminal::TerminalTab,
    pub open: tab_spec::TerminalOpen,
    pub title: String,
    // user@host of an SSH shell, which the tab names whatever the server sets as its title.
    pub server: Option<String>,
    // Read by the launch guard on the session's thread, so a client never starts in a tab that closed.
    pub closed: Arc<std::sync::atomic::AtomicBool>,
}

/// A tab in the workspace.
///
/// - **Table**: one (schema, table) entity in Data (Browse grid)
///   view. Default for every sidebar single-click.
/// - **Editor**: a free-form SQL workspace, orthogonal to any one
///   table.
/// - **Structure**: the DDL editor, for a new table's draft or an
///   existing table.
/// - **Diagram**: a schema's ER diagram.
pub enum WorkspaceTab {
    Editor(EditorTabSlot),
    Structure(StructureTabSlot),
    Table(TableTabSlot),
    Diagram(DiagramTabSlot),
    Key(KeyTabSlot),
    Processes(ProcessesTabSlot),
    #[cfg_attr(
        not(feature = "terminal"),
        expect(dead_code, reason = "a build without the terminal never makes one")
    )]
    Terminal(TerminalTabSlot),
}

impl WorkspaceTab {
    /// The Browse tab. Only `Table` slots carry one.
    pub fn browse_tab(&self) -> Option<&BrowseTab> {
        match self {
            WorkspaceTab::Table(s) => Some(&s.browse),
            _ => None,
        }
    }

    pub fn structure_tab(&self) -> Option<&crate::ui::structure_tab::StructureTab> {
        match self {
            WorkspaceTab::Structure(s) => Some(&s.structure),
            WorkspaceTab::Table(s) => s.structure.as_ref(),
            _ => None,
        }
    }

    /// The sidebar row the tab shows: its table, or its key.
    pub(crate) fn sidebar_object(&self) -> Option<tablepro_core::meta::TableRef> {
        match self {
            WorkspaceTab::Table(s) => Some(tablepro_core::meta::TableRef::new(s.schema.clone(), s.table.clone())),
            WorkspaceTab::Key(s) => Some(tablepro_core::meta::TableRef::unqualified(s.tab.key())),
            WorkspaceTab::Editor(_)
            | WorkspaceTab::Structure(_)
            | WorkspaceTab::Diagram(_)
            | WorkspaceTab::Processes(_)
            | WorkspaceTab::Terminal(_) => None,
        }
    }

    pub fn page(&self) -> &adw::TabPage {
        match self {
            WorkspaceTab::Editor(slot) => &slot.page,
            WorkspaceTab::Structure(slot) => &slot.page,
            WorkspaceTab::Table(slot) => &slot.page,
            WorkspaceTab::Diagram(slot) => &slot.page,
            WorkspaceTab::Key(slot) => &slot.page,
            WorkspaceTab::Processes(slot) => &slot.page,
            WorkspaceTab::Terminal(slot) => &slot.page,
        }
    }

    /// The database an editor tab moved to off the connection's.
    pub(crate) fn moved_to(&self) -> Option<String> {
        match self {
            WorkspaceTab::Editor(slot) => slot.editor.tab_database(),
            _ => None,
        }
    }

    /// What the tab's title is made from.
    pub(crate) fn identity(&self) -> tab_identity::TabIdentity {
        use tab_identity::TabIdentity;
        match self {
            WorkspaceTab::Editor(slot) => match &slot.name {
                Some(name) => TabIdentity::NamedEditor {
                    name: name.clone(),
                    automatic: slot.label.clone(),
                },
                None => TabIdentity::Editor(slot.label.clone()),
            },
            WorkspaceTab::Structure(slot) => TabIdentity::Structure(structure_target::StructureTarget::of(
                slot.schema.as_deref(),
                &slot.table,
            )),
            WorkspaceTab::Table(slot) => TabIdentity::Table(tablepro_core::meta::TableRef::new(
                slot.schema.clone(),
                slot.table.clone(),
            )),
            WorkspaceTab::Diagram(slot) => TabIdentity::Diagram(slot.schema.clone()),
            WorkspaceTab::Key(slot) => TabIdentity::Key(slot.tab.key().to_owned()),
            WorkspaceTab::Processes(_) => TabIdentity::Processes,
            WorkspaceTab::Terminal(slot) => TabIdentity::Terminal {
                title: slot.title.clone(),
                open: slot.open.clone(),
                server: slot.server.clone(),
            },
        }
    }
}
