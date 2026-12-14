/// A section of the shortcuts dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShortcutSection {
    General,
    Tabs,
    BrowseTable,
    DataGrid,
    SqlEditor,
    TableStructure,
    ErDiagram,
}

impl ShortcutSection {
    // Its id in data/resources/builder/shortcuts-dialog.ui.
    pub(crate) const fn dialog_id(self) -> &'static str {
        match self {
            Self::General => "section-general",
            Self::Tabs => "section-tabs",
            Self::BrowseTable => "section-browse-table",
            Self::DataGrid => "section-data-grid",
            Self::SqlEditor => "section-sql-editor",
            Self::TableStructure => "section-table-structure",
            Self::ErDiagram => "section-er-diagram",
        }
    }
}
