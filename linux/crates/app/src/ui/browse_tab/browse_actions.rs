use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gio, glib};

use super::{BrowseTab, BrowseTabInput, GridInput, PagingInput, SaveInput};
use crate::application::{ShortcutOwner, local_shortcut_controller};
use crate::i18n::gettext;
use crate::services::tab_tracker_handle::TabTrackerHandle;
use crate::ui::a11y::{announce_key_shortcuts, describe_icon_button};

const ACTION_GROUP: &str = "browse";

/// The `browse` actions whose state follows the tab. A disabled one lets
/// its key go on, and greys out the button that names it. Rows are the
/// grid's: its `grid` group sits on the tab beside this one.
#[derive(Clone)]
pub(super) struct BrowseActions {
    pub(super) save: gio::SimpleAction,
    pub(super) undo: gio::SimpleAction,
    pub(super) redo: gio::SimpleAction,
    /// The More menu's Count Rows, on where the pager offers it.
    pub(super) count_rows: gio::SimpleAction,
    /// The menus' page sizes, its state the size the tab reads.
    pub(super) page_size: gio::SimpleAction,
    // Its state is the interval in seconds.
    pub(super) auto_refresh: gio::SimpleAction,
}

impl BrowseActions {
    /// Save stays on while an edit is open, so Ctrl+S reaches a first
    /// value still in its editor.
    pub(super) fn follow_tracker(&self, tracker: &TabTrackerHandle, saving: bool, editing: bool) {
        self.save
            .set_enabled(!saving && (editing || tracker.pending_count() > 0));
        self.undo.set_enabled(tracker.can_undo());
        self.redo.set_enabled(tracker.can_redo());
    }
}

/// The tab's `browse` group, the tab's own keys for it and the keys its
/// buttons announce. The grid's keys are its own.
pub(super) fn install_browse_actions(tab: &BrowseTab, page_size: u64) -> BrowseActions {
    let group = gio::SimpleActionGroup::new();
    let add = |name: &str, input: fn() -> BrowseTabInput| {
        let action = gio::SimpleAction::new(name, None);
        let weak = tab.downgrade();
        action.connect_activate(move |_, _| {
            if let Some(tab) = weak.upgrade() {
                tab.send(input());
            }
        });
        group.add_action(&action);
        action
    };
    add("filter", || PagingInput::ShowFilterStrip.into());
    add("toggle-filter", || PagingInput::ToggleFilterStrip.into());
    add("export", || GridInput::Export.into());
    let page_size =
        gio::SimpleAction::new_stateful("page-size", Some(glib::VariantTy::UINT64), &page_size.to_variant());
    let weak = tab.downgrade();
    page_size.connect_change_state(move |_, size| {
        if let (Some(tab), Some(size)) = (weak.upgrade(), size.and_then(u64::from_variant)) {
            tab.send(PagingInput::PageSizeChanged(size));
        }
    });
    group.add_action(&page_size);
    let auto_refresh =
        gio::SimpleAction::new_stateful("auto-refresh", Some(glib::VariantTy::UINT64), &0u64.to_variant());
    let weak = tab.downgrade();
    auto_refresh.connect_change_state(move |_, seconds| {
        if let (Some(tab), Some(seconds)) = (weak.upgrade(), seconds.and_then(u64::from_variant)) {
            tab.send(PagingInput::SetAutoRefresh(seconds));
        }
    });
    group.add_action(&auto_refresh);
    // A menu shows a line of text only as an item, which this keeps off.
    let auto_refresh_note = gio::SimpleAction::new("auto-refresh-note", None);
    auto_refresh_note.set_enabled(false);
    group.add_action(&auto_refresh_note);
    let first = add("first-page", || PagingInput::FirstPage.into());
    let previous = add("previous-page", || PagingInput::PrevPage.into());
    let next = add("next-page", || PagingInput::NextPage.into());
    let last = add("last-page", || PagingInput::LastPage.into());
    tab.imp()
        .pager_bar
        .follow_page_actions(ACTION_GROUP, &first, &previous, &next, &last);
    let actions = BrowseActions {
        save: add("save", || SaveInput::CommitSave.into()),
        undo: add("undo", || GridInput::Undo.into()),
        redo: add("redo", || GridInput::Redo.into()),
        count_rows: add("count-rows", || PagingInput::CountRows.into()),
        page_size,
        auto_refresh,
    };
    for action in [&actions.save, &actions.undo, &actions.redo, &actions.count_rows] {
        action.set_enabled(false);
    }
    tab.imp().pending_bar.announce_save_keys("table", &actions.save);
    tab.insert_action_group(ACTION_GROUP, Some(&group));
    let json_group = gio::SimpleActionGroup::new();
    for name in [
        "refresh",
        "previous-page",
        "next-page",
        "first-page",
        "last-page",
        "page-size",
        "count-rows",
        "export",
    ] {
        if let Some(action) = group.lookup_action(name) {
            json_group.add_action(&action);
        }
    }
    let filter = gio::SimpleAction::new("filter", None);
    let weak = tab.downgrade();
    filter.connect_activate(move |_, _| {
        if let Some(tab) = weak.upgrade() {
            tab.imp().view_stack.set_visible_child_name("data");
            tab.send(PagingInput::ShowFilterStrip);
        }
    });
    json_group.add_action(&filter);
    let _ = tab.imp().json_browse_actions.set(json_group);
    let _ = tab.imp().browse_actions.set(group);
    install_view_actions(tab);
    tab.add_controller(local_shortcut_controller(ShortcutOwner::BrowseTab));
    actions
}

/// Names the icon buttons and gives every button the keys of its action.
/// Run as the tab is built, so the names never wait on its actions. The
/// pager and the pending changes bar name their own.
pub(super) fn describe_buttons(tab: &BrowseTab) {
    let imp = tab.imp();
    for (button, label, action) in [
        (&imp.insert_button, gettext("Insert Row"), Some("grid.insert-row")),
        (
            &imp.delete_button,
            gettext("Delete Selected Rows"),
            Some("grid.delete-rows"),
        ),
    ] {
        describe_icon_button(&button.get(), &label, action);
    }
    announce_key_shortcuts(&imp.filter_button.get(), "browse.filter");
    announce_key_shortcuts(&imp.details_toggle.get(), "grid.show-details");
}

fn install_view_actions(tab: &BrowseTab) {
    let group = gio::SimpleActionGroup::new();
    for (name, callback) in [
        ("save", BrowseTab::save_selected_view as fn(&BrowseTab)),
        ("refresh", BrowseTab::refresh_selected_view),
    ] {
        let action = gio::SimpleAction::new(name, None);
        let weak = tab.downgrade();
        action.connect_activate(move |_, _| {
            if let Some(tab) = weak.upgrade() {
                callback(&tab);
            }
        });
        group.add_action(&action);
    }
    tab.insert_action_group("table", Some(&group));
}
