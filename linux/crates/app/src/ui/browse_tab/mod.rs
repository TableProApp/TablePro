//! A table's rows in a workspace tab.
//!
//! The tab reads its own columns, pages and row count through the
//! session, one request of each kind at a time: a newer request stops
//! the one it replaces, and a reply to a replaced request is dropped.
//! A read that failed is asked again once the session reconnects. A
//! count is not: it runs only when the estimate or the user asks.
//!
//! An input belongs to the group of state it changes, and each group is
//! handled in its own `*_handlers` module.

mod auto_refresh;
mod browse_actions;
mod browse_command;
mod browse_pager;
mod browse_request_kind;
mod browse_tab_input;
mod browse_tab_widgets;
mod column_recheck;
mod columns_fetch;
mod command_handlers;
mod count_failure_text;
mod count_policy;
mod data_handlers;
mod data_input;
mod default_sort;
mod fetch;
mod grid_handlers;
mod grid_input;
mod imp;
mod json_view;
mod layout;
mod page_label;
mod page_reply;
mod page_state;
mod pager_bar;
mod paging_handlers;
mod paging_input;
mod pending_changes_bar;
mod row_count;
mod row_total;
mod save_handlers;
mod save_input;
mod table_filter;
#[cfg(test)]
mod tests;

use std::cell::Cell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use libadwaita as adw;
use tablepro_core::browse::RowReference;
use tablepro_core::dialect::{SqlDialect, TablePaging};
use tablepro_core::meta::{RowIdentity, TableRef};
use tablepro_core::{ColumnInfo, FilterSet};
use tablepro_linux_platform::AppSettings;
use tablepro_linux_platform::settings::{DefaultSort, GridSortDirection};
use tablepro_session::operation::DeadlinePolicy;
use tablepro_session::runtime::{Tasks, WatchForwarder};
use tablepro_session::{LinkGeneration, Session};

pub use self::auto_refresh::AutoRefreshHost;
use self::auto_refresh::AutoRefreshState;
use self::browse_actions::BrowseActions;
pub(crate) use self::browse_command::{BrowseCommand, ColumnsReply};
use self::browse_pager::BrowsePager;
pub(crate) use self::browse_request_kind::BrowseRequestKind;
pub(crate) use self::browse_tab_input::BrowseTabInput;
use self::browse_tab_widgets::BrowseTabWidgets;
use self::column_recheck::ColumnRecheck;
pub(super) use self::columns_fetch::{ColumnFreshness, load_columns};
pub(crate) use self::data_input::DataInput;
pub use self::default_sort::InitialSort;
pub(crate) use self::grid_input::GridInput;
pub(crate) use self::page_reply::PageReply;
use self::page_state::PageState;
#[cfg(test)]
pub(super) use self::pager_bar::PagerBar;
pub(crate) use self::paging_input::PagingInput;
pub(super) use self::pending_changes_bar::{PendingChangesBar, PendingChangesRequest};
pub(crate) use self::row_total::RowTotal;
pub(crate) use self::save_input::SaveInput;
pub(crate) use self::table_filter::TableFilter;
use super::data_grid::{DataGrid, GridSorting, KeysHandle};
use super::filter_strip::FilterStrip;
use super::tab_load::{ContentLoad, FirstLoad, start_first_load};
use crate::runtime::{FailedRequests, RequestSequencer};
use crate::services::share_subject::ShareSubject;
use crate::services::tab_tracker_handle::TabTrackerHandle;
use crate::ui::export::ExportOffer;

const PAGE_SIZE_OPTIONS: &[u64] = &[100, 500, 1_000, 5_000, 10_000];
const DEFAULT_PAGE_SIZE: u64 = 1_000;

glib::wrapper! {
    pub struct BrowseTab(ObjectSubclass<imp::BrowseTab>)
        @extends adw::BreakpointBin, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

pub struct BrowseTabInit {
    pub tracker: TabTrackerHandle,
    pub schema: Option<String>,
    pub table: String,
    pub state_key: Option<crate::persistence::TableStateKey>,
    pub read_only: bool,
    pub page_size: u64,
    pub initial_offset: u64,
    pub initial_sort: InitialSort,
    pub filter: TableFilter,
    pub column_layouts: crate::persistence::ColumnLayoutStore,
    pub filter_settings: crate::persistence::FilterSettingsStore,
    pub highlight_rules: crate::persistence::HighlightRulesStore,
    /// The session the tab reads through. The tab belongs to it and is
    /// closed before it shuts down.
    pub session: Arc<Session>,
    pub tasks: Tasks,
    /// The session's deadlines, which a count that ran out names.
    pub deadlines: Arc<dyn DeadlinePolicy>,
    /// Read when the grid needs them, so a change in Preferences reaches
    /// open tabs.
    pub settings: Rc<AppSettings>,
    pub first_load: FirstLoad,
}

impl BrowseTab {
    pub fn new(init: BrowseTabInit) -> Self {
        let tab: Self = glib::Object::new();
        // The model and the inline strip start with the same FilterSet.
        let (initial_filter, reveal_filter) = init.filter.opening(|| {
            init.state_key
                .as_ref()
                .map(|id| init.filter_settings.filters(id, init.schema.as_deref(), &init.table))
                .unwrap_or_default()
        });
        let table = TableRef::new(init.schema.clone(), init.table.clone());
        let table_label = qualified(init.schema.as_deref(), &init.table);
        let widgets = layout::build(
            &tab,
            &layout::LayoutInit {
                table_label: &table_label,
                read_only: init.read_only,
                page_size: init.page_size,
            },
        );
        let dialect = init.session.current_dialect();
        let filter_strip = layout::filter_strip(&tab, &initial_filter, dialect.clone(), &init.settings);
        if reveal_filter {
            filter_strip.set_revealed(true);
        }
        let actions = browse_actions::install_browse_actions(&tab, init.page_size);
        let _ = tab.imp().save_action.set(actions.save.clone());
        // A sort saved with the tab cannot reach an engine that reads
        // in its own order.
        let preferences = init.settings.grid_preferences().snapshot();
        let (initial_sort, default_sort) = match init.initial_sort {
            InitialSort::Default => (
                None,
                Some((preferences.default_sort, preferences.default_sort_direction)),
            ),
            InitialSort::Kept(sort) => (sort.filter(|_| sorts_rows(dialect.as_deref())), None),
        };
        let keys = KeysHandle::new(table.clone());
        let grid = layout::grid(
            &tab,
            layout::GridInit {
                table,
                label: table_label,
                state_key: init.state_key.clone(),
                sorting: grid_sorting(dialect.as_deref(), initial_sort),
                tracker: init.tracker.clone(),
                settings: init.settings,
                layouts: init.column_layouts.clone(),
                keys: keys.clone(),
                session: Arc::downgrade(&init.session),
                tasks: init.tasks.clone(),
            },
        );
        restore_highlights(&grid, &init.highlight_rules, init.state_key.clone());
        let link_changes = init.session.link_changes();
        let model = BrowseModel {
            this: tab.downgrade(),
            link_generation: init.session.link_generation(),
            session: init.session,
            tasks: init.tasks,
            sequencer: RequestSequencer::new(),
            failed: FailedRequests::new(),
            after_columns: BTreeSet::new(),
            recheck: ColumnRecheck::default(),
            issued_on: std::collections::BTreeMap::new(),
            identity: None,
            dialect,
            keys,
            tracker: init.tracker,
            schema: init.schema,
            table: init.table,
            state_key: init.state_key,
            read_only: init.read_only,
            filter_settings: init.filter_settings,
            highlight_rules: init.highlight_rules,
            pager: BrowsePager::new(init.page_size, init.initial_offset),
            deadlines: init.deadlines,
            current_sort: initial_sort,
            default_sort,
            current_filter: initial_filter,
            current_columns: Vec::new(),
            page: None,
            shown_view: None,
            total: RowTotal::Unknown,
            load: ContentLoad::default(),
            tab_loading: false,
            content_had_focus: false,
            grid,
            grid_actions_shown: false,
            was_dirty: Cell::new(false),
            filter_strip,
            actions,
            saving: Cell::new(false),
            refresh_after_save: Cell::new(false),
            auto_refresh: AutoRefreshState::default(),
            auto_refresh_host: AutoRefreshHost::default(),
            widgets,
        };
        tab.imp().model.replace(Some(model));
        tab.watch_window_visibility();
        tab.start(link_changes, init.first_load);
        tab
    }

    pub fn set_auto_refresh_host(&self, host: AutoRefreshHost) {
        if let Ok(mut model) = self.imp().model.try_borrow_mut()
            && let Some(model) = model.as_mut()
        {
            model.auto_refresh_host = host;
        }
    }

    pub fn set_selected(&self, selected: bool) {
        self.imp().selected_in_window.set(selected);
        self.send(PagingInput::SetSelected(selected));
    }

    fn watch_window_visibility(&self) {
        self.connect_map(|tab| {
            let window = tab
                .native()
                .and_then(|native| native.surface())
                .and_downcast::<gtk::gdk::Toplevel>();
            let guard = window.as_ref().map(|window| {
                let weak_inner = tab.downgrade();
                let handler = window.connect_state_notify(move |window| {
                    if let Some(tab) = weak_inner.upgrade() {
                        tab.send(PagingInput::SetWindowVisible(is_window_seen(window)));
                    }
                });
                crate::ui::handler_guard::HandlerGuard::new(window, handler)
            });
            tab.imp().toplevel_guard.replace(guard);
            let visible = window.as_ref().is_none_or(is_window_seen);
            tab.send(PagingInput::SetWindowVisible(visible));
        });
        self.connect_unmap(|tab| {
            tab.imp().toplevel_guard.borrow_mut().take();
            tab.send(PagingInput::SetWindowVisible(false));
        });
    }

    pub(super) fn sync_auto_refresh_timer(&self, interval: tablepro_core::ui_model::TableAutoRefreshInterval) {
        let imp = self.imp();
        if let Some(source) = imp.auto_refresh_timer.borrow_mut().take() {
            source.remove();
        }
        if !interval.is_on() {
            return;
        }
        let duration = std::time::Duration::from_secs(interval.seconds());
        let weak = self.downgrade();
        let source = glib::timeout_add_local(duration, move || {
            let Some(tab) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            tab.send(PagingInput::AutoRefreshTick);
            match tab.imp().auto_refresh_timer.borrow().is_some() {
                true => glib::ControlFlow::Continue,
                false => glib::ControlFlow::Break,
            }
        });
        imp.auto_refresh_timer.replace(Some(source));
    }

    pub(crate) fn shown_save_action(&self) -> Option<gio::SimpleAction> {
        if self.shows_structure() {
            return self.structure_tab()?.save_action();
        }
        // The JSON preview edits nothing, so Save stays with the grid's own view.
        if self.shows_json() {
            return None;
        }
        self.imp().save_action.get().cloned()
    }

    /// Follow reconnects for as long as the tab is open, and read the
    /// table once the tab is first shown, or at once.
    fn start(&self, link_changes: tokio::sync::watch::Receiver<LinkGeneration>, first_load: FirstLoad) {
        self.imp().link_watch.replace(Some(WatchForwarder::new(
            link_changes,
            {
                let tab = self.downgrade();
                move |generation: LinkGeneration| {
                    if let Some(tab) = tab.upgrade() {
                        tab.send(DataInput::LinkChanged(generation));
                    }
                }
            },
            |future| {
                glib::spawn_future_local(future);
            },
        )));
        start_first_load(self, first_load, {
            let tab = self.downgrade();
            move || {
                if let Some(tab) = tab.upgrade() {
                    tab.send(DataInput::Start);
                }
            }
        });
    }

    /// Hand the tab an input. One that arrives while another is being
    /// handled, from a widget signal the handler set off, waits for it
    /// to finish rather than running inside it.
    pub(crate) fn send(&self, msg: impl Into<BrowseTabInput>) {
        let imp = self.imp();
        imp.queue.borrow_mut().push_back(msg.into());
        if imp.dispatching.replace(true) {
            return;
        }
        loop {
            let next = imp.queue.borrow_mut().pop_front();
            let Some(msg) = next else {
                break;
            };
            let mut effects = Effects::default();
            {
                let mut model = imp.model.borrow_mut();
                let Some(model) = model.as_mut() else {
                    imp.queue.borrow_mut().clear();
                    break;
                };
                model.update(msg, &mut effects);
            }
            for output in effects.outputs {
                self.emit_output(output);
            }
        }
        imp.dispatching.set(false);
        self.refresh_json();
    }

    /// Stop every read the tab has running and stop following
    /// reconnects now, rather than at dispose, which waits for the last
    /// reference to the widget.
    pub fn shutdown(&self) {
        let imp = self.imp();
        if let Some(source) = imp.auto_refresh_timer.borrow_mut().take() {
            source.remove();
        }
        imp.toplevel_guard.borrow_mut().take();
        imp.link_watch.take();
        if let Some(view) = imp.json_view.borrow().as_ref() {
            view.shutdown();
        }
        if let Ok(mut model) = imp.model.try_borrow_mut()
            && let Some(model) = model.as_mut()
        {
            model.sequencer.cancel_all();
        }
    }

    /// Commit the cell edit open in the grid, as Return does, so the close
    /// prompts count what was typed.
    pub fn commit_cell_edit(&self) {
        if let Some(grid) = self.imp().grid.get() {
            grid.commit_edit();
        }
    }

    #[cfg(test)]
    pub(crate) fn grid(&self) -> DataGrid {
        self.imp().grid.get().cloned().expect("the tab builds its grid")
    }

    /// `None` once the tab is closed, and while it is handling an input.
    fn read<T>(&self, read: impl FnOnce(&BrowseModel) -> T) -> Option<T> {
        self.imp().model.try_borrow().ok()?.as_ref().map(read)
    }

    pub fn columns(&self) -> Vec<ColumnInfo> {
        self.read(|model| model.current_columns.clone()).unwrap_or_default()
    }

    pub fn table_label(&self) -> String {
        self.read(|model| qualified(model.schema.as_deref(), &model.table))
            .unwrap_or_default()
    }

    pub fn rename_table(&self, name: &str) {
        self.send(DataInput::Renamed(name.to_owned()));
    }

    pub fn table(&self) -> String {
        self.read(|model| model.table.clone()).unwrap_or_default()
    }

    pub fn current_offset(&self) -> u64 {
        self.read(|model| model.pager.start_ordinal()).unwrap_or_default()
    }

    pub fn page_size(&self) -> u64 {
        self.read(|model| model.pager.page_size()).unwrap_or(DEFAULT_PAGE_SIZE)
    }

    pub fn current_sort(&self) -> Option<(usize, bool)> {
        self.read(|model| model.current_sort).flatten()
    }

    /// The filter the rows on screen were read under, not what the strip
    /// holds before Apply.
    pub fn applied_filter(&self) -> FilterSet {
        self.read(|model| model.current_filter.clone()).unwrap_or_default()
    }

    /// A read of the tab's rows is running.
    pub fn is_loading(&self) -> bool {
        self.read(|model| model.tab_loading).unwrap_or(false)
    }

    pub fn connect_state_changed<F: Fn(&Self) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure("state-changed", false, glib::closure_local!(move |tab: &Self| f(tab)))
    }

    pub(crate) fn connect_export_results<F: Fn(&Self, ExportOffer) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure(
            "export-results",
            false,
            glib::closure_local!(move |tab: &Self, payload: glib::BoxedAnyObject| {
                f(tab, payload.borrow::<ExportOffer>().clone());
            }),
        )
    }

    pub(crate) fn connect_share_requested<F: Fn(&Self, ShareSubject) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure(
            "share-requested",
            false,
            glib::closure_local!(move |tab: &Self, payload: glib::BoxedAnyObject| {
                f(tab, payload.borrow::<ShareSubject>().clone());
            }),
        )
    }

    /// The grid asked to open the rows a foreign key leads to.
    pub(crate) fn connect_follow_reference<F: Fn(&Self, RowReference) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure(
            "follow-reference",
            false,
            glib::closure_local!(move |tab: &Self, payload: glib::BoxedAnyObject| {
                f(tab, payload.borrow::<RowReference>().clone());
            }),
        )
    }

    pub fn connect_alert<F: Fn(&Self, String, String) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure(
            "alert",
            false,
            glib::closure_local!(move |tab: &Self, title: String, body: String| f(tab, title, body)),
        )
    }

    pub fn connect_toast<F: Fn(&Self, String) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure(
            "toast",
            false,
            glib::closure_local!(move |tab: &Self, text: String| f(tab, text)),
        )
    }

    /// The pending changes crossed the empty / non-empty boundary.
    pub fn connect_dirty_changed<F: Fn(&Self, bool) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure(
            "dirty-changed",
            false,
            glib::closure_local!(move |tab: &Self, dirty: bool| f(tab, dirty)),
        )
    }

    /// Save asked the window to write what the tab's tracker holds.
    pub fn connect_save_requested<F: Fn(&Self) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure("save-requested", false, glib::closure_local!(move |tab: &Self| f(tab)))
    }

    pub fn connect_structure_requested<F: Fn(&Self) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure(
            "structure-requested",
            false,
            glib::closure_local!(move |tab: &Self| f(tab)),
        )
    }

    pub fn offer_structure(&self) {
        let imp = self.imp();
        imp.view_stack.page(&*imp.structure_host).set_visible(true);
    }

    pub fn set_structure(&self, structure: &crate::ui::structure_tab::StructureTab) {
        libadwaita::prelude::BinExt::set_child(&*self.imp().structure_host, Some(structure));
        let imp = self.imp();
        structure.dock_actions(&imp.structure_details, &imp.structure_secondary, &imp.structure_primary);
        self.sync_structure_actions();
    }

    pub fn structure_tab(&self) -> Option<crate::ui::structure_tab::StructureTab> {
        libadwaita::prelude::BinExt::child(&*self.imp().structure_host)?
            .downcast()
            .ok()
    }

    pub fn shows_structure(&self) -> bool {
        self.imp().view_stack.visible_child_name().as_deref() == Some("structure")
    }

    pub(super) fn shows_data(&self) -> bool {
        self.imp().view_stack.visible_child_name().as_deref() == Some("data")
    }

    pub(super) fn shows_json(&self) -> bool {
        self.imp().view_stack.visible_child_name().as_deref() == Some("json")
    }

    fn follow_selected_view(&self) {
        let imp = self.imp();
        let structure = self.shows_structure();
        // Finish an open cell before hiding its editor, so close and Save see the draft.
        if !self.shows_data() {
            self.commit_cell_edit();
        }
        if structure && !imp.structure_requested.replace(true) {
            self.emit_by_name::<()>("structure-requested", &[]);
        }
        imp.data_start.set_visible(self.shows_data());
        imp.data_end.set_visible(self.shows_data());
        imp.rows_start.set_visible(!structure);
        imp.json_end.set_visible(self.shows_json());
        imp.structure_start.set_visible(structure);
        imp.structure_end.set_visible(structure);
        self.sync_structure_actions();
        let actions = if self.shows_data() {
            imp.browse_actions.get()
        } else if self.shows_json() {
            imp.json_browse_actions.get()
        } else {
            None
        };
        self.insert_action_group("browse", actions);
        self.insert_action_group("json", imp.json_actions.get().filter(|_| self.shows_json()));
        if let Some(model) = imp.model.borrow_mut().as_mut() {
            model.show_grid_actions();
        }
        self.refresh_json();
    }

    fn sync_structure_actions(&self) {
        let structure = self.structure_tab().filter(|_| self.shows_structure());
        self.insert_action_group("structure", structure.as_ref().and_then(|tab| tab.command_actions()));
    }

    fn save_selected_view(&self) {
        match self.shown_save_action().filter(gio::SimpleAction::is_enabled) {
            Some(action) => action.activate(None),
            // The session may still have drops and truncates that wait.
            None => {
                if let Err(error) = self.activate_action("win.save-pending-changes", None) {
                    tracing::debug!(%error, "no window to save from");
                }
            }
        }
    }

    fn refresh_selected_view(&self) {
        if self.shows_structure() {
            if let Some(structure) = self.structure_tab() {
                structure.request_refresh();
            }
        } else {
            self.send(PagingInput::RequestRefresh);
        }
    }

    fn refresh_json(&self) {
        if !self.shows_json() {
            return;
        }
        let imp = self.imp();
        let Some(grid) = imp.grid.get() else {
            return;
        };
        if imp.json_view.borrow().is_none() {
            let weak = self.downgrade();
            let view = json_view::JsonView::new(grid, move || {
                if let Some(tab) = weak.upgrade() {
                    tab.send(PagingInput::RequestRefresh);
                }
            });
            let weak = self.downgrade();
            view.connect_stop(move || {
                if let Some(tab) = weak.upgrade() {
                    tab.send(DataInput::Stop);
                }
            });
            libadwaita::prelude::BinExt::set_child(&*imp.json_host, Some(view.widget()));
            let group = gtk::gio::SimpleActionGroup::new();
            group.add_action(view.copy_action());
            let _ = imp.json_actions.set(group);
            imp.json_view.replace(Some(view));
        }
        self.insert_action_group("json", imp.json_actions.get());
        if let (Some(view), Some(presentation)) = (
            imp.json_view.borrow().as_ref(),
            self.read(|model| model.load.presentation()),
        ) {
            view.refresh(grid, presentation);
        }
    }

    /// F5 asked the window to read the tab again.
    pub fn connect_refresh_requested<F: Fn(&Self) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure(
            "refresh-requested",
            false,
            glib::closure_local!(move |tab: &Self| f(tab)),
        )
    }

    /// Stop Saving asked the window to stop the tab's save.
    pub fn connect_stop_save_requested<F: Fn(&Self) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure(
            "stop-save-requested",
            false,
            glib::closure_local!(move |tab: &Self| f(tab)),
        )
    }

    /// A read of the tab's rows started or ended.
    pub fn connect_loading_changed<F: Fn(&Self, bool) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure(
            "loading-changed",
            false,
            glib::closure_local!(move |tab: &Self, loading: bool| f(tab, loading)),
        )
    }

    fn emit_output(&self, output: BrowseTabOutput) {
        match output {
            BrowseTabOutput::StateChanged => self.emit_by_name::<()>("state-changed", &[]),
            BrowseTabOutput::Export(offer) => {
                self.emit_by_name::<()>("export-results", &[&glib::BoxedAnyObject::new(*offer)]);
            }
            BrowseTabOutput::Share(subject) => {
                self.emit_by_name::<()>("share-requested", &[&glib::BoxedAnyObject::new(*subject)]);
            }
            BrowseTabOutput::ShowAlert { title, body } => self.emit_by_name::<()>("alert", &[&title, &body]),
            BrowseTabOutput::ShowToast(text) => self.emit_by_name::<()>("toast", &[&text]),
            BrowseTabOutput::DirtyChanged(dirty) => self.emit_by_name::<()>("dirty-changed", &[&dirty]),
            BrowseTabOutput::SaveRequested => self.emit_by_name::<()>("save-requested", &[]),
            BrowseTabOutput::StopSaveRequested => self.emit_by_name::<()>("stop-save-requested", &[]),
            BrowseTabOutput::LoadingChanged(loading) => self.emit_by_name::<()>("loading-changed", &[&loading]),
            BrowseTabOutput::RefreshRequested => self.emit_by_name::<()>("refresh-requested", &[]),
            BrowseTabOutput::FollowReference(reference) => {
                self.emit_by_name::<()>("follow-reference", &[&glib::BoxedAnyObject::new(reference)]);
            }
        }
    }
}

/// The signals one input left to emit once it was handled.
#[derive(Default)]
pub(crate) struct Effects {
    outputs: Vec<BrowseTabOutput>,
}

impl Effects {
    fn output(&mut self, output: BrowseTabOutput) {
        self.outputs.push(output);
    }
}

/// Which page of the table a read asks for.
#[derive(Debug, Clone, PartialEq)]
struct PageView {
    filter: tablepro_core::FilterSet,
    sort: Option<(usize, bool)>,
    offset: u64,
    limit: u64,
}

pub(crate) struct BrowseModel {
    this: glib::WeakRef<BrowseTab>,
    session: Arc<Session>,
    tasks: Tasks,
    sequencer: RequestSequencer<BrowseRequestKind>,
    failed: FailedRequests<BrowseRequestKind>,
    /// Reads that wait for the columns: a page is built from them, and
    /// the tab reads nothing else of a table whose columns it could not
    /// read.
    after_columns: BTreeSet<BrowseRequestKind>,
    recheck: ColumnRecheck,
    /// The connection each running request was issued on. A request
    /// that fails after the connection was replaced is asked again at
    /// once, since the reconnect it would wait for has already landed.
    issued_on: std::collections::BTreeMap<BrowseRequestKind, LinkGeneration>,
    /// The newest connection the tab has heard of, so the watch's first
    /// delivery, which is the one the tab opened on, changes nothing.
    link_generation: LinkGeneration,
    identity: Option<RowIdentity>,
    /// The current connection's dialect, which says whether a filter can
    /// be written for it. Read again after every reconnect.
    dialect: Option<Arc<dyn SqlDialect>>,
    /// The table's foreign keys, which the grid's menus read as they open.
    keys: KeysHandle,

    tracker: TabTrackerHandle,
    schema: Option<String>,
    table: String,
    state_key: Option<crate::persistence::TableStateKey>,
    read_only: bool,
    filter_settings: crate::persistence::FilterSettingsStore,
    highlight_rules: crate::persistence::HighlightRulesStore,

    /// Where the page the tab reads starts, and how many rows it holds.
    pager: BrowsePager,
    deadlines: Arc<dyn DeadlinePolicy>,
    current_sort: Option<(usize, bool)>,
    /// What Preferences asked for when the tab opened, until the columns
    /// say which column that is.
    default_sort: Option<(DefaultSort, GridSortDirection)>,
    /// The WHERE every page and count reads under, kept per connection,
    /// schema and table.
    current_filter: tablepro_core::FilterSet,
    current_columns: Vec<ColumnInfo>,
    /// The page on screen, whose rows the grid holds.
    page: Option<PageState>,
    /// What `page` was read under. A read that fails while asking for
    /// that same page again leaves it on screen.
    shown_view: Option<PageView>,
    /// The table's row count under the filter, as far as the tab knows.
    total: RowTotal,
    load: ContentLoad,
    /// What the tab bar was last told, so it hears only changes.
    tab_loading: bool,
    /// The rows held the focus when the loading page, which has nothing
    /// to focus, took their place.
    content_had_focus: bool,

    /// The tab's one grid, for its whole life.
    grid: DataGrid,
    /// The grid's actions are on the tab, for its buttons and menu.
    grid_actions_shown: bool,
    /// Last-emitted dirty state, so the workspace hears only real
    /// transitions and not every count change (2 → 3).
    was_dirty: Cell<bool>,
    filter_strip: FilterStrip,
    actions: BrowseActions,
    /// Between the save starting and settling.
    saving: Cell<bool>,
    /// The save was asked for on the way to a refresh.
    refresh_after_save: Cell<bool>,
    auto_refresh: AutoRefreshState,
    auto_refresh_host: AutoRefreshHost,
    widgets: BrowseTabWidgets,
}

#[derive(Debug)]
pub(crate) enum BrowseTabOutput {
    /// Something the window keeps for the tab changed: the page, the
    /// sort, the page size.
    StateChanged,
    Export(Box<ExportOffer>),
    Share(Box<ShareSubject>),
    /// What a toast is too short to say, as why a save failed.
    ShowAlert {
        title: String,
        body: String,
    },
    ShowToast(String),
    DirtyChanged(bool),
    SaveRequested,
    StopSaveRequested,
    /// A read of the tab's rows started or ended, for the tab bar.
    LoadingChanged(bool),
    /// F5 asked the window to read the tab again.
    RefreshRequested,
    /// The grid asked to open the rows a foreign key leads to.
    FollowReference(RowReference),
}

impl BrowseModel {
    fn update(&mut self, msg: BrowseTabInput, fx: &mut Effects) {
        match msg {
            BrowseTabInput::Data(input) => self.on_data(input, fx),
            BrowseTabInput::Paging(input) => self.on_paging(input, fx),
            BrowseTabInput::Save(input) => self.on_save(input, fx),
            BrowseTabInput::Grid(input) => self.on_grid(input, fx),
        }
    }

    fn table_ref(&self) -> TableRef {
        TableRef::new(self.schema.clone(), self.table.clone())
    }

    fn sorts_rows(&self) -> bool {
        sorts_rows(self.dialect.as_deref())
    }

    fn grid_sorting(&self) -> GridSorting {
        grid_sorting(self.dialect.as_deref(), self.current_sort)
    }

    fn table_label(&self) -> String {
        qualified(self.schema.as_deref(), &self.table)
    }

    /// The page whose rows the grid shows. A failed read of another page
    /// leaves the rows it replaced in the grid, behind the error page,
    /// where nothing may export, copy or delete them.
    fn shown_page(&self) -> Option<&PageState> {
        self.page.as_ref().filter(|_| self.load.has_content())
    }

    fn rows_on_page(&self) -> u64 {
        self.shown_page().map_or(0, |page| page.row_count as u64)
    }

    fn has_primary_key(&self) -> bool {
        self.current_columns.iter().any(|c| c.primary_key)
    }
}

fn restore_highlights(
    grid: &DataGrid,
    store: &crate::persistence::HighlightRulesStore,
    state_key: Option<crate::persistence::TableStateKey>,
) {
    let Some(state_key) = state_key else {
        return;
    };
    let opened = grid.config().and_then(|config| config.table.clone());
    if let Some(table) = opened {
        let rules = store.rules(&state_key, table.schema.as_deref(), &table.name);
        if !rules.is_empty() {
            grid.set_highlight_rules(rules);
        }
    }
    let store = store.clone();
    // The grid's table, not the opening one, so a rename moves the rules with it.
    grid.connect_highlight_rules_changed(move |grid| {
        let Some(table) = grid.config().and_then(|config| config.table.clone()) else {
            return;
        };
        store.set_rules(&state_key, table.schema.as_deref(), &table.name, grid.highlight_rules());
    });
}

/// Whether a page of a table can be sorted on its engine. Without a
/// connection yet, a sort is kept for when one opens.
fn sorts_rows(dialect: Option<&dyn SqlDialect>) -> bool {
    dialect.is_none_or(|dialect| dialect.table_paging() == TablePaging::InStatement)
}

/// The server sorts the page, except on an engine that reads a table
/// only in its own order.
fn grid_sorting(dialect: Option<&dyn SqlDialect>, sort: Option<(usize, bool)>) -> GridSorting {
    match sorts_rows(dialect) {
        true => GridSorting::Server { initial: sort },
        false => GridSorting::None,
    }
}

/// A status page reads its description as markup, and a table's name
/// can hold an `&` or a `<`.
fn loading_description(table: &str) -> glib::GString {
    glib::markup_escape_text(&crate::i18n::gettext_f(
        "Fetching rows from {table}",
        &[("table", table)],
    ))
}

fn is_window_seen(window: &gtk::gdk::Toplevel) -> bool {
    !window
        .state()
        .intersects(gtk::gdk::ToplevelState::MINIMIZED | gtk::gdk::ToplevelState::SUSPENDED)
}

fn qualified(schema: Option<&str>, table: &str) -> String {
    match schema {
        Some(s) => format!("{s}.{table}"),
        None => table.to_owned(),
    }
}
