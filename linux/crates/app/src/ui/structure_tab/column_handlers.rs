use gtk4::gio::prelude::*;
use tablepro_core::ddl::{DraftColumn, DraftType};

use super::column_table::select_column;
use super::draft_column_object::{DraftColumnObject, UnparsedDefault};
use super::{ColumnField, ColumnsInput, StructureEffects, StructureModel, items};

impl StructureModel {
    pub(super) fn on_columns(&mut self, input: ColumnsInput, fx: &mut StructureEffects) {
        match input {
            ColumnsInput::ColumnEdited { column, field } => self.edit_column(&column, field, fx),
            ColumnsInput::AddColumn => {
                let column_type = self
                    .context
                    .borrow()
                    .ddl()
                    .map_or("text", |ddl| ddl.default_column_type())
                    .to_owned();
                let column = DraftColumn::new(self.placeholder_column_name(), DraftType::Typed(column_type));
                self.columns.append(&DraftColumnObject::new(column));
                select_column(&self.widgets.column_view, self.columns.n_items().saturating_sub(1));
                self.recompute_dirty_state(fx);
            }
            ColumnsInput::RemoveColumn(column) => {
                if let Some(position) = self.columns.find(&column) {
                    self.columns.remove(position);
                    self.recompute_dirty_state(fx);
                }
            }
        }
    }

    fn edit_column(&mut self, column: &DraftColumnObject, field: ColumnField, fx: &mut StructureEffects) {
        // A control of a column the draft no longer holds.
        if self.columns.find(column).is_none() {
            return;
        }
        match field {
            ColumnField::Name(name) => column.update(|draft| draft.name = name),
            ColumnField::Type(text) => column.update(|draft| {
                // Retyping the declaration keeps the catalogue's type,
                // which is never parsed again.
                draft.column_type = match draft.original.as_ref() {
                    Some(original) if DraftType::Catalog(original.info.column_type.clone()).text() == text => {
                        DraftType::Catalog(original.info.column_type.clone())
                    }
                    _ => DraftType::Typed(text),
                };
            }),
            ColumnField::Nullable(nullable) => column.update(|draft| draft.nullable = nullable),
            ColumnField::PrimaryKey(primary_key) => self.edit_key(column, primary_key),
            ColumnField::AutoIncrement(auto_increment) => column.update(|draft| draft.auto_increment = auto_increment),
            ColumnField::Default(text) => {
                let parsed = self.context.borrow().parse_default(&column.column(), &text);
                match parsed {
                    Ok(default) => {
                        column.set_unparsed_default(None);
                        column.update(|draft| draft.default = default);
                    }
                    // No edit of the column, but the tracker has to learn
                    // of it, or a close prompt would save without it.
                    Err(error) => column.set_unparsed_default(Some(UnparsedDefault { text, error })),
                }
            }
            ColumnField::Comment(comment) => column.update(|draft| draft.comment = comment),
            ColumnField::CharacterSet {
                character_set,
                collation,
            } => column.update(|draft| {
                draft.character_set = character_set;
                draft.collation = collation;
            }),
            ColumnField::Collation(collation) => column.update(|draft| draft.collation = collation),
        }
        self.recompute_dirty_state(fx);
    }

    /// Nullable and Auto Increment follow the key as the engine has them:
    /// a key column takes no NULL, and most engines number only a key
    /// column.
    fn edit_key(&self, column: &DraftColumnObject, key: bool) {
        let draft = column.column();
        let (holds_not_null, nullable_follows_key, numbering_follows_key) = {
            let context = self.context.borrow();
            let capabilities = context.capabilities();
            let holds_not_null = context.column_permissions(&draft).alter_nullability.is_allowed();
            (
                holds_not_null,
                // Where only a key column refuses NULL, as in CQL, the
                // field the user cannot touch follows the key.
                !holds_not_null && !capabilities.required_columns && draft.original.is_none(),
                !capabilities.auto_increment_outside_primary_key,
            )
        };
        column.set_key(key, holds_not_null);
        column.update(|draft| {
            if nullable_follows_key {
                draft.nullable = !key;
            }
            if !key && numbering_follows_key {
                draft.auto_increment = false;
            }
        });
    }

    /// `column_N` with the first N that no column of the draft is named.
    fn placeholder_column_name(&self) -> String {
        let names: Vec<String> = items::<DraftColumnObject>(&self.columns)
            .iter()
            .map(DraftColumnObject::name)
            .collect();
        (1_usize..)
            .map(|n| format!("column_{n}"))
            .find(|candidate| !names.iter().any(|name| name.eq_ignore_ascii_case(candidate)))
            .unwrap_or_default()
    }
}
