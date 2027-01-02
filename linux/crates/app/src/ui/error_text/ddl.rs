//! DDL refusals and problems in the user's words, for the Structure tab
//! and for a save refused before it starts.

use tablepro_core::ddl::{BuildDdlError, CatalogOption, DdlOperation, DraftProblem, RefusalReason, UnseenPart};

use super::syntax::{expression_syntax_message, literal_message, type_syntax_message};
use tablepro_core::ddl::SaveBlocker;

/// What the login may not read of a table, for the bar over its structure.
pub fn unseen_text(parts: &[UnseenPart]) -> String {
    let parts: Vec<String> = parts
        .iter()
        .map(|part| match part {
            UnseenPart::ColumnDefault(name) => crate::i18n::gettext_f("the default of {column}", &[("column", name)]),
            UnseenPart::ComputedColumn(name) => crate::i18n::gettext_f("what {column} computes", &[("column", name)]),
            UnseenPart::IndexFilter(name) => crate::i18n::gettext_f("the filter of index {index}", &[("index", name)]),
            UnseenPart::ForeignKey(name) => {
                crate::i18n::gettext_f("the table foreign key {key} points to", &[("key", name)])
            }
        })
        .collect();
    crate::i18n::gettext_f("This login can’t read {parts}.", &[("parts", &parts.join(", "))])
}

/// Why a control is off, for its tooltip.
pub fn refusal_text(reason: &RefusalReason) -> String {
    match reason {
        RefusalReason::EngineUnsupported => crate::i18n::gettext("This database can’t make this change."),
        RefusalReason::KeyColumn => crate::i18n::gettext(
            "This column is part of the table’s sorting or partition key, which only rebuilding the table can change.",
        ),
        RefusalReason::GeneratedColumn => crate::i18n::gettext("The database computes this column."),
        RefusalReason::IdentityColumn => {
            crate::i18n::gettext("The database numbers this column, so it has no default.")
        }
        RefusalReason::NotAnInteger => crate::i18n::gettext("Only an integer column can number itself."),
        RefusalReason::AlwaysNumbered => crate::i18n::gettext(
            "The database numbers this column while it is the table’s integer primary key. Change its type or the primary key to stop it.",
        ),
        RefusalReason::UnmodeledAttribute(attribute) => crate::i18n::gettext_f(
            "This column has an attribute TablePro can’t restate: {attribute}",
            &[("attribute", attribute)],
        ),
        RefusalReason::ColumnInUse(users) => {
            crate::i18n::gettext_f("Still used by {users}.", &[("users", &users.join(", "))])
        }
        RefusalReason::ReferencedByForeignKeys(keys) => crate::i18n::gettext_f(
            "Foreign keys on other tables depend on it: {keys}",
            &[("keys", &keys.join(", "))],
        ),
        RefusalReason::UnreadableDefinition => {
            crate::i18n::gettext("The database didn’t report this column’s full definition.")
        }
        RefusalReason::UnseenDefault => {
            crate::i18n::gettext("This login may not read the column’s default, which the change would drop.")
        }
        RefusalReason::ConflictingAttribute(attribute) => crate::i18n::gettext_f(
            "This column’s {attribute} doesn’t allow this change.",
            &[("attribute", attribute)],
        ),
        RefusalReason::NamesRenamedColumn(column) => crate::i18n::gettext_f(
            "Its definition names column {column}, which this save renames. Save the rename on its own first.",
            &[("column", column)],
        ),
        RefusalReason::InsertedByPosition(triggers) => crate::i18n::ngettext_f(
            "Trigger {triggers} inserts into this table without naming its columns, so adding or removing a column would break it.",
            "Triggers {triggers} insert into this table without naming its columns, so adding or removing a column would break them.",
            triggers.len(),
            &[("triggers", &triggers.join(", "))],
        ),
        RefusalReason::ColumnsConverted => {
            crate::i18n::gettext("Save column and primary key changes before converting existing columns.")
        }
    }
}

/// The first thing to fix before Save.
fn draft_problem_text(problem: &DraftProblem) -> String {
    match problem {
        DraftProblem::EmptyTableName => crate::i18n::gettext("Table name is required."),
        DraftProblem::NoColumns => crate::i18n::gettext("At least one column is required."),
        DraftProblem::NoPrimaryKey => crate::i18n::gettext("A primary key is required."),
        DraftProblem::EmptyColumnName => crate::i18n::gettext("Every column needs a name."),
        DraftProblem::DuplicateColumnName(name) => {
            crate::i18n::gettext_f("Duplicate column name: {name}", &[("name", name)])
        }
        DraftProblem::EmptyColumnType(name) => crate::i18n::gettext_f("Column {name} needs a type.", &[("name", name)]),
        DraftProblem::NullablePrimaryKey(name) => {
            crate::i18n::gettext_f("Primary key columns must be NOT NULL: {name}", &[("name", name)])
        }
        DraftProblem::ColumnInUse { column, used_by } => crate::i18n::gettext_f(
            "Column {column} is removed but {users} still use it. Remove them first.",
            &[("column", column), ("users", &used_by.join(", "))],
        ),
        DraftProblem::EmptyIndexName => crate::i18n::gettext("Index name is required."),
        DraftProblem::IndexWithoutKeys(name) => {
            crate::i18n::gettext_f("Index {name} has no columns.", &[("name", name)])
        }
        DraftProblem::EmptyForeignKeyName => crate::i18n::gettext("Foreign key name is required."),
        DraftProblem::NameTooLong(name) => crate::i18n::gettext_f(
            "The name {name} is longer than this database allows.",
            &[("name", name)],
        ),
        DraftProblem::ForeignKeyColumnMismatch(name) => crate::i18n::gettext_f(
            "Foreign key {name} needs as many referenced columns as source columns.",
            &[("name", name)],
        ),
    }
}

/// Why Save, from the tab or from a close prompt, refused.
pub fn save_blocker_text(blocker: &SaveBlocker) -> String {
    match blocker {
        SaveBlocker::Draft(problem) => draft_problem_text(problem),
        SaveBlocker::UnparsedDefault(_) | SaveBlocker::InvalidAutoIncrement => {
            crate::i18n::gettext("Fix the highlighted fields first.")
        }
    }
}

/// Why the change could not be written as SQL.
pub fn build_error_text(error: &BuildDdlError) -> String {
    match error {
        BuildDdlError::Draft(problem) => draft_problem_text(problem),
        BuildDdlError::Refused { column, reason, .. } => crate::i18n::gettext_f(
            "Column {column} can’t be changed this way. {reason}",
            &[("column", column), ("reason", &refusal_text(reason))],
        ),
        BuildDdlError::Unsupported(DdlOperation::AddRequiredColumnWithoutDefault) => crate::i18n::gettext(
            "A NOT NULL column needs a default here, since the rows already in the table need a value.",
        ),
        BuildDdlError::Unsupported(DdlOperation::ColumnDefault) => {
            crate::i18n::gettext("This database has no column defaults.")
        }
        BuildDdlError::Unsupported(DdlOperation::RequiredColumn) => {
            crate::i18n::gettext("This database can make only primary key columns NOT NULL.")
        }
        BuildDdlError::Unsupported(DdlOperation::AlterTableOptions) => crate::i18n::gettext(
            "This database can’t change this table’s character set, collation or next auto increment value.",
        ),
        BuildDdlError::Unsupported(DdlOperation::AlterColumnCollation) => {
            crate::i18n::gettext("This database can’t change a column’s character set or collation.")
        }
        BuildDdlError::Unsupported(_) => crate::i18n::gettext("This database can’t make this change."),
        BuildDdlError::InvalidType { column, error } => crate::i18n::gettext_f(
            "The type of column {column} can’t be used. {reason}",
            &[("column", column), ("reason", &type_syntax_message(error))],
        ),
        BuildDdlError::InvalidIndexExpression { index, error } => crate::i18n::gettext_f(
            "An expression of index {index} can’t be used. {reason}",
            &[("index", index), ("reason", &expression_syntax_message(error))],
        ),
        BuildDdlError::Literal { column, error } => crate::i18n::gettext_f(
            "The default of column {column} can’t be written as SQL. {reason}",
            &[("column", column), ("reason", &literal_message(error))],
        ),
        BuildDdlError::MissingCatalogDeclaration(column) => crate::i18n::gettext_f(
            "The database didn’t report the type of column {column}.",
            &[("column", column)],
        ),
        BuildDdlError::ReferentialAction(action) => crate::i18n::gettext_f(
            "This database doesn’t take {action} on a foreign key.",
            &[("action", action.as_sql())],
        ),
        BuildDdlError::NoTableSource => crate::i18n::gettext("The database gave no CREATE statement for this table."),
        BuildDdlError::UnreplayableDependent(name) => crate::i18n::gettext_f(
            "The table can’t be rebuilt: the stored statement of {name}, which uses it, can’t be run again.",
            &[("name", name)],
        ),
        BuildDdlError::NotAsReviewed => crate::i18n::gettext(
            "The changes were edited or the connection changed during the review, so nothing was saved. Save again to review them.",
        ),
        BuildDdlError::InvalidOption { option, value } => invalid_option_text(*option, value),
        BuildDdlError::InvalidMaintenanceOption { key, value, .. } => crate::i18n::gettext_f(
            "This operation takes no {key} of “{value}”.",
            &[("key", key), ("value", value)],
        ),
    }
}

/// A schema or database option the statement cannot carry. An empty
/// value is one left out, or one the engine has no place for.
fn invalid_option_text(option: CatalogOption, value: &str) -> String {
    let blank = value.trim().is_empty();
    match option {
        CatalogOption::Name if blank => crate::i18n::gettext("Enter a name."),
        CatalogOption::Name => crate::i18n::gettext_f(
            "“{name}” is longer than this server keeps a name, or holds a character it refuses.",
            &[("name", value)],
        ),
        CatalogOption::Collection if blank => crate::i18n::gettext("Enter the name of the first collection."),
        _ if blank => crate::i18n::gettext_f(
            "This database takes no {option} for a new database.",
            &[("option", &option_name(option))],
        ),
        _ => crate::i18n::gettext_f(
            "“{value}” is not a {option} this database takes.",
            &[("value", value), ("option", &option_name(option))],
        ),
    }
}

fn option_name(option: CatalogOption) -> String {
    match option {
        CatalogOption::Name => crate::i18n::pgettext("database option", "name"),
        CatalogOption::Owner => crate::i18n::pgettext("database option", "owner"),
        CatalogOption::Template => crate::i18n::pgettext("database option", "template"),
        CatalogOption::Encoding => crate::i18n::pgettext("database option", "encoding"),
        CatalogOption::Locale => crate::i18n::pgettext("database option", "locale"),
        CatalogOption::CharacterSet => crate::i18n::pgettext("database option", "character set"),
        CatalogOption::Collation => crate::i18n::pgettext("database option", "collation"),
        CatalogOption::Cluster => crate::i18n::pgettext("database option", "cluster"),
        CatalogOption::DataCenter => crate::i18n::pgettext("database option", "data center"),
        CatalogOption::ReplicationFactor => crate::i18n::pgettext("database option", "replication factor"),
        CatalogOption::Collection => crate::i18n::pgettext("database option", "collection"),
    }
}
