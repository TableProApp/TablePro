//! The table of the Structure tab's Columns page: a line for each
//! column with the fields worth comparing, each edited in its cell. The
//! pane under it has the rest of the selected column.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{gio, glib};
use tablepro_core::ddl::{ColumnCapabilities, Permission};

use super::column_detail::type_error;
use super::context::StructureContext;
use super::draft_column_object::DraftColumnObject;
use super::{ColumnField, ColumnsInput, StructureTabSender};
use crate::i18n::gettext;
use crate::ui::a11y::{describe_icon_button, show_invalid};
use crate::ui::error_text::refusal_text;
use crate::ui::handler_guard::HandlerGuard;
use crate::ui::icons;

/// Show `columns` in `view`, and give back the selection, whose item is
/// the column the pane shows.
pub(super) fn build(
    view: &gtk::ColumnView,
    columns: &gio::ListStore,
    context: &Rc<RefCell<StructureContext>>,
    sender: &StructureTabSender,
) -> gtk::SingleSelection {
    let selection = gtk::SingleSelection::new(Some(columns.clone()));
    let cells = CellInit {
        context: context.clone(),
        sender: sender.clone(),
        selection: selection.downgrade(),
    };
    for (title, factory, takes_room) in [
        (Some(gettext("Name")), factory::<NameCell>(&cells), true),
        (Some(gettext("Type")), factory::<TypeCell>(&cells), true),
        (Some(gettext("Nullable")), factory::<NullableCell>(&cells), false),
        (Some(gettext("Default")), factory::<DefaultCell>(&cells), true),
        (Some(gettext("Primary Key")), factory::<KeyCell>(&cells), false),
        (None, factory::<RemoveCell>(&cells), false),
    ] {
        let column = gtk::ColumnViewColumn::new(title.as_deref(), Some(factory));
        column.set_expand(takes_room);
        column.set_resizable(takes_room);
        view.append_column(&column);
    }
    view.set_row_factory(Some(&row_names()));
    view.set_model(Some(&selection));
    selection
}

/// Select the column at `position` and bring its line into view.
pub(super) fn select_column(view: &gtk::ColumnView, position: u32) {
    if let Some(selection) = view.model().and_downcast::<gtk::SingleSelection>() {
        selection.set_selected(position);
        view.scroll_to(position, None, gtk::ListScrollFlags::NONE, None);
    }
}

/// A screen reader names a line after its column, since each cell says
/// only which field it is.
fn row_names() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, object| {
        let Some(row) = object.downcast_ref::<gtk::ColumnViewRow>() else {
            return;
        };
        let named: RefCell<Option<glib::Binding>> = RefCell::default();
        row.connect_item_notify(move |row| {
            let binding = row.item().and_downcast::<DraftColumnObject>().map(|column| {
                column
                    .bind_property("name", row, "accessible-label")
                    .sync_create()
                    .build()
            });
            if let Some(before) = named.replace(binding) {
                before.unbind();
            }
        });
    });
    factory
}

/// What every cell of the table is built with.
#[derive(Clone)]
struct CellInit {
    context: Rc<RefCell<StructureContext>>,
    sender: StructureTabSender,
    selection: glib::WeakRef<gtk::SingleSelection>,
}

/// The column a cell shows now. GTK gives a cell another one as the
/// table scrolls, so a control asks for it at each edit.
#[derive(Clone)]
struct CellColumn {
    cell: glib::WeakRef<gtk::ColumnViewCell>,
    sender: StructureTabSender,
    /// Set while the cell writes the column into its controls, which is
    /// no edit.
    filling: Rc<Cell<bool>>,
}

impl CellColumn {
    fn column(&self) -> Option<DraftColumnObject> {
        self.cell.upgrade()?.item().and_downcast()
    }

    fn send(&self, field: ColumnField) {
        if self.filling.get() {
            return;
        }
        if let Some(column) = self.column() {
            self.sender.input(ColumnsInput::ColumnEdited { column, field });
        }
    }

    fn fill(&self, write: impl FnOnce()) {
        self.filling.set(true);
        write();
        self.filling.set(false);
    }
}

/// The controls of one field, which show a column and send its edits.
trait FieldCell: Clone + 'static {
    /// The properties of the column that change what the cell shows while
    /// it shows it.
    const FOLLOWS: &'static [&'static str] = &[];

    fn new(column: &CellColumn) -> Self;

    fn widget(&self) -> gtk::Widget;

    /// Write the column's value into the controls.
    fn show(&self, column: &DraftColumnObject, context: &StructureContext);

    /// A followed property changed. Text the user is typing stays as it
    /// is, since a default reads back in the engine's spelling.
    fn refresh(&self, column: &DraftColumnObject, context: &StructureContext) {
        self.show(column, context);
    }
}

fn factory<F: FieldCell>(init: &CellInit) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    let init = init.clone();
    factory.connect_setup(move |_, object| {
        let Some(cell) = object.downcast_ref::<gtk::ColumnViewCell>() else {
            return;
        };
        let shown = CellColumn {
            cell: cell.downgrade(),
            sender: init.sender.clone(),
            filling: Rc::default(),
        };
        let field = F::new(&shown);
        let widget = field.widget();
        // The control takes the focus, or Tab would stop at the cell and
        // again at the control in it.
        cell.set_focusable(false);
        widget.add_controller(select_with_focus(cell, &init.selection));
        cell.set_child(Some(&widget));
        let context = init.context.clone();
        // The handlers on the column the cell shows, dropped with it.
        let following: RefCell<Vec<HandlerGuard>> = RefCell::default();
        cell.connect_item_notify(move |cell| {
            let column = cell.item().and_downcast::<DraftColumnObject>();
            let handlers = column
                .as_ref()
                .map(|column| follow(column, &shown, &field, &context))
                .unwrap_or_default();
            following.replace(handlers);
            if let Some(column) = &column {
                shown.fill(|| field.show(column, &context.borrow()));
            }
        });
    });
    factory
}

fn follow<F: FieldCell>(
    column: &DraftColumnObject,
    shown: &CellColumn,
    field: &F,
    context: &Rc<RefCell<StructureContext>>,
) -> Vec<HandlerGuard> {
    let restored = {
        let (shown, field, context) = (shown.clone(), field.clone(), context.clone());
        column.connect_restored(move |column| shown.fill(|| field.show(column, &context.borrow())))
    };
    let mut handlers = vec![HandlerGuard::new(column, restored)];
    for property in F::FOLLOWS {
        let (shown, field, context) = (shown.clone(), field.clone(), context.clone());
        let changed = column.connect_notify_local(Some(*property), move |column, _| {
            shown.fill(|| field.refresh(column, &context.borrow()));
        });
        handlers.push(HandlerGuard::new(column, changed));
    }
    handlers
}

/// A press on an entry never reaches the line under it, so the line is
/// selected as the focus enters any of its cells.
fn select_with_focus(
    cell: &gtk::ColumnViewCell,
    selection: &glib::WeakRef<gtk::SingleSelection>,
) -> gtk::EventControllerFocus {
    let focus = gtk::EventControllerFocus::new();
    let (cell, selection) = (cell.downgrade(), selection.clone());
    focus.connect_enter(move |_| {
        if let (Some(cell), Some(selection)) = (cell.upgrade(), selection.upgrade())
            && cell.item().is_some()
        {
            selection.set_selected(cell.position());
        }
    });
    focus
}

fn refusal(permission: &Permission) -> Option<String> {
    permission.refusal().map(refusal_text)
}

fn permissions(column: &DraftColumnObject, context: &StructureContext) -> ColumnCapabilities {
    context.column_permissions(&column.column())
}

/// A field that names itself to a screen reader, since its title is the
/// table's header.
fn entry(name: &str, label: &str) -> gtk::Entry {
    let entry = gtk::Entry::builder()
        .has_frame(false)
        .width_chars(12)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    entry.set_widget_name(name);
    entry.set_icon_activatable(gtk::EntryIconPosition::Secondary, false);
    entry.update_property(&[gtk::accessible::Property::Label(label)]);
    entry
}

fn check(name: &str, label: &str) -> gtk::CheckButton {
    let check = gtk::CheckButton::builder()
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .build();
    check.set_widget_name(name);
    check.update_property(&[gtk::accessible::Property::Label(label)]);
    check
}

/// Turn a control off with the reason, in its tooltip and for screen
/// readers, or back on: the cell may have shown a column that refused
/// the change.
fn offer(widget: &impl IsA<gtk::Widget>, refused: Option<&str>) {
    let widget = widget.upcast_ref::<gtk::Widget>();
    widget.set_sensitive(refused.is_none());
    widget.set_tooltip_text(refused);
    match refused {
        Some(reason) => widget.update_property(&[gtk::accessible::Property::Description(reason)]),
        None => widget.reset_property(gtk::AccessibleProperty::Description),
    }
}

/// `problem` is why the engine's parser refused the text. A field that
/// takes no edit says that instead.
fn offer_text(entry: &gtk::Entry, refused: Option<&str>, problem: Option<&str>) {
    let problem = problem.filter(|_| refused.is_none());
    show_invalid(entry, problem);
    offer(entry, refused);
    match problem {
        Some(problem) => {
            entry.add_css_class("error");
            entry.set_tooltip_text(Some(problem));
            entry.update_property(&[gtk::accessible::Property::Description(problem)]);
        }
        None => {
            entry.remove_css_class("error");
            if refused.is_none() {
                show_whole_text(entry);
            }
        }
    }
    entry.set_icon_from_icon_name(
        gtk::EntryIconPosition::Secondary,
        problem.map(|_| icons::DIALOG_WARNING),
    );
}

/// A cell can be narrower than its text, which its tooltip has whole.
fn show_whole_text(entry: &gtk::Entry) {
    let text = entry.text();
    entry.set_tooltip_text((!text.is_empty()).then_some(text.as_str()));
}

/// The entry's text, set only when it differs so the cursor stays put.
fn write(entry: &gtk::Entry, text: &str) {
    if entry.text() != text {
        entry.set_text(text);
    }
}

#[derive(Clone)]
struct NameCell(gtk::Entry);

impl FieldCell for NameCell {
    fn new(column: &CellColumn) -> Self {
        let entry = entry("col-name", &gettext("Name"));
        let column = column.clone();
        entry.connect_changed(move |entry| column.send(ColumnField::Name(entry.text().to_string())));
        Self(entry)
    }

    fn widget(&self) -> gtk::Widget {
        self.0.clone().upcast()
    }

    fn show(&self, column: &DraftColumnObject, context: &StructureContext) {
        write(&self.0, &column.name());
        offer(&self.0, refusal(&permissions(column, context).rename).as_deref());
    }
}

/// Free text, so `decimal(10,2)` or an enum type need no list; the menu
/// only suggests.
#[derive(Clone)]
struct TypeCell {
    row: gtk::Box,
    entry: gtk::Entry,
    suggestions: gtk::MenuButton,
    /// What the menu lists now. A menu is slow to build, and every
    /// column of a table offers the same one.
    listed: Rc<Cell<&'static [&'static str]>>,
}

impl FieldCell for TypeCell {
    const FOLLOWS: &'static [&'static str] = &["type-text"];

    fn new(column: &CellColumn) -> Self {
        let entry = entry("col-type", &gettext("Type"));
        let column = column.clone();
        entry.connect_changed(move |entry| column.send(ColumnField::Type(entry.text().to_string())));
        let suggestions = suggestions_button(&entry);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        row.append(&entry);
        row.append(&suggestions);
        Self {
            row,
            entry,
            suggestions,
            listed: Rc::default(),
        }
    }

    fn widget(&self) -> gtk::Widget {
        self.row.clone().upcast()
    }

    fn show(&self, column: &DraftColumnObject, context: &StructureContext) {
        write(&self.entry, &column.type_text());
        let types = context.type_suggestions();
        if self.listed.replace(types) != types {
            self.suggestions.set_menu_model(Some(&suggestions_menu(types)));
        }
        self.refresh(column, context);
    }

    fn refresh(&self, column: &DraftColumnObject, context: &StructureContext) {
        let refused = refusal(&permissions(column, context).alter_type);
        let problem = type_error(context.dialect.as_deref(), &column.column());
        offer_text(&self.entry, refused.as_deref(), problem.as_deref());
        self.suggestions
            .set_visible(refused.is_none() && !self.listed.get().is_empty());
    }
}

/// A picked type is written into `target`, whose `changed` handler takes
/// it like typed text. Each button has its own action group, so two
/// columns' menus never share the `types.apply` action.
fn suggestions_button(target: &gtk::Entry) -> gtk::MenuButton {
    let action_group = gio::SimpleActionGroup::new();
    let apply_action = gio::SimpleAction::new("apply", Some(&String::static_variant_type()));
    // The cell that holds the entry owns this button and its actions.
    let target = target.downgrade();
    apply_action.connect_activate(move |_, picked| {
        if let (Some(picked), Some(target)) = (picked.and_then(|value| value.get::<String>()), target.upgrade()) {
            target.set_text(&picked);
        }
    });
    action_group.add_action(&apply_action);
    let button = gtk::MenuButton::builder()
        .icon_name(icons::PAN_DOWN)
        .valign(gtk::Align::Center)
        .build();
    button.add_css_class("flat");
    button.set_widget_name("col-type-suggestions");
    describe_icon_button(&button, &gettext("Suggested Types"), None);
    button.insert_action_group("types", Some(&action_group));
    button
}

fn suggestions_menu(types: &[&str]) -> gio::Menu {
    let menu = gio::Menu::new();
    for suggested in types {
        let item = gio::MenuItem::new(Some(suggested), None);
        item.set_action_and_target_value(Some("types.apply"), Some(&suggested.to_variant()));
        menu.append_item(&item);
    }
    menu
}

#[derive(Clone)]
struct NullableCell(gtk::CheckButton);

impl FieldCell for NullableCell {
    const FOLLOWS: &'static [&'static str] = &["nullable", "primary-key"];

    fn new(column: &CellColumn) -> Self {
        let check = check("col-nullable", &gettext("Nullable"));
        let column = column.clone();
        check.connect_toggled(move |check| column.send(ColumnField::Nullable(check.is_active())));
        Self(check)
    }

    fn widget(&self) -> gtk::Widget {
        self.0.clone().upcast()
    }

    fn show(&self, column: &DraftColumnObject, context: &StructureContext) {
        self.0.set_active(column.nullable());
        // A key column takes no NULL on any engine. A change the engine
        // refuses outright keeps that reason.
        let refused = refusal(&permissions(column, context).alter_nullability).or_else(|| {
            column
                .primary_key()
                .then(|| gettext("A primary key column can’t take NULL."))
        });
        offer(&self.0, refused.as_deref());
    }
}

/// SQL, as the engine's parser reads it: a quoted literal or an
/// expression. Empty means no DEFAULT clause. Text the parser refused
/// stays as the user typed it.
#[derive(Clone)]
struct DefaultCell(gtk::Entry);

impl FieldCell for DefaultCell {
    const FOLLOWS: &'static [&'static str] = &["default-error"];

    fn new(column: &CellColumn) -> Self {
        let entry = entry("col-default", &gettext("Default"));
        let column = column.clone();
        entry.connect_changed(move |entry| {
            column.send(ColumnField::Default(entry.text().to_string()));
            // The tooltip of a default the parser refused says why.
            if !entry.has_css_class("error") {
                show_whole_text(entry);
            }
        });
        Self(entry)
    }

    fn widget(&self) -> gtk::Widget {
        self.0.clone().upcast()
    }

    fn show(&self, column: &DraftColumnObject, context: &StructureContext) {
        let text = column
            .unparsed_default()
            .map_or_else(|| context.default_text(&column.column()), |unparsed| unparsed.text);
        write(&self.0, &text);
        self.refresh(column, context);
    }

    fn refresh(&self, column: &DraftColumnObject, context: &StructureContext) {
        let refused = refusal(&permissions(column, context).alter_default);
        offer_text(&self.0, refused.as_deref(), column.default_error().as_deref());
    }
}

#[derive(Clone)]
struct KeyCell(gtk::CheckButton);

impl FieldCell for KeyCell {
    fn new(column: &CellColumn) -> Self {
        let check = check("col-pk", &gettext("Primary Key"));
        let column = column.clone();
        check.connect_toggled(move |check| column.send(ColumnField::PrimaryKey(check.is_active())));
        Self(check)
    }

    fn widget(&self) -> gtk::Widget {
        self.0.clone().upcast()
    }

    fn show(&self, column: &DraftColumnObject, context: &StructureContext) {
        self.0.set_active(column.primary_key());
        offer(
            &self.0,
            refusal(&permissions(column, context).alter_primary_key).as_deref(),
        );
    }
}

#[derive(Clone)]
struct RemoveCell(gtk::Button);

impl FieldCell for RemoveCell {
    fn new(column: &CellColumn) -> Self {
        let button = gtk::Button::builder()
            .icon_name(icons::USER_TRASH)
            .valign(gtk::Align::Center)
            .build();
        button.add_css_class("flat");
        button.set_widget_name("col-remove");
        describe_icon_button(&button, &gettext("Remove Column"), None);
        let shown = column.clone();
        button.connect_clicked(move |_| {
            if let Some(column) = shown.column() {
                shown.sender.input(ColumnsInput::RemoveColumn(column));
            }
        });
        Self(button)
    }

    fn widget(&self) -> gtk::Widget {
        self.0.clone().upcast()
    }

    fn show(&self, column: &DraftColumnObject, context: &StructureContext) {
        let refused = refusal(&permissions(column, context).drop);
        offer(&self.0, refused.as_deref());
        if refused.is_none() {
            self.0.set_tooltip_text(Some(&gettext("Remove Column")));
        }
    }
}
