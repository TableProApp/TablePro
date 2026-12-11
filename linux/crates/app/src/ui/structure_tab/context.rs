//! What the Structure tab knows about the table it edits: whether it
//! exists, the definition the last read returned, the dialect whose
//! DDL rules decide which changes each row offers, and the character
//! sets the server offers.

use std::rc::Rc;
use std::sync::Arc;

use tablepro_core::column::ColumnDefault;
use tablepro_core::ddl::{
    CharacterSet, ColumnCapabilities, DdlCapabilities, DdlDialect, DefaultRefusal, DraftColumn, Permission,
    StructureAbilities, TableDefinition,
};
use tablepro_core::dialect::SqlDialect;

use super::StructureMode;

/// The lists build their rows from this while the tab changes their
/// stores, so it lives apart from the model the tab is changing.
pub(super) struct StructureContext {
    pub mode: StructureMode,
    /// The connection's dialect, which plans the DDL. `None` until the
    /// first read, and the SQL cannot be written before then.
    pub dialect: Option<Arc<dyn SqlDialect>>,
    /// The table as the last read returned it, which Save plans against
    /// and Discard restores. `None` for a new table.
    pub definition: Option<TableDefinition>,
    pub character_sets: CharacterSets,
}

/// The server's character sets, read apart from the definition, so a
/// table opens without waiting for them and stays editable when they
/// cannot be read.
#[derive(Debug, Clone, Default)]
pub(super) enum CharacterSets {
    /// Not read yet, or the engine offers none.
    #[default]
    Unread,
    Read(Rc<[CharacterSet]>),
    Unreadable,
}

impl StructureContext {
    /// The core's reading of what this tab may change.
    pub(super) fn abilities(&self) -> StructureAbilities<'_> {
        StructureAbilities::new(
            self.dialect.as_deref(),
            self.definition.as_ref(),
            self.mode == StructureMode::New,
        )
    }

    pub(super) fn ddl(&self) -> Option<&dyn DdlDialect> {
        self.abilities().ddl()
    }

    /// The definition Save diffs the draft against: none for a new table.
    pub(super) fn original(&self) -> Option<&TableDefinition> {
        self.abilities().original()
    }

    pub(super) fn capabilities(&self) -> DdlCapabilities {
        self.abilities().capabilities()
    }

    pub(super) fn type_suggestions(&self) -> &'static [&'static str] {
        self.abilities().type_suggestions()
    }

    pub(super) fn column_permissions(&self, column: &DraftColumn) -> ColumnCapabilities {
        self.abilities().column(column)
    }

    pub(super) fn table_permission(&self, allowed: bool) -> Permission {
        self.abilities().table_permission(allowed)
    }

    pub(super) fn can_add_column(&self) -> bool {
        self.abilities().can_add_column()
    }

    pub(super) fn can_add_index(&self) -> bool {
        self.abilities().can_add_index()
    }

    pub(super) fn can_add_foreign_key(&self) -> bool {
        self.abilities().can_add_foreign_key()
    }

    pub(super) fn offers_character_sets(&self) -> bool {
        self.abilities().offers_character_sets()
    }

    /// The character sets as read, empty until they are.
    pub(super) fn character_set_catalog(&self) -> Rc<[CharacterSet]> {
        match &self.character_sets {
            CharacterSets::Read(sets) => sets.clone(),
            CharacterSets::Unread | CharacterSets::Unreadable => Rc::from(Vec::new()),
        }
    }

    pub(super) fn auto_increment_maximum(&self, column: &DraftColumn) -> u64 {
        self.abilities().auto_increment_maximum(column)
    }

    pub(super) fn default_text(&self, column: &DraftColumn) -> String {
        self.abilities().default_text(column)
    }

    pub(super) fn parse_default(&self, column: &DraftColumn, text: &str) -> Result<ColumnDefault, String> {
        self.abilities()
            .parse_default(column, text)
            .map_err(|refusal| match refusal {
                DefaultRefusal::NotConnected => crate::i18n::gettext("Connect to a database to check the default."),
                DefaultRefusal::Syntax(error) => crate::ui::error_text::expression_syntax_message(&error),
            })
    }
}
