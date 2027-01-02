use super::{
    ColumnCapabilities, DdlCapabilities, DdlDialect, DraftColumn, DraftType, Permission, RefusalReason,
    TableDefinition, TableDraft, default_text, parse_default, primary_key_permission,
};
use crate::column::{BoolStorage, ColumnDefault, ColumnKind, ColumnType};
use crate::dialect::SqlDialect;
use crate::meta::IndexInfo;
use crate::sql_syntax::{ExpressionSyntaxError, TypeSyntaxError};

/// What a structure editor may change and how it reads what the user
/// types, from the engine's DDL rules and the table as one read returned
/// it. Every app's editor asks this, so a control is on only where the
/// engine takes its change.
#[derive(Debug, Clone, Copy)]
pub struct StructureAbilities<'a> {
    /// The connection's dialect; `None` before the first read, when
    /// nothing can be planned.
    dialect: Option<&'a dyn SqlDialect>,
    /// The table as read. `None` for a new table and for one not read yet.
    original: Option<&'a TableDefinition>,
    new_table: bool,
}

/// Why a typed default is not one the draft can hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DefaultRefusal {
    /// No connection has given the dialect that reads it yet.
    NotConnected,
    Syntax(ExpressionSyntaxError),
}

/// A typed Next Auto Increment that is no value the numbered column
/// takes: a whole number from 1 to `maximum` is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidNextAutoIncrement {
    pub maximum: u64,
}

impl<'a> StructureAbilities<'a> {
    pub fn new(dialect: Option<&'a dyn SqlDialect>, original: Option<&'a TableDefinition>, new_table: bool) -> Self {
        Self {
            dialect,
            // A new table has nothing to diff against, whatever was read.
            original: original.filter(|_| !new_table),
            new_table,
        }
    }

    pub fn dialect(&self) -> Option<&'a dyn SqlDialect> {
        self.dialect
    }

    pub fn ddl(&self) -> Option<&'a dyn DdlDialect> {
        self.dialect.and_then(|dialect| dialect.ddl())
    }

    /// The definition a save diffs the draft against: none for a new table.
    pub fn original(&self) -> Option<&'a TableDefinition> {
        self.original
    }

    pub fn is_new_table(&self) -> bool {
        self.new_table
    }

    pub fn capabilities(&self) -> DdlCapabilities {
        let Some(ddl) = self.ddl() else {
            return DdlCapabilities::default();
        };
        match self.original {
            Some(definition) => ddl.table_capabilities(definition),
            None => *ddl.capabilities(),
        }
    }

    pub fn type_suggestions(&self) -> &'static [&'static str] {
        self.ddl().map(|ddl| ddl.type_suggestions()).unwrap_or_default()
    }

    /// The type a column added to the draft starts with.
    pub fn default_column_type(&self) -> &'static str {
        self.ddl().map_or("text", |ddl| ddl.default_column_type())
    }

    /// Which changes the row of `column` offers. A column the user added
    /// is only a draft, so everything about it can change, apart from
    /// joining the primary key of a table whose key is held, and a
    /// default or NOT NULL the engine has no such thing as.
    pub fn column(&self, column: &DraftColumn) -> ColumnCapabilities {
        let capabilities = self.capabilities();
        let (Some(ddl), Some(definition), Some(original)) = (self.ddl(), self.original, column.original.as_ref())
        else {
            let primary_key = match self.original {
                Some(definition) => primary_key_permission(&capabilities, definition),
                None => Permission::Allowed,
            };
            return ColumnCapabilities {
                rename: Permission::Allowed,
                drop: Permission::Allowed,
                alter_type: Permission::Allowed,
                alter_nullability: Permission::unless(capabilities.required_columns, RefusalReason::EngineUnsupported),
                alter_default: Permission::unless(capabilities.column_defaults, RefusalReason::EngineUnsupported),
                alter_primary_key: primary_key,
                alter_auto_increment: Permission::Allowed,
                alter_comment: Permission::unless(capabilities.column_comments, RefusalReason::EngineUnsupported),
                alter_collation: Permission::unless(capabilities.column_collations, RefusalReason::EngineUnsupported),
            };
        };
        ddl.column_capabilities(definition, original)
    }

    /// Whether an index the table had when it was read may be dropped.
    /// One added in the draft is only an entry in it.
    pub fn index_removal(&self, index: &IndexInfo) -> Permission {
        let (Some(ddl), Some(original)) = (self.ddl(), self.original) else {
            return Permission::Allowed;
        };
        match original.indexes.iter().any(|known| known.name == index.name) {
            true => ddl.index_removal(original, index),
            false => Permission::Allowed,
        }
    }

    /// The engine's word on a table-wide change, which a new table, only
    /// a draft, always takes.
    pub fn table_permission(&self, allowed: bool) -> Permission {
        match self.new_table {
            true => Permission::Allowed,
            false => Permission::unless(allowed, RefusalReason::EngineUnsupported),
        }
    }

    /// An index the draft added is only an entry in it, so it goes
    /// whatever the engine drops.
    pub fn remove_index(&self, index: &IndexInfo) -> Permission {
        let known = self
            .original
            .is_some_and(|original| original.indexes.iter().any(|known| known.name == index.name));
        if !known {
            return Permission::Allowed;
        }
        self.table_permission(self.capabilities().drop_index)
            .and(|| self.index_removal(index))
    }

    pub fn remove_foreign_key(&self) -> Permission {
        self.table_permission(self.capabilities().drop_foreign_key)
    }

    pub fn can_add_column(&self) -> bool {
        self.new_table || self.capabilities().add_column
    }

    pub fn can_add_index(&self) -> bool {
        self.capabilities().create_index
    }

    /// A new table declares its keys inside CREATE TABLE, which every
    /// engine that creates tables takes.
    pub fn can_add_foreign_key(&self) -> bool {
        let capabilities = self.capabilities();
        let allowed = match self.new_table {
            true => capabilities.create_table,
            false => capabilities.add_foreign_key,
        };
        allowed && self.ddl().is_some()
    }

    /// Whether the table's own character set, collation and next
    /// AUTO_INCREMENT can change. A new table takes the server's.
    pub fn offers_table_options(&self) -> bool {
        !self.new_table && self.capabilities().table_options
    }

    /// Whether the editor needs the server's character sets: a text
    /// column's, or the table's own on an engine that changes them.
    pub fn offers_character_sets(&self) -> bool {
        self.capabilities().column_collations || self.offers_table_options()
    }

    /// Whether `column`'s type holds text, the only kind a character set
    /// and collation apply to.
    pub fn takes_character_set(&self, column: &DraftColumn) -> bool {
        self.resolved_type(column)
            .is_some_and(|column_type| matches!(column_type.kind, ColumnKind::Text { .. } | ColumnKind::Enum { .. }))
    }

    /// Whether the engine's parser takes the column's type as one type.
    pub fn type_problem(&self, column: &DraftColumn) -> Option<TypeSyntaxError> {
        match &column.column_type {
            DraftType::Catalog(_) => None,
            DraftType::Typed(text) => self.type_problem_of(column, text),
        }
    }

    /// Whether the engine's parser takes `text`, typed as the type of
    /// `column`, as one type. The catalogue's own declaration, typed back
    /// as it was, is never parsed again.
    pub fn type_problem_of(&self, column: &DraftColumn, text: &str) -> Option<TypeSyntaxError> {
        let declared = column
            .original
            .as_ref()
            .is_some_and(|original| DraftType::Catalog(original.info.column_type.clone()).text() == text);
        if declared {
            return None;
        }
        self.dialect?.parse_type(text).err()
    }

    /// The largest value the counter of an AUTO_INCREMENT column of this
    /// type reaches. A type this build cannot place is left to the
    /// server.
    pub fn auto_increment_maximum(&self, column: &DraftColumn) -> u64 {
        let Some(column_type) = self.resolved_type(column) else {
            return u64::MAX;
        };
        match column_type.kind {
            ColumnKind::Integer(integer) => {
                let bits = integer.width.bits().saturating_sub(u32::from(integer.signed));
                1u64.checked_shl(bits).map_or(u64::MAX, |limit| limit - 1)
            }
            // MySQL reads TINYINT(1) as a boolean, which keeps no sign, so the declaration says which byte it is.
            ColumnKind::Bool(BoolStorage::Integer) => {
                match column_type.name.to_ascii_lowercase().contains("unsigned") {
                    true => u64::from(u8::MAX),
                    false => 127,
                }
            }
            _ => u64::MAX,
        }
    }

    /// The largest counter of the draft's AUTO_INCREMENT column, `None`
    /// while no column numbers itself and the Next Auto Increment field
    /// has nothing to number.
    pub fn numbered_column_maximum(&self, draft: &TableDraft) -> Option<u64> {
        let column = draft.columns.iter().find(|column| column.auto_increment)?;
        Some(self.auto_increment_maximum(column))
    }

    /// The default as SQL the user could type back in.
    pub fn default_text(&self, column: &DraftColumn) -> String {
        match (self.dialect, self.resolved_type(column)) {
            (Some(dialect), Some(column_type)) => default_text(dialect, &column.default, &column_type),
            _ => match &column.default {
                ColumnDefault::None | ColumnDefault::Unseen => String::new(),
                ColumnDefault::Literal(value) => crate::export::value_to_text(value).unwrap_or_default(),
                ColumnDefault::Expression(expression) => expression.as_sql().to_owned(),
            },
        }
    }

    /// The default the user typed, as the engine's parser reads it. The
    /// text shown for the loaded default gives that default back, so
    /// seeing it again is no edit.
    pub fn parse_default(&self, column: &DraftColumn, text: &str) -> Result<ColumnDefault, DefaultRefusal> {
        if let Some(original) = column.original.as_ref().filter(|original| {
            let loaded = DraftColumn::from_definition((*original).clone());
            self.default_text(&loaded) == text
        }) {
            return Ok(original.info.default.clone());
        }
        let Some(dialect) = self.dialect else {
            return Err(DefaultRefusal::NotConnected);
        };
        let column_type = self
            .resolved_type(column)
            .unwrap_or_else(|| ColumnType::untyped_text(column.column_type.text()));
        parse_default(dialect, text, &column_type).map_err(DefaultRefusal::Syntax)
    }

    /// The type a default's literal is read against: the column's own, or
    /// the one the user typed once it parses.
    fn resolved_type(&self, column: &DraftColumn) -> Option<ColumnType> {
        column.column_type.column_type(self.dialect?, &column.name).ok()
    }
}

/// The Next Auto Increment the user typed. `None` for an empty field,
/// which leaves the value as it is. An exhausted counter sits one past
/// the column's type, and the server's own value is never the user's
/// error.
pub fn parse_next_auto_increment(
    text: &str,
    maximum: u64,
    original: Option<u64>,
) -> Result<Option<u64>, InvalidNextAutoIncrement> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    match text.parse::<u64>() {
        Ok(value) if Some(value) == original || (1..=maximum).contains(&value) => Ok(Some(value)),
        _ => Err(InvalidNextAutoIncrement { maximum }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_next_auto_increment_is_a_whole_number_inside_the_column_range() {
        assert_eq!(parse_next_auto_increment(" 42 ", 127, None), Ok(Some(42)));
        assert_eq!(parse_next_auto_increment("", 127, None), Ok(None));
        assert_eq!(parse_next_auto_increment("127", 127, None), Ok(Some(127)));
        for refused in ["0", "128", "-1", "1.5", "ten", "99999999999999999999999"] {
            assert_eq!(
                parse_next_auto_increment(refused, 127, None),
                Err(InvalidNextAutoIncrement { maximum: 127 }),
                "{refused}"
            );
        }
    }

    #[test]
    fn an_exhausted_counter_the_server_reports_stands_until_edited() {
        assert_eq!(parse_next_auto_increment("128", 127, Some(128)), Ok(Some(128)));
        assert_eq!(
            parse_next_auto_increment("129", 127, Some(128)),
            Err(InvalidNextAutoIncrement { maximum: 127 })
        );
    }

    #[test]
    fn without_a_dialect_nothing_is_offered_but_a_new_table_is_a_draft() {
        let abilities = StructureAbilities::new(None, None, true);
        let column = DraftColumn::new("id", DraftType::Typed("integer".to_owned()));

        assert_eq!(abilities.capabilities(), DdlCapabilities::default());
        assert!(
            abilities.can_add_column(),
            "a new table takes columns before it connects"
        );
        assert!(!abilities.can_add_foreign_key());
        assert_eq!(abilities.table_permission(false), Permission::Allowed);
        assert_eq!(abilities.parse_default(&column, "1"), Err(DefaultRefusal::NotConnected));
        assert_eq!(abilities.type_problem(&column), None);
    }

    #[test]
    fn an_index_the_draft_added_goes_whatever_the_engine_drops() {
        let known = IndexInfo {
            schema: None,
            name: "by_name".to_owned(),
            keys: Vec::new(),
            unique: false,
            primary: false,
            predicate: None,
            definition: None,
            constraint: None,
        };
        let table = TableDefinition {
            table: crate::meta::TableRef::new(None, "people"),
            columns: Vec::new(),
            primary_key: None,
            indexes: vec![known.clone()],
            foreign_keys: Vec::new(),
            inbound_foreign_keys: Vec::new(),
            source: None,
            options: None,
            partitioning: None,
            unseen: Vec::new(),
        };
        let abilities = StructureAbilities::new(None, Some(&table), false);
        let added = IndexInfo {
            name: "by_note".to_owned(),
            ..known.clone()
        };

        assert_eq!(abilities.remove_index(&added), Permission::Allowed);
        assert_eq!(
            abilities.remove_index(&known),
            Permission::Refused(RefusalReason::EngineUnsupported)
        );
    }

    #[test]
    fn an_existing_table_not_read_refuses_table_wide_changes() {
        let abilities = StructureAbilities::new(None, None, false);

        assert!(!abilities.can_add_column());
        assert_eq!(
            abilities.table_permission(true),
            Permission::Allowed,
            "the engine's own word decides once it is given"
        );
        assert_eq!(
            abilities.table_permission(false),
            Permission::Refused(RefusalReason::EngineUnsupported)
        );
    }
}
