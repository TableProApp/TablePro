use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{glib, pango};
use libadwaita as adw;
use tablepro_session::SessionKey;

use super::sidebar_list::SidebarList;
use super::sidebar_object::SidebarObject;
use super::tree_menu::DISCONNECT_SESSION;
use super::tree_node::{NodeKind, TreeNode};
use crate::workspace::PendingCatalogKind;

/// The class every connection's icon carries, which its colour's rule
/// in style.css needs beside the colour's class.
const CONNECTION_ICON: &str = "tp-connection-icon";
const COLOR_DOT: &str = "tp-connection-tag";

mod imp {
    use super::*;

    pub struct TreeRow {
        pub(in super::super) icon: gtk::Image,
        pub(in super::super) name: gtk::Label,
        /// A key's type, as a dim suffix: its icon alone would leave the
        /// user to learn which picture means a sorted set.
        pub(super) kind: OnceCell<gtk::Label>,
        pub(super) status: OnceCell<Status>,
        /// The list item the row is in, which a screen reader describes.
        pub(crate) item: glib::WeakRef<gtk::ListItem>,
        /// The node the row shows, and its watches.
        pub(super) watched: RefCell<Option<(TreeNode, Vec<glib::SignalHandlerId>)>>,
        pub(super) bindings: RefCell<Vec<glib::Binding>>,
        pub(super) expansion: RefCell<Option<(gtk::TreeListRow, glib::SignalHandlerId)>>,
        /// Follows high contrast while the row shows a connection.
        pub(super) contrast: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) emptiness: RefCell<Option<(gtk::gio::ListStore, glib::SignalHandlerId)>>,
        // A new list changes the count of a kind's group whose row stays bound.
        pub(super) counted: RefCell<Option<(SidebarList, glib::SignalHandlerId)>>,
        // The expander still says open or folded from an earlier row, which GTK leaves on it.
        pub(super) stated: Cell<bool>,
        pub(super) pending: Cell<Option<PendingCatalogKind>>,
        /// Invoked when the user explicitly expands an unopened database row.
        pub(super) on_expand_database: RefCell<Option<Rc<dyn Fn(&TreeNode)>>>,
    }

    // A widget's accessible role is fixed once it is made, so the parts a
    // screen reader skips are built with theirs.
    impl Default for TreeRow {
        fn default() -> Self {
            Self {
                icon: gtk::Image::builder()
                    .pixel_size(16)
                    .accessible_role(gtk::AccessibleRole::Presentation)
                    .build(),
                name: gtk::Label::builder()
                    .xalign(0.0)
                    .hexpand(true)
                    .ellipsize(pango::EllipsizeMode::End)
                    .build(),
                kind: OnceCell::new(),
                status: OnceCell::new(),
                item: glib::WeakRef::new(),
                watched: RefCell::new(None),
                bindings: RefCell::new(Vec::new()),
                expansion: RefCell::new(None),
                contrast: RefCell::new(None),
                emptiness: RefCell::new(None),
                counted: RefCell::new(None),
                stated: Cell::new(false),
                pending: Cell::new(None),
                on_expand_database: RefCell::new(None),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TreeRow {
        const NAME: &'static str = "TableProTreeRow";
        type Type = super::TreeRow;
        type ParentType = gtk::Box;
    }

    impl ObjectImpl for TreeRow {
        fn constructed(&self) {
            self.parent_constructed();
            let row = self.obj();
            row.set_spacing(8);
            // Asked for on hover: setting a tooltip queries the pointer's
            // position, and a search binds two hundred rows at once.
            row.set_has_tooltip(true);
            row.connect_query_tooltip(|row, _, _, _, tooltip| {
                let Some(shown) = row.shown() else {
                    return false;
                };
                if let Some(object) = shown.downcast_ref::<SidebarObject>() {
                    let name = object.qualified_name();
                    let text = match row.imp().pending.get() {
                        Some(pending) => when_saved(&name, pending),
                        None => name,
                    };
                    tooltip.set_text(Some(&text));
                    return true;
                }
                if let Some(node) = shown.downcast_ref::<TreeNode>()
                    && node.kind() == NodeKind::Database
                {
                    let title = node.title();
                    let text = if node.active_database() {
                        crate::i18n::gettext_f("{database} (active)", &[("database", &title)])
                    } else if node.system_database() {
                        crate::i18n::gettext_f("{database} (system database)", &[("database", &title)])
                    } else {
                        return false;
                    };
                    tooltip.set_text(Some(&text));
                    return true;
                }
                false
            });
            row.append(&self.icon);
            row.append(&self.name);
        }
    }

    impl WidgetImpl for TreeRow {}
    impl BoxImpl for TreeRow {}
}

/// What a connection is doing, made for the first connection a row shows:
/// most rows show tables, and opening a schema makes two hundred rows at
/// once.
pub(super) struct Status {
    /// The connection's color in high contrast, where the icon is in the
    /// text's color.
    pub(super) dot: gtk::Box,
    pub(super) spinner: adw::Spinner,
    /// Disconnects an open connection, as GNOME Files ejects a mount.
    pub(super) eject: gtk::Button,
    /// Says why the connection could not connect, or what it lost.
    pub(super) problem: gtk::Image,
}

impl Status {
    fn new() -> Self {
        let eject = gtk::Button::builder()
            .icon_name(crate::ui::icons::MEDIA_EJECT)
            .valign(gtk::Align::Center)
            .visible(false)
            .build();
        eject.add_css_class("flat");
        crate::ui::a11y::describe_icon_button(&eject, &crate::i18n::gettext("Disconnect"), None);
        // The target first, or GTK warns that the action takes one.
        eject.set_action_target_value(Some(&String::new().to_variant()));
        eject.set_action_name(Some(DISCONNECT_SESSION));
        Self {
            dot: crate::ui::connection_appearance::color_dot(None),
            spinner: adw::Spinner::builder().visible(false).build(),
            eject,
            problem: gtk::Image::builder()
                .icon_name(crate::ui::icons::NETWORK_ERROR)
                .accessible_role(gtk::AccessibleRole::Presentation)
                .visible(false)
                .build(),
        }
    }
}

glib::wrapper! {
    /// One row of the connection tree: an icon and a name, a key's type,
    /// and for a connection what it is doing.
    pub struct TreeRow(ObjectSubclass<imp::TreeRow>)
        @extends gtk::Box, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Orientable;
}

impl TreeRow {
    pub(crate) fn new(item: &gtk::ListItem) -> Self {
        let row: Self = glib::Object::new();
        row.imp().item.set(Some(item));
        row
    }

    pub(super) fn set_database_opener(&self, opener: impl Fn(&TreeNode) + 'static) {
        self.imp().on_expand_database.replace(Some(Rc::new(opener)));
    }

    /// What the row shows: a table, a key, or a node of the tree, under
    /// the tree's row or, in the search's list, as it is.
    fn shown(&self) -> Option<glib::Object> {
        let item = self.imp().item.upgrade()?.item()?;
        match item.downcast::<gtk::TreeListRow>() {
            Ok(row) => row.item(),
            Err(item) => Some(item),
        }
    }

    /// Where the row is in its list, while it shows one.
    pub(crate) fn position(&self) -> Option<u32> {
        let item = self.imp().item.upgrade()?;
        item.item().is_some().then(|| item.position())
    }

    /// The label of a key's type, made for the first key the row shows.
    pub(super) fn kind(&self) -> &gtk::Label {
        let imp = self.imp();
        imp.kind.get_or_init(|| {
            let kind = gtk::Label::builder()
                .accessible_role(gtk::AccessibleRole::Presentation)
                .visible(false)
                .build();
            kind.add_css_class("dimmed");
            kind.add_css_class("caption");
            self.insert_child_after(&kind, Some(&imp.name));
            kind
        })
    }

    pub(super) fn status(&self) -> &Status {
        self.imp().status.get_or_init(|| {
            let status = Status::new();
            self.append(&status.dot);
            self.append(&status.spinner);
            self.append(&status.eject);
            self.append(&status.problem);
            status
        })
    }

    /// Show `object`, the item of the row's list row.
    pub(crate) fn bind(&self, object: &glib::Object) {
        self.unbind();
        let Some(item) = self.imp().item.upgrade() else {
            return;
        };
        if let Some(object) = object.downcast_ref::<SidebarObject>() {
            self.show_object(&item, object);
        } else if let Some(node) = object.downcast_ref::<TreeNode>() {
            self.show_node(&item, node);
        }
    }

    /// Let go of the node the row showed.
    pub(crate) fn unbind(&self) {
        let imp = self.imp();
        for binding in imp.bindings.take() {
            binding.unbind();
        }
        if let Some((node, watches)) = imp.watched.take() {
            for watch in watches {
                node.disconnect(watch);
            }
        }
        if let Some(watch) = imp.contrast.take() {
            adw::StyleManager::default().disconnect(watch);
        }
        // The next thing the row shows may have no color.
        if let Some(status) = imp.status.get() {
            status.dot.set_visible(false);
        }
        if let Some((row, watch)) = imp.expansion.take() {
            row.disconnect(watch);
        }
        if let Some((store, watch)) = imp.emptiness.take() {
            store.disconnect(watch);
        }
        if let Some((rows, watch)) = imp.counted.take() {
            rows.disconnect(watch);
        }
        if imp.pending.replace(None).is_some() {
            set_classes(&imp.name, &[]);
        }
    }

    /// Mark the table or the schema the row shows as waiting for Save, or
    /// take the mark off.
    pub(super) fn set_pending(&self, pending: Option<PendingCatalogKind>) {
        let imp = self.imp();
        let Some(kind) = self.shown().as_ref().and_then(markable_kind) else {
            return;
        };
        if imp.pending.replace(pending) == pending {
            return;
        }
        let classes: &[&str] = match pending {
            Some(PendingCatalogKind::Drop) => &["tp-pending-drop"],
            Some(PendingCatalogKind::Truncate) => &["tp-pending-truncate"],
            None => &[],
        };
        set_classes(&imp.name, classes);
        let description = match pending {
            Some(pending) => when_saved(&kind, pending),
            None => kind,
        };
        if let Some(item) = imp.item.upgrade() {
            describe(&item, &description);
        }
    }

    // GTK updates the expanded state on the expander's arrow, not on the expander a screen reader reads.
    pub(crate) fn follow_expansion(&self, expander: &gtk::TreeExpander, row: &gtk::TreeListRow) {
        let imp = self.imp();
        let group = row
            .item()
            .and_downcast::<TreeNode>()
            .filter(|node| node.kind() == NodeKind::Group)
            .and_then(|node| node.child_store());
        expander.set_hide_expander(group.as_ref().is_some_and(|store| store.n_items() == 0));
        if let Some(store) = group {
            let hiding = expander.downgrade();
            let watch = store.connect_items_changed(move |store, _, _, _| {
                if let Some(expander) = hiding.upgrade() {
                    expander.set_hide_expander(store.n_items() == 0);
                }
            });
            if let Some((store, watch)) = imp.emptiness.replace(Some((store, watch))) {
                store.disconnect(watch);
            }
        }
        if !row.is_expandable() {
            if imp.stated.replace(false) {
                expander.update_state(&[gtk::accessible::State::Expanded(None)]);
            }
            return;
        }
        imp.stated.set(true);
        let shown = expander.downgrade();
        let opener = imp.on_expand_database.borrow().clone();
        let watch = row.connect_expanded_notify(move |row| {
            if let Some(expander) = shown.upgrade() {
                expander.update_state(&[gtk::accessible::State::Expanded(Some(row.is_expanded()))]);
            }
            if row.is_expanded()
                && let Some(opener) = opener.as_ref()
                && let Some(node) = row.item().and_downcast::<TreeNode>()
                && node.kind() == NodeKind::Database
                && !node.open()
                && !node.busy()
            {
                opener(&node);
            }
        });
        if let Some((row, watch)) = imp.expansion.replace(Some((row.clone(), watch))) {
            row.disconnect(watch);
        }
    }

    pub(crate) fn recount(&self) {
        if let (Some(item), Some(node)) = (self.imp().item.upgrade(), self.shown().and_downcast::<TreeNode>())
            && node.kind() == NodeKind::Group
        {
            describe(&item, &group_description(&node));
        }
    }

    fn show_object(&self, item: &gtk::ListItem, object: &SidebarObject) {
        let imp = self.imp();
        // A recycled row usually shows a table again, and setting the
        // same icon or description still redraws or re-announces it.
        let icon = object.icon_name();
        if imp.icon.icon_name().as_deref() != Some(icon) {
            imp.icon.set_icon_name(Some(icon));
        }
        set_classes(&imp.icon, &[]);
        imp.icon.set_visible(true);
        imp.name.set_label(&object.name());
        set_classes(&imp.name, &[]);
        match object.type_label() {
            Some(kind) => {
                let label = self.kind();
                label.set_label(&kind);
                label.set_visible(true);
            }
            None => self.hide_kind(),
        }
        self.show_suffix(false, false, false);
        describe(item, &object.kind_name());
        set_choosable(item, true);
    }

    fn show_node(&self, item: &gtk::ListItem, node: &TreeNode) {
        let imp = self.imp();
        self.hide_kind();
        imp.bindings
            .borrow_mut()
            .push(node.bind_property("title", &imp.name, "label").sync_create().build());
        let placeholder = node.kind() == NodeKind::Placeholder;
        let classes: &[&str] = if placeholder { &["dimmed"] } else { &[] };
        set_classes(&imp.name, classes);
        set_choosable(item, !placeholder);
        imp.icon.set_visible(!placeholder);
        match node.kind() {
            NodeKind::Group => self.show_plain(item, crate::ui::icons::FOLDER, &group_description(node)),
            NodeKind::Database => self.show_database(item, node),
            NodeKind::Schema => {
                self.show_plain(item, crate::ui::icons::DRIVE_HARDDISK, &crate::i18n::gettext("Schema"));
            }
            NodeKind::ObjectGroup => self.show_object_group(item, node),
            NodeKind::Placeholder => self.show_plain(item, crate::ui::icons::VIEW_GRID, ""),
            NodeKind::Connection => self.show_connection(node),
        }
    }

    fn show_database(&self, item: &gtk::ListItem, node: &TreeNode) {
        let imp = self.imp();
        if imp.icon.icon_name().as_deref() != Some(crate::ui::icons::DRIVE_HARDDISK) {
            imp.icon.set_icon_name(Some(crate::ui::icons::DRIVE_HARDDISK));
        }
        set_classes(&imp.icon, &[]);
        imp.icon.set_visible(true);
        let mut watches = Vec::new();
        for property in ["open", "busy", "problem", "active-database", "system-database"] {
            let row = self.downgrade();
            watches.push(node.connect_notify_local(Some(property), move |node, _| {
                if let Some(row) = row.upgrade() {
                    row.follow_database(node);
                }
            }));
        }
        imp.watched.replace(Some((node.clone(), watches)));
        self.follow_database(node);
        set_choosable(item, true);
    }

    fn follow_database(&self, node: &TreeNode) {
        let imp = self.imp();
        let active = node.active_database();
        let system = node.system_database();
        let problem = node.problem();
        let (open, busy, failed) = (node.open(), node.busy(), !problem.is_empty());
        if active {
            let label = self.kind();
            label.set_label(&crate::i18n::gettext("Active"));
            label.set_visible(true);
        } else {
            self.hide_kind();
        }
        let eject = open && !active && !busy && !failed;
        self.show_suffix(busy, eject, !busy && failed);
        if eject && let Some(key) = node.key() {
            self.status()
                .eject
                .set_action_target_value(Some(&crate::ui::session_target::to_variant(&key)));
        }
        if failed
            && let Some(status) = imp.status.get()
            && status.problem.tooltip_text().as_deref() != Some(problem.as_str())
        {
            status.problem.set_tooltip_text(Some(&problem));
        }
        let description = database_description(active, system, open, busy, &problem);
        if let Some(item) = imp.item.upgrade() {
            describe(&item, &description);
        }
    }

    fn show_object_group(&self, item: &gtk::ListItem, node: &TreeNode) {
        let Some(rows) = node.rows() else {
            return;
        };
        self.show_plain(item, crate::ui::icons::FOLDER, &objects_description(rows.n_items()));
        let item = item.downgrade();
        let watch = rows.connect_items_changed(move |rows, _, _, _| {
            if let Some(item) = item.upgrade() {
                describe(&item, &objects_description(rows.n_items()));
            }
        });
        if let Some((rows, watch)) = self.imp().counted.replace(Some((rows, watch))) {
            rows.disconnect(watch);
        }
    }

    fn show_plain(&self, item: &gtk::ListItem, icon: &str, description: &str) {
        let imp = self.imp();
        if imp.icon.icon_name().as_deref() != Some(icon) {
            imp.icon.set_icon_name(Some(icon));
        }
        set_classes(&imp.icon, &[]);
        self.show_suffix(false, false, false);
        describe(item, description);
    }

    /// A connection's icon and colour, and what it is doing, which follow
    /// the node while the row shows it.
    fn show_connection(&self, node: &TreeNode) {
        let imp = self.imp();
        imp.bindings.borrow_mut().push(
            node.bind_property("icon-name", &imp.icon, "icon-name")
                .sync_create()
                .build(),
        );
        if let Some(key) = node.key() {
            self.status()
                .eject
                .set_action_target_value(Some(&crate::ui::session_target::to_variant(&key)));
        }
        let mut watches = Vec::new();
        for property in ["color-class", "open", "busy", "problem"] {
            let row = self.downgrade();
            watches.push(node.connect_notify_local(Some(property), move |node, _| {
                if let Some(row) = row.upgrade() {
                    row.follow(node);
                }
            }));
        }
        imp.watched.replace(Some((node.clone(), watches)));
        let (row, shown) = (self.downgrade(), node.downgrade());
        imp.contrast
            .replace(Some(adw::StyleManager::default().connect_high_contrast_notify(
                move |style| {
                    if let (Some(row), Some(node)) = (row.upgrade(), shown.upgrade()) {
                        row.show_color(&node.color_class(), style.is_high_contrast());
                    }
                },
            )));
        self.follow(node);
    }

    /// The connection's color, on its icon or, in high contrast, on the
    /// dot after its name.
    pub(super) fn show_color(&self, color: &str, high_contrast: bool) {
        let classes: &[&str] = if color.is_empty() {
            &[]
        } else {
            &[CONNECTION_ICON, color]
        };
        set_classes(&self.imp().icon, classes);
        let dot = &self.status().dot;
        if !color.is_empty() {
            set_classes(dot, &[COLOR_DOT, color]);
        }
        dot.set_visible(high_contrast && !color.is_empty());
    }

    fn follow(&self, node: &TreeNode) {
        let imp = self.imp();
        self.show_color(&node.color_class(), adw::StyleManager::default().is_high_contrast());
        let problem = node.problem();
        let (open, busy, failed) = (node.open(), node.busy(), !problem.is_empty());
        self.show_suffix(busy, open && !busy && !failed, !busy && failed);
        let shown = &self.status().problem;
        if failed && shown.tooltip_text().as_deref() != Some(problem.as_str()) {
            shown.set_tooltip_text(Some(&problem));
        }
        let description = if busy && !open {
            crate::i18n::gettext("Connection, connecting")
        } else if open && failed {
            crate::i18n::gettext_f("Connection, connected. {problem}", &[("problem", &problem)])
        } else if open {
            crate::i18n::gettext("Connection, connected")
        } else if failed {
            crate::i18n::gettext_f("Connection, could not connect. {problem}", &[("problem", &problem)])
        } else {
            crate::i18n::gettext("Connection")
        };
        if let Some(item) = imp.item.upgrade() {
            describe(&item, &description);
        }
    }

    fn show_suffix(&self, busy: bool, eject: bool, problem: bool) {
        let status = match self.imp().status.get() {
            Some(status) => status,
            None if busy || eject || problem => self.status(),
            None => return,
        };
        status.spinner.set_visible(busy);
        status.eject.set_visible(eject);
        status.problem.set_visible(problem);
    }

    fn hide_kind(&self) {
        if let Some(kind) = self.imp().kind.get() {
            kind.set_visible(false);
        }
    }
}

/// What a screen reader calls a row that can wait for Save: a table or a
/// schema.
fn markable_kind(shown: &glib::Object) -> Option<String> {
    if let Some(object) = shown.downcast_ref::<SidebarObject>() {
        return Some(object.kind_name());
    }
    let node = shown.downcast_ref::<TreeNode>()?;
    (node.kind() == NodeKind::Schema).then(|| crate::i18n::gettext("Schema"))
}

fn when_saved(what: &str, pending: PendingCatalogKind) -> String {
    let args = [("what", what)];
    match pending {
        // Translators: a table's or a schema's name, or its kind, in a row whose drop waits for Save.
        PendingCatalogKind::Drop => crate::i18n::gettext_f("{what}, dropped when you save", &args),
        // Translators: a table's name, or its kind, in a row whose truncate waits for Save.
        PendingCatalogKind::Truncate => crate::i18n::gettext_f("{what}, emptied when you save", &args),
    }
}

fn database_description(active: bool, system: bool, open: bool, busy: bool, problem: &str) -> String {
    let failed = !problem.is_empty();
    if active && failed {
        crate::i18n::gettext_f("Database, active. {problem}", &[("problem", problem)])
    } else if active && busy {
        crate::i18n::gettext("Database, active, busy")
    } else if active {
        crate::i18n::gettext("Database, active")
    } else if open && failed {
        crate::i18n::gettext_f("Database, connected. {problem}", &[("problem", problem)])
    } else if open && busy {
        crate::i18n::gettext("Database, connected, busy")
    } else if open {
        crate::i18n::gettext("Database, connected")
    } else if busy {
        crate::i18n::gettext("Database, opening")
    } else if system {
        crate::i18n::gettext("System database")
    } else {
        crate::i18n::gettext("Database")
    }
}

fn objects_description(count: u32) -> String {
    crate::i18n::ngettext_f(
        "{count} object",
        "{count} objects",
        count,
        &[("count", &count.to_string())],
    )
}

fn group_description(group: &TreeNode) -> String {
    let count = connections_in(group);
    // Translators: what a screen reader says of a group's row: how many connections it holds, its subgroups' too.
    crate::i18n::ngettext_f(
        "Group, {count} connection",
        "Group, {count} connections",
        count,
        &[("count", &count.to_string())],
    )
}

// Every saved connection in the group and its subgroups, as macOS counts them; another open database is not one.
fn connections_in(group: &TreeNode) -> u32 {
    let Some(store) = group.child_store() else {
        return 0;
    };
    (0..store.n_items())
        .filter_map(|at| store.item(at).and_downcast::<TreeNode>())
        .map(|node| match (node.kind(), node.key()) {
            (NodeKind::Group, _) => connections_in(&node),
            (NodeKind::Connection, Some(SessionKey::Saved(_))) => 1,
            _ => 0,
        })
        .sum()
}

/// The getter's binding cannot read an unset description, which a new
/// row has; the property can.
fn describe(item: &gtk::ListItem, description: &str) {
    if item.property::<Option<String>>("accessible-description").as_deref() != Some(description) {
        item.set_accessible_description(description);
    }
}

/// A placeholder is neither opened nor selected.
fn set_choosable(item: &gtk::ListItem, choosable: bool) {
    if item.is_activatable() != choosable {
        item.set_activatable(choosable);
    }
    if item.is_selectable() != choosable {
        item.set_selectable(choosable);
    }
}

/// Set as a whole list rather than added one by one, so a colour change
/// never leaves the previous colour's class behind.
fn set_classes(widget: &impl IsA<gtk::Widget>, classes: &[&str]) {
    let held = widget.css_classes();
    let same = held.len() == classes.len() && held.iter().zip(classes).all(|(held, wanted)| held.as_str() == *wanted);
    if !same {
        widget.set_css_classes(classes);
    }
}
