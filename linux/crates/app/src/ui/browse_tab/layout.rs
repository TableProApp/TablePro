use std::rc::Rc;
use std::sync::Arc;

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gio, glib};
use tablepro_core::FilterSet;
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::TableRef;
use tablepro_core::sql_syntax::SqlGrammar;
use tablepro_linux_platform::AppSettings;
use tablepro_session::Session;
use tablepro_session::runtime::Tasks;

use super::browse_tab_widgets::BrowseTabWidgets;
use super::pager_bar::PagerRequest;
use super::pending_changes_bar::PendingChangesRequest;
use super::{
    BrowseTab, BrowseTabInput, DataInput, GridInput, PAGE_SIZE_OPTIONS, PagingInput, SaveInput, loading_description,
};
use crate::i18n::gettext;
use crate::persistence::ColumnLayoutStore;
use crate::services::tab_tracker_handle::TabTrackerHandle;
use crate::ui::data_grid::{DataGrid, DialectSource, GridConfig, GridSorting, KeysHandle, LayoutBinding};
use crate::ui::filter_strip::FilterStrip;
use crate::ui::format::format_thousands;
use crate::ui::tab_load::StaleBanner;

pub(super) struct LayoutInit<'a> {
    pub(super) table_label: &'a str,
    pub(super) read_only: bool,
    pub(super) page_size: u64,
}

/// The tab as it opens, on the loading page, with each control sending
/// its input. Gives back the widgets the handlers drive.
pub(super) fn build(tab: &BrowseTab, init: &LayoutInit<'_>) -> BrowseTabWidgets {
    let imp = tab.imp();
    let weak = tab.downgrade();
    imp.view_stack.connect_visible_child_name_notify(move |_| {
        if let Some(tab) = weak.upgrade() {
            tab.follow_selected_view();
        }
    });
    imp.loading_page
        .set_description(Some(&loading_description(init.table_label)));
    imp.inner_stack.set_visible_child_name("loading");
    imp.read_only_banner.set_revealed(init.read_only);
    let page_sizes = page_sizes_with(init.page_size);
    let auto_refresh = gio::Menu::new();
    super::auto_refresh::populate_menu(&auto_refresh, Default::default(), None);
    let _ = imp.auto_refresh_menu.set(auto_refresh.clone());
    for (button, menu) in [
        (&imp.options_button, options_menu(&page_sizes, &auto_refresh)),
        (&imp.more_button, more_menu(&page_sizes, &auto_refresh)),
        (&imp.json_more, json_menu(&page_sizes)),
    ] {
        crate::application::keymap::follow_menu(&menu);
        button.set_menu_model(Some(&menu));
    }
    connect_controls(tab);
    BrowseTabWidgets {
        inner_stack: imp.inner_stack.get(),
        loading_page: imp.loading_page.get(),
        error_page: imp.error_page.get(),
        retry_button: imp.retry_button.get(),
        file_access_button: imp.file_access_button.get(),
        stale_banner: StaleBanner::new(imp.stale_banner.get(), sender(tab, || PagingInput::Refresh)),
        read_only_banner: imp.read_only_banner.get(),
        no_pk_banner: imp.no_pk_banner.get(),
        selection_label: imp.selection_label.get(),
        filter_button: imp.filter_button.get(),
        filter_badge: imp.filter_badge.get(),
        insert_button: imp.insert_button.get(),
        delete_button: imp.delete_button.get(),
        pager_bar: imp.pager_bar.get(),
        pending_bar: imp.pending_bar.get(),
    }
}

/// The options, and what a narrow tab takes off the bar.
fn more_menu(page_sizes: &[u64], auto_refresh: &gio::Menu) -> gio::Menu {
    let actions = gio::Menu::new();
    actions.append(Some(&gettext("_Filter Rows")), Some("browse.filter"));
    actions.append(Some(&gettext("Col_umns…")), Some("grid.columns"));
    actions.append(Some(&gettext("_Highlight Rules…")), Some("grid.highlight-rules"));
    actions.append_submenu(Some(&gettext("_Auto Refresh")), auto_refresh);
    actions.append_item(&export_item());
    actions.append(Some(&gettext("_Share Result…")), Some("grid.share"));
    actions.append(Some(&gettext("_Count Rows")), Some("browse.count-rows"));
    let rows = gio::Menu::new();
    rows.append(Some(&gettext("_Insert Row")), Some("grid.insert-row"));
    rows.append(Some(&gettext("_Delete Selected Rows")), Some("grid.delete-rows"));
    rows.append(Some(&gettext("_Row Details")), Some("grid.show-details"));
    let view = gio::Menu::new();
    view.append(Some(&gettext("_Wrap Text")), Some("grid.wrap-text"));
    let pages = gio::Menu::new();
    pages.append(Some(&gettext("First _Page")), Some("browse.first-page"));
    pages.append(Some(&gettext("_Last Page")), Some("browse.last-page"));
    let menu = gio::Menu::new();
    menu.append_section(None, &actions);
    menu.append_section(None, &rows);
    menu.append_section(None, &view);
    menu.append_section(None, &pages);
    menu.append_section(Some(&gettext("Rows per Page")), &page_size_menu(page_sizes));
    menu
}

fn options_menu(page_sizes: &[u64], auto_refresh: &gio::Menu) -> gio::Menu {
    let actions = gio::Menu::new();
    actions.append(Some(&gettext("Col_umns…")), Some("grid.columns"));
    actions.append(Some(&gettext("_Highlight Rules…")), Some("grid.highlight-rules"));
    actions.append_submenu(Some(&gettext("_Auto Refresh")), auto_refresh);
    actions.append_item(&export_item());
    actions.append(Some(&gettext("_Share Result…")), Some("grid.share"));
    let view = gio::Menu::new();
    view.append(Some(&gettext("_Wrap Text")), Some("grid.wrap-text"));
    let menu = gio::Menu::new();
    menu.append_section(None, &actions);
    menu.append_section(None, &view);
    menu.append_section(Some(&gettext("Rows per Page")), &page_size_menu(page_sizes));
    menu
}

fn json_menu(page_sizes: &[u64]) -> gio::Menu {
    let actions = gio::Menu::new();
    actions.append(Some(&gettext("_Filter Rows…")), Some("browse.filter"));
    actions.append(Some(&gettext("_Export Rows…")), Some("browse.export"));
    actions.append(Some(&gettext("_Count Rows")), Some("browse.count-rows"));
    let menu = gio::Menu::new();
    menu.append_section(None, &actions);
    menu.append_section(Some(&gettext("Rows per Page")), &page_size_menu(page_sizes));
    menu
}

fn export_item() -> gio::MenuItem {
    let export = gio::MenuItem::new(Some(&gettext("_Export Rows…")), Some("browse.export"));
    // The window's Export Results key reaches this tab's Export.
    crate::application::keymap::show_key_of(&export, "win.export-results");
    export
}

fn page_size_menu(page_sizes: &[u64]) -> gio::Menu {
    let sizes = gio::Menu::new();
    for size in page_sizes {
        let item = gio::MenuItem::new(Some(&format_thousands(*size)), None);
        item.set_action_and_target_value(Some("browse.page-size"), Some(&size.to_variant()));
        sizes.append_item(&item);
    }
    sizes
}

/// An inline editor that slides down above the grid. It lives in the
/// tab so the user's in-progress rules survive a click into a cell or
/// the SQL editor. It offers what the connection's engine evaluates, and
/// its typed filter is a query document on an engine of documents and a
/// WHERE clause on the rest.
pub(super) fn filter_strip(
    tab: &BrowseTab,
    initial: &FilterSet,
    dialect: Option<Arc<dyn SqlDialect>>,
    settings: &AppSettings,
) -> FilterStrip {
    let strip = FilterStrip::new(Vec::new(), initial);
    strip.remember_mode(settings.gio());
    if dialect.as_ref().map(|dialect| dialect.grammar()) == Some(SqlGrammar::Mongo) {
        strip.take_documents();
    }
    strip.set_dialect(dialect);
    strip.connect_applied({
        let tab = tab.downgrade();
        move |_, set| {
            if let Some(tab) = tab.upgrade() {
                tab.send(PagingInput::FilterApplied(set));
            }
        }
    });
    tab.imp().toolbar.add_top_bar(&strip);
    collapse_top_bars_with(tab, &strip);
    strip
}

/// What the tab's grid is built from.
pub(super) struct GridInit {
    pub(super) table: TableRef,
    pub(super) label: String,
    pub(super) state_key: Option<crate::persistence::TableStateKey>,
    pub(super) sorting: GridSorting,
    pub(super) tracker: TabTrackerHandle,
    pub(super) settings: Rc<AppSettings>,
    pub(super) layouts: ColumnLayoutStore,
    pub(super) keys: KeysHandle,
    /// Held weakly: the session outlives its tabs, and a grid must not
    /// keep a closed one.
    pub(super) session: std::sync::Weak<Session>,
    pub(super) tasks: Tasks,
}

/// The grid the tab shows its rows in for its whole life. It starts with
/// no columns; each read of another column set gives it new ones. Its
/// `grid` actions reach the tab's buttons through the tab.
pub(super) fn grid(tab: &BrowseTab, init: GridInit) -> DataGrid {
    let session = init.session;
    let dialect: DialectSource = Rc::new(move || session.upgrade()?.current_dialect());
    let layout = init.state_key.map(|state_key| LayoutBinding {
        store: init.layouts,
        state_key,
        schema: init.table.schema.clone(),
        table: init.table.name.clone(),
    });
    let grid = DataGrid::new(GridConfig {
        columns: Arc::from([]),
        sorting: init.sorting,
        rules: None,
        tracker: Some(init.tracker),
        result_lock: None,
        settings: init.settings,
        layout,
        references: Some(init.keys),
        dialect: Some(dialect),
        table: Some(init.table),
        // Ctrl+F is the filter strip's in a table tab.
        find: false,
        filter_by_value: true,
        share: true,
        wrap_text: true,
        tasks: init.tasks,
        label: init.label,
    });
    grid.set_vexpand(true);
    grid.set_hexpand(true);
    let imp = tab.imp();
    imp.grid_holder.append(&grid);
    imp.data_start.append(&grid.selection_summary());
    let _ = imp.grid.set(grid.clone());
    connect_grid(tab, &grid);
    grid
}

/// Only queued: the grid emits these while it writes its rows, and the
/// tab may be handling an input that set it off.
fn connect_grid(tab: &BrowseTab, grid: &DataGrid) {
    let weak = tab.downgrade();
    grid.connect_request(move |_, request| {
        if let Some(tab) = weak.upgrade() {
            tab.send(GridInput::Request(request));
        }
    });
    let weak = tab.downgrade();
    grid.connect_selection_changed(move |_| {
        if let Some(tab) = weak.upgrade() {
            tab.send(GridInput::SelectionChanged);
        }
    });
    let weak = tab.downgrade();
    grid.connect_editing_changed(move |_| {
        if let Some(tab) = weak.upgrade() {
            tab.send(GridInput::EditingChanged);
        }
    });
}

/// The usual sizes, and the tab's own when Preferences or a saved tab
/// set another, so the menu always shows the size the tab reads.
fn page_sizes_with(page_size: u64) -> Vec<u64> {
    let mut sizes = PAGE_SIZE_OPTIONS.to_vec();
    if !sizes.contains(&page_size) {
        sizes.push(page_size);
        sizes.sort_unstable();
    }
    sizes
}

/// Holds the tab weakly, since the tab owns the control that holds this.
fn sender<I: Into<BrowseTabInput> + 'static>(tab: &BrowseTab, msg: fn() -> I) -> impl Fn() + 'static {
    let tab = tab.downgrade();
    move || {
        if let Some(tab) = tab.upgrade() {
            tab.send(msg());
        }
    }
}

fn connect_controls(tab: &BrowseTab) {
    let imp = tab.imp();
    for (request, send) in [
        (PagerRequest::First, sender(tab, || PagingInput::FirstPage)),
        (PagerRequest::Previous, sender(tab, || PagingInput::PrevPage)),
        (PagerRequest::Next, sender(tab, || PagingInput::NextPage)),
        (PagerRequest::Last, sender(tab, || PagingInput::LastPage)),
        (PagerRequest::CountRows, sender(tab, || PagingInput::CountRows)),
    ] {
        imp.pager_bar.connect_request(request, move |_| send());
    }
    for (request, send) in [
        (PendingChangesRequest::Save, sender(tab, || SaveInput::CommitSave)),
        (
            PendingChangesRequest::Discard,
            sender(tab, || SaveInput::ConfirmDiscard),
        ),
        (PendingChangesRequest::StopSaving, sender(tab, || SaveInput::StopSaving)),
    ] {
        imp.pending_bar.connect_request(request, move |_| send());
    }
    let retry = sender(tab, || PagingInput::Refresh);
    imp.retry_button.connect_clicked(move |_| retry());
    let stop = sender(tab, || DataInput::Stop);
    imp.stop_button.connect_clicked(move |_| stop());
}

/// The top-bar slot draws a thin strip even when every banner in it is
/// collapsed, so the slot itself is hidden unless one shows.
fn collapse_top_bars_with(tab: &BrowseTab, filter: &FilterStrip) {
    let imp = tab.imp();
    // The banners and the strip hold this through their notify handlers,
    // and the tab holds them, so it holds them all weakly.
    let sync: Rc<dyn Fn()> = {
        let toolbar = imp.toolbar.downgrade();
        let banners = [
            imp.stale_banner.downgrade(),
            imp.read_only_banner.downgrade(),
            imp.no_pk_banner.downgrade(),
        ];
        let filter = filter.downgrade();
        Rc::new(move || {
            let (Some(toolbar), Some(filter)) = (toolbar.upgrade(), filter.upgrade()) else {
                return;
            };
            let banner_shown = banners
                .iter()
                .filter_map(glib::WeakRef::upgrade)
                .any(|banner| banner.is_revealed());
            toolbar.set_reveal_top_bars(banner_shown || filter.revealed());
        })
    };
    sync();
    for banner in [&imp.stale_banner, &imp.read_only_banner, &imp.no_pk_banner] {
        let sync = sync.clone();
        banner.connect_revealed_notify(move |_| sync());
    }
    filter.connect_revealed_notify(move |_| sync());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_in_the_more_menu_has_an_access_key_of_its_own() {
        // A page size is a number, which takes no key.
        let auto_refresh = gio::Menu::new();
        crate::test_support::assert_access_keys(&more_menu(&[], &auto_refresh));
        crate::test_support::assert_access_keys(&options_menu(&[], &auto_refresh));
    }

    #[test]
    fn export_shows_the_export_results_key_in_every_menu() {
        let auto_refresh = gio::Menu::new();
        for menu in [options_menu(&[], &auto_refresh), more_menu(&[], &auto_refresh)] {
            let actions = menu.item_link(0, "section").expect("the menu's actions");
            let read = |item: i32, attribute: &str| {
                actions
                    .item_attribute_value(item, attribute, None)
                    .and_then(|value| value.get::<String>())
            };
            let export = (0..actions.n_items())
                .find(|&item| read(item, "action").as_deref() == Some("browse.export"))
                .expect("Export Rows");

            assert_eq!(read(export, "accel").as_deref(), Some("<Primary><Shift>e"));
        }
    }

    fn offers(menu: &gio::Menu, action: &str) -> bool {
        (0..menu.n_items())
            .filter_map(|section| menu.item_link(section, "section"))
            .any(|section| {
                (0..section.n_items()).any(|item| {
                    section
                        .item_attribute_value(item, "action", None)
                        .and_then(|value| value.get::<String>())
                        .as_deref()
                        == Some(action)
                })
            })
    }

    #[test]
    fn every_width_offers_the_same_options() {
        let auto_refresh = gio::Menu::new();
        for action in [
            "grid.columns",
            "grid.highlight-rules",
            "browse.export",
            "grid.share",
            "grid.wrap-text",
            "browse.page-size",
        ] {
            for menu in [
                options_menu(&[1_000], &auto_refresh),
                more_menu(&[1_000], &auto_refresh),
            ] {
                assert!(offers(&menu, action), "a menu lacks {action}");
            }
        }
        for menu in [
            options_menu(&[1_000], &auto_refresh),
            more_menu(&[1_000], &auto_refresh),
        ] {
            let actions = menu.item_link(0, "section").expect("the menu's actions");
            let has_submenu = (0..actions.n_items()).any(|item| actions.item_link(item, "submenu").is_some());
            assert!(has_submenu, "a menu lacks the Auto Refresh submenu");
        }
    }

    #[test]
    fn the_page_sizes_hold_one_set_in_preferences() {
        assert_eq!(page_sizes_with(2_500), [100, 500, 1_000, 2_500, 5_000, 10_000]);
        assert_eq!(page_sizes_with(1_000), PAGE_SIZE_OPTIONS);
    }
}
