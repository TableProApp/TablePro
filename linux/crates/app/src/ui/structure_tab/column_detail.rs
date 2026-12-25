//! The pane under the table of the Structure tab's Columns page: the
//! selected column's character set, collation, numbering and comment.

use std::cell::RefCell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::subclass::prelude::ObjectSubclassIsExt;
use libadwaita as adw;
use libadwaita::prelude::*;
use tablepro_core::ddl::{ColumnCapabilities, DraftColumn, Permission, StructureAbilities};
use tablepro_core::dialect::SqlDialect;

use super::character_set_choices::{
    ChoiceRow, character_set_choices, collation_choices, default_collation, follow_catalog, takes_character_set,
};
use super::context::StructureContext;
use super::draft_column_object::DraftColumnObject;
use super::{ColumnField, ColumnsInput, StructureTab, StructureTabSender};
use crate::ui::error_text::refusal_text;
use crate::ui::handler_guard::HandlerGuard;

/// Sends a row's edits as edits of its column, while the column lives.
#[derive(Clone)]
struct ColumnEdits {
    column: glib::WeakRef<DraftColumnObject>,
    sender: StructureTabSender,
}

impl ColumnEdits {
    fn send(&self, field: ColumnField) {
        if let Some(column) = self.column.upgrade() {
            self.sender.input(ColumnsInput::ColumnEdited { column, field });
        }
    }
}

/// Turn a control off with the reason, in its tooltip and for screen
/// readers, when the engine refuses the change it makes.
pub(super) fn gate(widget: &impl IsA<gtk::Widget>, permission: &Permission) {
    if let Permission::Refused(reason) = permission {
        let text = refusal_text(reason);
        widget.set_sensitive(false);
        widget.set_tooltip_text(Some(&text));
        widget
            .upcast_ref::<gtk::Widget>()
            .update_property(&[gtk::accessible::Property::Description(&text)]);
    }
}

/// Mark a field whose text the engine's parser refused, or clear it.
pub(super) fn mark_invalid(row: &adw::EntryRow, error: Option<&str>) {
    match error {
        Some(message) => {
            row.add_css_class("error");
            row.set_tooltip_text(Some(message));
        }
        None => {
            row.remove_css_class("error");
            row.set_tooltip_text(None);
        }
    }
    crate::ui::a11y::show_invalid(row, error);
}

/// Why the engine's parser does not take the column's type as one type.
pub(super) fn type_error(dialect: Option<&dyn SqlDialect>, column: &DraftColumn) -> Option<String> {
    StructureAbilities::new(dialect, None, false)
        .type_problem(column)
        .map(|error| crate::ui::error_text::type_syntax_message(&error))
}

/// The fields of the selected column that the table has no room for,
/// under the column's name.
pub(super) struct ColumnDetail {
    pane: glib::WeakRef<gtk::ScrolledWindow>,
    title: glib::WeakRef<gtk::Label>,
    list: glib::WeakRef<gtk::ListBox>,
    context: Rc<RefCell<StructureContext>>,
    sender: StructureTabSender,
    /// The handlers on the column shown, dropped as another takes its
    /// place.
    following: RefCell<Vec<HandlerGuard>>,
}

impl ColumnDetail {
    /// Show the column `selection` has, now and each time it changes.
    pub(super) fn follow(
        selection: &gtk::SingleSelection,
        tab: &StructureTab,
        context: &Rc<RefCell<StructureContext>>,
        sender: &StructureTabSender,
    ) {
        let imp = tab.imp();
        let detail = Rc::new(Self {
            pane: imp.column_detail.downgrade(),
            title: imp.column_detail_title.downgrade(),
            list: imp.column_detail_list.downgrade(),
            context: context.clone(),
            sender: sender.clone(),
            following: RefCell::default(),
        });
        let selected = |selection: &gtk::SingleSelection| selection.selected_item().and_downcast::<DraftColumnObject>();
        detail.show(selected(selection).as_ref());
        selection.connect_selected_item_notify(move |selection| detail.show(selected(selection).as_ref()));
    }

    fn show(self: &Rc<Self>, column: Option<&DraftColumnObject>) {
        let (Some(pane), Some(title), Some(list)) = (self.pane.upgrade(), self.title.upgrade(), self.list.upgrade())
        else {
            return;
        };
        pane.set_visible(column.is_some());
        list.remove_all();
        let Some(column) = column else {
            self.following.take();
            return;
        };
        title.set_label(&column.name());
        let detail = Rc::downgrade(self);
        let mut following = vec![
            HandlerGuard::new(
                column,
                column.connect_name_notify(move |column| title.set_label(&column.name())),
            ),
            HandlerGuard::new(
                column,
                column.connect_restored(move |column| {
                    if let Some(detail) = detail.upgrade() {
                        detail.show(Some(column));
                    }
                }),
            ),
        ];
        let rows = detail_rows(column, &self.context.borrow(), &self.sender, &mut following);
        for row in rows {
            list.append(&row);
        }
        self.following.replace(following);
    }
}

/// Each control takes its value from the column before its handler is
/// connected, so building a row sends no edit.
fn detail_rows(
    column: &DraftColumnObject,
    context: &StructureContext,
    sender: &StructureTabSender,
    following: &mut Vec<HandlerGuard>,
) -> Vec<gtk::Widget> {
    let draft = column.column();
    let permissions = context.column_permissions(&draft);
    let edits = ColumnEdits {
        column: column.downgrade(),
        sender: sender.clone(),
    };
    let mut rows: Vec<gtk::Widget> = Vec::new();
    if context.capabilities().column_collations {
        let (character_set_row, collation_row) =
            character_set_rows(&draft, context, &permissions.alter_collation, &edits);
        following.push(show_while_text(
            column,
            context,
            [character_set_row.clone(), collation_row.clone()],
        ));
        rows.push(character_set_row.upcast());
        rows.push(collation_row.upcast());
    }
    rows.push(auto_increment_row(column, context, &permissions, following, edits.clone()).upcast());
    rows.push(comment_row(&draft, &permissions.alter_comment, edits).upcast());
    rows
}

/// The Character Set and Collation of a column that holds text, from
/// the server's lists. A character set picked takes its default
/// collation, and the Collation row then lists only that set's.
fn character_set_rows(
    draft: &DraftColumn,
    context: &StructureContext,
    permission: &Permission,
    edits: &ColumnEdits,
) -> (adw::ComboRow, adw::ComboRow) {
    let catalog = context.character_set_catalog();
    let character_set_row = adw::ComboRow::builder()
        .title(crate::i18n::gettext("Character set"))
        .build();
    character_set_row.set_widget_name("col-charset");
    let collation_row = adw::ComboRow::builder()
        .title(crate::i18n::gettext("Collation"))
        .build();
    collation_row.set_widget_name("col-collation");

    let edits_for_collation = edits.clone();
    let collation = ChoiceRow::new(&collation_row, move |picked| {
        edits_for_collation.send(ColumnField::Collation(picked));
    });
    collation.show(
        &collation_choices(&catalog, draft.character_set.as_deref(), draft.collation.as_deref()),
        draft.collation.as_deref(),
    );
    // A column the server gave a character set has one of its own; only
    // one that has none yet can keep following the table's.
    let table_default = draft
        .original
        .as_ref()
        .is_none_or(|original| original.attributes.character_set.is_none());
    let (edits_for_set, catalog_for_set) = (edits.clone(), catalog.clone());
    let character_set = ChoiceRow::new(&character_set_row, move |picked| {
        let default = picked
            .as_deref()
            .and_then(|name| default_collation(&catalog_for_set, name));
        collation.show(
            &collation_choices(&catalog_for_set, picked.as_deref(), default.as_deref()),
            default.as_deref(),
        );
        edits_for_set.send(ColumnField::CharacterSet {
            character_set: picked,
            collation: default,
        });
    });
    character_set.show(
        &character_set_choices(&catalog, draft.character_set.as_deref(), table_default),
        draft.character_set.as_deref(),
    );
    for row in [&character_set_row, &collation_row] {
        follow_catalog(row, &context.character_sets);
        gate(row, permission);
    }
    (character_set_row, collation_row)
}

/// `rows` show while the column's type holds text, and follow the type
/// as it is typed.
fn show_while_text(column: &DraftColumnObject, context: &StructureContext, rows: [adw::ComboRow; 2]) -> HandlerGuard {
    let dialect = context.dialect.clone();
    let show = move |column: &DraftColumnObject| {
        let holds_text = takes_character_set(dialect.as_deref(), &column.column());
        for row in &rows {
            row.set_visible(holds_text);
        }
    };
    show(column);
    HandlerGuard::new(column, column.connect_type_text_notify(show))
}

/// Numbering goes off as the column leaves the key, on an engine that
/// numbers only a key column.
fn auto_increment_row(
    column: &DraftColumnObject,
    context: &StructureContext,
    permissions: &ColumnCapabilities,
    following: &mut Vec<HandlerGuard>,
    edits: ColumnEdits,
) -> adw::SwitchRow {
    let row = adw::SwitchRow::builder()
        .title(crate::i18n::gettext("Auto Increment"))
        .active(column.auto_increment())
        .build();
    row.set_widget_name("col-auto");
    let follows_key = !context.capabilities().auto_increment_outside_primary_key;
    match &permissions.alter_auto_increment {
        Permission::Allowed if follows_key => {
            row.set_sensitive(column.primary_key());
            let row = row.clone();
            following.push(HandlerGuard::new(
                column,
                column.connect_primary_key_notify(move |column| row.set_sensitive(column.primary_key())),
            ));
        }
        Permission::Allowed => {}
        refused => gate(&row, refused),
    }
    let switch = row.clone();
    following.push(HandlerGuard::new(
        column,
        column.connect_auto_increment_notify(move |column| switch.set_active(column.auto_increment())),
    ));
    row.connect_active_notify(move |switch| edits.send(ColumnField::AutoIncrement(switch.is_active())));
    row
}

/// Empty means the column carries no description; clearing one the
/// server had drops it.
fn comment_row(draft: &DraftColumn, permission: &Permission, edits: ColumnEdits) -> adw::EntryRow {
    let comment_row = adw::EntryRow::builder().title(crate::i18n::gettext("Comment")).build();
    comment_row.set_text(draft.comment.as_deref().unwrap_or(""));
    comment_row.set_widget_name("col-comment");
    gate(&comment_row, permission);
    comment_row.connect_changed(move |entry| {
        let text = entry.text().to_string();
        let value = if text.is_empty() { None } else { Some(text) };
        edits.send(ColumnField::Comment(value));
    });
    comment_row
}
