//! The tab's widgets, its timer and its reads.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

use gtk4::{self as gtk, gdk, gio, glib, prelude::*};
use libadwaita as adw;
use tablepro_core::admin::{ActivityDialect, LockWait, ProcessAction, ProcessColumn, ProcessList, ServerProcess};
use tablepro_core::sql_syntax::SqlGrammar;
use tablepro_session::processes::{
    self, ProcessActionPlan, ProcessError, ProcessGate, ProcessOutcome, process_gate, server_process_actions,
};
use tablepro_session::runtime::{Tasks, WatchForwarder};
use tablepro_session::{LinkGeneration, OperationError, Session};
use tokio_util::sync::CancellationToken;

use super::process_row::{LockRow, ProcessRow, build_column, build_lock_column, lock_row_names, row_names};
use super::{
    ActiveView, Awaited, ENDING_PAUSE, ENDING_READS, LockColumn, ProcessOrder, ProcessesState, ReadKind,
    RefreshInterval, uptime_text, wording,
};
use crate::i18n::gettext;
use crate::ui::a11y;
use crate::ui::handler_guard::HandlerGuard;
use crate::ui::tab_load::{ContentPage, StaleBanner};
use crate::ui::write_confirmation::confirm_until;

pub(super) const LOADING: &str = "loading";
pub(super) const TABLE: &str = "table";
pub(super) const EMPTY: &str = "empty";
pub(super) const ERROR: &str = "error";
pub(super) const LOCKS_LOADING: &str = "locks-loading";
pub(super) const LOCKS_TABLE: &str = "locks-table";
pub(super) const LOCKS_EMPTY: &str = "locks-empty";
pub(super) const LOCKS_ERROR: &str = "locks-error";

type LockKey = (i64, Option<String>, Option<String>, Option<String>);

fn lock_key(wait: &LockWait) -> LockKey {
    (
        wait.id,
        wait.relation.clone(),
        wait.lock_type.clone(),
        wait.mode.clone(),
    )
}

/// What the tab asks of the workspace around it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ProcessesTabEvent {
    Toast(String),
    Alert { title: String, body: String },
}

type EventSink = Box<dyn Fn(ProcessesTabEvent)>;

pub(crate) struct ProcessesTabInit {
    pub session: Arc<Session>,
    pub connection_name: String,
    pub tasks: Tasks,
}

#[derive(Clone)]
pub(crate) struct ProcessesTab {
    pub(super) inner: Rc<Inner>,
}

pub(super) struct Inner {
    session: Arc<Session>,
    connection_name: String,
    tasks: Tasks,
    pub(super) root: gtk::Box,
    pub(super) toolbar: Toolbar,
    pub(super) hidden_details: adw::Banner,
    stale: StaleBanner,
    locks_stale: StaleBanner,
    pub(super) stack: gtk::Stack,
    pub(super) error: adw::StatusPage,
    pub(super) locks_error: adw::StatusPage,
    pub(super) list: List,
    pub(super) locks_list: LocksList,
    pub(super) query: QueryPane,
    pub(super) state: RefCell<ProcessesState>,
    pub(super) timer: RefCell<Option<glib::SourceId>>,
    /// Ends the read under way, which an action starting makes old.
    read_cancel: RefCell<CancellationToken>,
    tab_cancel: CancellationToken,
    uptime_reading: Cell<bool>,
    shut_down: Cell<bool>,
    /// Set while a list is written into the view, which picks no session.
    filling: Cell<bool>,
    events: RefCell<Option<EventSink>>,
    last_link: Cell<LinkGeneration>,
    toplevel_guard: RefCell<Option<HandlerGuard>>,
    link_watch: RefCell<Option<WatchForwarder>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(source) = self.timer.borrow_mut().take() {
            source.remove();
        }
    }
}

impl ProcessesTab {
    pub(crate) fn new(init: ProcessesTabInit) -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let toolbar = Toolbar::build();
        let hidden_details = adw::Banner::builder().use_markup(false).build();
        let stale_banner = adw::Banner::new(&gettext("The sessions could not be read again."));
        let locks_stale_banner = adw::Banner::new(&gettext("The lock waits could not be read again."));
        let list = List::build();
        let locks_list = LocksList::build();
        let (stack, error, try_again, locks_error, locks_try_again) = build_stack(&list, &locks_list);
        let query = QueryPane::build();

        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        body.append(&hidden_details);
        body.append(&stale_banner);
        body.append(&locks_stale_banner);
        body.append(&stack);
        body.append(&query.pane);
        root.append(&toolbar.bar);
        root.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        root.append(&scrolled_when_short(&body));

        let link = init.session.link_generation();
        let inner = Rc::new_cyclic(|this: &std::rc::Weak<Inner>| {
            let weak_processes = this.clone();
            let stale = StaleBanner::new(stale_banner, move || {
                if let Some(inner) = weak_processes.upgrade() {
                    inner.read(ReadKind::Asked);
                }
            });
            let weak_locks = this.clone();
            let locks_stale = StaleBanner::new(locks_stale_banner, move || {
                if let Some(inner) = weak_locks.upgrade() {
                    inner.read(ReadKind::Asked);
                }
            });
            Inner {
                session: init.session,
                connection_name: init.connection_name,
                tasks: init.tasks,
                root,
                toolbar,
                hidden_details,
                stale,
                locks_stale,
                stack,
                error,
                locks_error,
                list,
                locks_list,
                query,
                state: RefCell::new(ProcessesState::new(RefreshInterval::default())),
                timer: RefCell::new(None),
                read_cancel: RefCell::new(CancellationToken::new()),
                tab_cancel: CancellationToken::new(),
                uptime_reading: Cell::new(false),
                shut_down: Cell::new(false),
                filling: Cell::new(false),
                events: RefCell::new(None),
                last_link: Cell::new(link),
                toplevel_guard: RefCell::new(None),
                link_watch: RefCell::new(None),
            }
        });

        connect_buttons(&inner, &try_again, &locks_try_again);
        connect_selection_and_sort(&inner);
        connect_visibility_and_link(&inner);
        inner.sync_server();
        inner.sync_commands();
        inner.read(ReadKind::Asked);
        Self { inner }
    }

    pub(crate) fn widget(&self) -> &gtk::Box {
        &self.inner.root
    }

    /// Where the tab sends what it asks of the workspace. The workspace
    /// holds the tab, so `events` holds the workspace's queue, not it.
    pub(crate) fn connect_events(&self, events: impl Fn(ProcessesTabEvent) + 'static) {
        self.inner.events.replace(Some(Box::new(events)));
    }

    pub(crate) fn refresh(&self) {
        self.inner.read(ReadKind::Asked);
    }

    /// Safe Mode changed, which decides what the actions may do.
    pub(crate) fn refresh_commands(&self) {
        self.inner.sync_status();
        self.inner.sync_commands();
    }

    pub(crate) fn set_selected(&self, selected: bool) {
        self.inner.change_showing(|state| state.tab_selected = selected);
    }

    /// End the reads, the question and the timer with the tab.
    pub(crate) fn shutdown(&self) {
        let inner = &self.inner;
        if inner.shut_down.replace(true) {
            return;
        }
        inner.tab_cancel.cancel();
        inner.sync_timer();
        inner.events.replace(None);
        inner.toplevel_guard.borrow_mut().take();
        inner.link_watch.borrow_mut().take();
        crate::ui::text_view_teardown::release(&inner.query.view);
    }
}

fn build_stack(
    list: &List,
    locks_list: &LocksList,
) -> (gtk::Stack, adw::StatusPage, gtk::Button, adw::StatusPage, gtk::Button) {
    let (error, try_again) = error_page();
    let (locks_error, locks_try_again) = locks_error_page();
    let stack = gtk::Stack::builder().vexpand(true).hexpand(true).build();
    stack.add_named(
        &crate::ui::loading_page::loading_page(&gettext("Loading Sessions")),
        Some(LOADING),
    );
    stack.add_named(&list.scrolled, Some(TABLE));
    stack.add_named(&empty_page(), Some(EMPTY));
    stack.add_named(&error, Some(ERROR));
    stack.add_named(
        &crate::ui::loading_page::loading_page(&gettext("Loading Lock Waits")),
        Some(LOCKS_LOADING),
    );
    stack.add_named(&locks_list.scrolled, Some(LOCKS_TABLE));
    stack.add_named(&locks_empty_page(), Some(LOCKS_EMPTY));
    stack.add_named(&locks_error, Some(LOCKS_ERROR));
    (stack, error, try_again, locks_error, locks_try_again)
}

/// `body` fills the tab, and scrolls as a whole in a window too low for
/// the banners, the list and the query at once.
fn scrolled_when_short(body: &gtk::Box) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder()
        .child(body)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        // Not a stop of its own for Tab.
        .focusable(false)
        .build()
}

pub(super) struct Toolbar {
    bar: adw::WrapBox,
    pub(super) server: gtk::Label,
    pub(super) uptime: gtk::Label,
    pub(super) status: gtk::Label,
    pub(super) view_toggle: adw::ToggleGroup,
    pub(super) cancel: gtk::Button,
    pub(super) terminate: gtk::Button,
    pub(super) refresh: gtk::Button,
    pub(super) interval: gtk::DropDown,
}

impl Toolbar {
    /// The actions go below the rest in a tab too narrow for one line.
    fn build() -> Self {
        let bar = adw::WrapBox::builder()
            .child_spacing(12)
            .line_spacing(6)
            .justify(adw::JustifyMode::Spread)
            .justify_last_line(true)
            .margin_start(12)
            .margin_end(12)
            .margin_top(6)
            .margin_bottom(6)
            .build();
        let server = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        server.add_css_class("heading");
        let uptime_tooltip = gettext("Uptime");
        let uptime = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .visible(false)
            .tooltip_text(&uptime_tooltip)
            .build();
        uptime.add_css_class("dimmed");
        uptime.add_css_class("numeric");
        uptime.update_property(&[gtk::accessible::Property::Description(&uptime_tooltip)]);
        let status = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        status.add_css_class("dimmed");
        let refresh = gtk::Button::builder().icon_name(crate::ui::icons::VIEW_REFRESH).build();
        a11y::describe_icon_button(&refresh, &gettext("Refresh"), None);
        let labels: Vec<String> = RefreshInterval::ALL.into_iter().map(RefreshInterval::label).collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        let interval = gtk::DropDown::from_strings(&labels);
        interval.set_selected(RefreshInterval::default().index());
        interval.set_tooltip_text(Some(&gettext("Auto-Refresh Interval")));
        interval.update_property(&[gtk::accessible::Property::Label(&gettext("Auto-Refresh Interval"))]);
        let about = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        about.append(&server);
        about.append(&uptime);
        about.append(&status);
        about.append(&refresh);
        about.append(&interval);

        let view_toggle = adw::ToggleGroup::builder().visible(false).build();
        view_toggle.add(
            adw::Toggle::builder()
                .name(ActiveView::Processes.name())
                .label(gettext("_Processes"))
                .use_underline(true)
                .build(),
        );
        view_toggle.add(
            adw::Toggle::builder()
                .name(ActiveView::Locks.name())
                .label(gettext("_Locks"))
                .use_underline(true)
                .build(),
        );
        view_toggle.set_active_name(Some(ActiveView::Processes.name()));
        view_toggle.update_property(&[gtk::accessible::Property::Label(&gettext("View"))]);

        let cancel = text_button(&gettext("Stop _Query"));
        let terminate = text_button(&gettext("Terminate _Session"));
        let actions = adw::WrapBox::builder().child_spacing(6).line_spacing(6).build();
        actions.append(&cancel);
        actions.append(&terminate);

        bar.append(&about);
        bar.append(&view_toggle);
        bar.append(&actions);
        Self {
            bar,
            server,
            uptime,
            status,
            view_toggle,
            cancel,
            terminate,
            refresh,
            interval,
        }
    }
}

fn text_button(label: &str) -> gtk::Button {
    gtk::Button::builder().label(label).use_underline(true).build()
}

pub(super) struct List {
    scrolled: gtk::ScrolledWindow,
    pub(super) view: gtk::ColumnView,
    pub(super) store: gio::ListStore,
    pub(super) selection: gtk::SingleSelection,
    columns: RefCell<Vec<(ProcessColumn, gtk::ColumnViewColumn)>>,
}

impl List {
    fn build() -> Self {
        let store = gio::ListStore::new::<ProcessRow>();
        let selection = gtk::SingleSelection::builder()
            .model(&store)
            .autoselect(false)
            .can_unselect(true)
            .build();
        let view = gtk::ColumnView::builder()
            .model(&selection)
            .row_factory(&row_names())
            .show_row_separators(true)
            .reorderable(false)
            .build();
        view.update_property(&[gtk::accessible::Property::Label(&gettext("Sessions"))]);
        let scrolled = gtk::ScrolledWindow::builder()
            .child(&view)
            .vexpand(true)
            .hexpand(true)
            .min_content_height(96)
            .build();
        Self {
            scrolled,
            view,
            store,
            selection,
            columns: RefCell::new(Vec::new()),
        }
    }
}

pub(super) struct LocksList {
    scrolled: gtk::ScrolledWindow,
    pub(super) view: gtk::ColumnView,
    pub(super) store: gio::ListStore,
    pub(super) selection: gtk::SingleSelection,
}

impl LocksList {
    fn build() -> Self {
        let store = gio::ListStore::new::<LockRow>();
        let selection = gtk::SingleSelection::builder()
            .model(&store)
            .autoselect(false)
            .can_unselect(true)
            .build();
        let view = gtk::ColumnView::builder()
            .model(&selection)
            .row_factory(&lock_row_names())
            .show_row_separators(true)
            .reorderable(false)
            .build();
        for column in LockColumn::ALL {
            view.append_column(&build_lock_column(column));
        }
        view.update_property(&[gtk::accessible::Property::Label(&gettext("Lock Waits"))]);
        let scrolled = gtk::ScrolledWindow::builder()
            .child(&view)
            .vexpand(true)
            .hexpand(true)
            .min_content_height(96)
            .build();
        Self {
            scrolled,
            view,
            store,
            selection,
        }
    }
}

/// The server leaves out what a login may not see, so a list with nothing
/// in it cannot say why.
fn empty_page() -> adw::StatusPage {
    adw::StatusPage::builder()
        .icon_name(crate::ui::icons::NETWORK_SERVER)
        .title(gettext("No Other Sessions"))
        .description(gettext(
            "The server lists only the sessions this login is allowed to see.",
        ))
        .build()
}

fn locks_empty_page() -> adw::StatusPage {
    adw::StatusPage::builder()
        .icon_name(crate::ui::icons::CHANGES_PREVENT)
        .title(gettext("No Lock Waits"))
        .description(gettext("No sessions are waiting for a lock."))
        .build()
}

fn error_page() -> (adw::StatusPage, gtk::Button) {
    let try_again = text_button(&gettext("_Try Again"));
    try_again.set_halign(gtk::Align::Center);
    try_again.add_css_class("pill");
    let page = adw::StatusPage::builder()
        .icon_name(crate::ui::icons::DIALOG_ERROR)
        .title(gettext("Could Not Read the Sessions"))
        .child(&try_again)
        .build();
    (page, try_again)
}

fn locks_error_page() -> (adw::StatusPage, gtk::Button) {
    let try_again = text_button(&gettext("_Try Again"));
    try_again.set_halign(gtk::Align::Center);
    try_again.add_css_class("pill");
    let page = adw::StatusPage::builder()
        .icon_name(crate::ui::icons::DIALOG_ERROR)
        .title(gettext("Could Not Read Lock Waits"))
        .child(&try_again)
        .build();
    (page, try_again)
}

pub(super) struct QueryPane {
    pub(super) pane: gtk::Box,
    pub(super) view: gtk::TextView,
    copy: gtk::Button,
}

impl QueryPane {
    fn build() -> Self {
        let pane = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .visible(false)
            .build();
        let header = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(8)
            .margin_start(12)
            .margin_end(12)
            .margin_top(4)
            .margin_bottom(4)
            .build();
        let heading = gtk::Label::builder()
            .label(gettext("Query"))
            .xalign(0.0)
            .hexpand(true)
            .build();
        heading.add_css_class("heading");
        let copy = text_button(&gettext("_Copy"));
        copy.add_css_class("flat");
        header.append(&heading);
        header.append(&copy);

        let view = gtk::TextView::builder()
            .editable(false)
            .cursor_visible(false)
            .monospace(true)
            .wrap_mode(gtk::WrapMode::WordChar)
            .top_margin(6)
            .bottom_margin(6)
            .left_margin(12)
            .right_margin(12)
            .build();
        view.update_property(&[gtk::accessible::Property::Label(&gettext("Selected Query"))]);
        let scrolled = gtk::ScrolledWindow::builder()
            .child(&view)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .min_content_height(96)
            .max_content_height(150)
            .propagate_natural_height(true)
            .build();

        pane.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        pane.append(&header);
        pane.append(&scrolled);
        Self { pane, view, copy }
    }

    fn text(&self) -> glib::GString {
        let buffer = self.view.buffer();
        buffer.text(&buffer.start_iter(), &buffer.end_iter(), false)
    }

    /// The same text again is left alone: writing it would drop what the
    /// person selected in it.
    fn show(&self, query: &str) {
        if self.text() != query {
            self.view.buffer().set_text(query);
        }
        self.pane.set_visible(!query.is_empty());
    }
}

fn connect_buttons(inner: &Rc<Inner>, try_again: &gtk::Button, locks_try_again: &gtk::Button) {
    for button in [&inner.toolbar.refresh, try_again, locks_try_again] {
        let weak = Rc::downgrade(inner);
        button.connect_clicked(move |_| {
            if let Some(inner) = weak.upgrade() {
                inner.read(ReadKind::Asked);
            }
        });
    }
    let weak = Rc::downgrade(inner);
    inner.toolbar.view_toggle.connect_active_name_notify(move |toggle| {
        let Some(inner) = weak.upgrade() else {
            return;
        };
        let view = toggle
            .active_name()
            .map_or(ActiveView::Processes, |name| ActiveView::from_name(&name));
        inner.set_active_view(view);
    });
    for (button, action) in [
        (&inner.toolbar.cancel, ProcessAction::Cancel),
        (&inner.toolbar.terminate, ProcessAction::Terminate),
    ] {
        let weak = Rc::downgrade(inner);
        button.connect_clicked(move |_| {
            if let Some(inner) = weak.upgrade() {
                inner.request_action(action);
            }
        });
    }
    let weak = Rc::downgrade(inner);
    inner.toolbar.interval.connect_selected_notify(move |dropdown| {
        if let Some(inner) = weak.upgrade() {
            inner.state.borrow_mut().interval = RefreshInterval::from_index(dropdown.selected());
            inner.sync_timer();
        }
    });
    let weak = Rc::downgrade(inner);
    inner.query.copy.connect_clicked(move |button| {
        let Some(inner) = weak.upgrade() else {
            return;
        };
        let text = inner.query.text();
        if !text.is_empty() && crate::ui::clipboard::put_text(button, text.to_string()).is_ok() {
            a11y::announce(
                button,
                &gettext("Query copied"),
                gtk::AccessibleAnnouncementPriority::Low,
            );
        }
    });
}

fn connect_selection_and_sort(inner: &Rc<Inner>) {
    let weak = Rc::downgrade(inner);
    inner.list.selection.connect_selected_item_notify(move |selection| {
        let Some(inner) = weak.upgrade().filter(|inner| !inner.filling.get()) else {
            return;
        };
        let selected = selection
            .selected_item()
            .and_downcast::<ProcessRow>()
            .and_then(|row| row.process());
        inner.state.borrow_mut().selected = selected;
        inner.sync_query();
        inner.sync_commands();
    });
    let weak = Rc::downgrade(inner);
    inner
        .locks_list
        .selection
        .connect_selected_item_notify(move |selection| {
            let Some(inner) = weak.upgrade().filter(|inner| !inner.filling.get()) else {
                return;
            };
            let selected = selection
                .selected_item()
                .and_downcast::<LockRow>()
                .and_then(|row| row.wait());
            inner.state.borrow_mut().selected_lock = selected;
            inner.sync_query();
        });
    let Some(sorter) = inner.list.view.sorter().and_downcast::<gtk::ColumnViewSorter>() else {
        return;
    };
    let weak = Rc::downgrade(inner);
    sorter.connect_changed(move |sorter, _| {
        let Some(inner) = weak.upgrade().filter(|inner| !inner.filling.get()) else {
            return;
        };
        let order = sorter.primary_sort_column().and_then(|primary| {
            let columns = inner.list.columns.borrow();
            let (column, _) = columns.iter().find(|(_, widget)| widget == &primary)?;
            Some(ProcessOrder {
                column: *column,
                ascending: sorter.primary_sort_order() == gtk::SortType::Ascending,
            })
        });
        inner.state.borrow_mut().set_order(order);
        inner.fill_rows();
    });
}

fn connect_visibility_and_link(inner: &Rc<Inner>) {
    let weak = Rc::downgrade(inner);
    inner.root.connect_map(move |_| {
        if let Some(inner) = weak.upgrade() {
            inner.watch_window();
        }
    });
    let weak = Rc::downgrade(inner);
    inner.root.connect_unmap(move |_| {
        if let Some(inner) = weak.upgrade() {
            inner.toplevel_guard.borrow_mut().take();
            inner.change_showing(|state| state.window_visible = false);
        }
    });
    let weak = Rc::downgrade(inner);
    let watch = WatchForwarder::new(
        inner.session.link_changes(),
        move |generation: LinkGeneration| {
            if let Some(inner) = weak.upgrade() {
                inner.on_link_changed(generation);
            }
        },
        |future| {
            glib::spawn_future_local(future);
        },
    );
    inner.link_watch.replace(Some(watch));
}

fn is_seen(window: &gdk::Toplevel) -> bool {
    !window
        .state()
        .intersects(gdk::ToplevelState::MINIMIZED | gdk::ToplevelState::SUSPENDED)
}

impl Inner {
    fn watch_window(self: &Rc<Self>) {
        let window = self
            .root
            .native()
            .and_then(|native| native.surface())
            .and_downcast::<gdk::Toplevel>();
        let guard = window.as_ref().map(|window| {
            let weak = Rc::downgrade(self);
            let handler = window.connect_state_notify(move |window| {
                if let Some(inner) = weak.upgrade() {
                    inner.change_showing(|state| state.window_visible = is_seen(window));
                }
            });
            HandlerGuard::new(window, handler)
        });
        self.toplevel_guard.replace(guard);
        let visible = window.as_ref().is_none_or(is_seen);
        self.change_showing(|state| state.window_visible = visible);
    }

    /// A window says its state changed on every focus and tiling, so the
    /// timer starts over only when the tab comes into view or leaves it.
    /// Back in view, the list is as old as the tab was away.
    pub(super) fn change_showing(self: &Rc<Self>, change: impl FnOnce(&mut ProcessesState)) {
        let (before, after, refreshes) = {
            let mut state = self.state.borrow_mut();
            let before = state.is_showing();
            change(&mut state);
            (before, state.is_showing(), state.timer().is_some())
        };
        if before == after {
            return;
        }
        if refreshes {
            self.read(ReadKind::Automatic);
        }
        self.sync_timer();
    }

    fn sync_timer(self: &Rc<Self>) {
        if let Some(source) = self.timer.borrow_mut().take() {
            source.remove();
        }
        if self.shut_down.get() {
            return;
        }
        let Some(pause) = self.state.borrow().timer() else {
            return;
        };
        let weak = Rc::downgrade(self);
        let source = glib::timeout_add_local(pause, move || {
            let Some(inner) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            inner.read(ReadKind::Automatic);
            glib::ControlFlow::Continue
        });
        self.timer.replace(Some(source));
    }

    fn supports_locks(&self) -> bool {
        self.session
            .current_dialect()
            .and_then(|dialect| dialect.activity())
            .is_some_and(|activity| activity.lock_waits_sql().is_some())
    }

    fn supports_uptime(&self) -> bool {
        self.session
            .current_dialect()
            .and_then(|dialect| dialect.activity())
            .and_then(ActivityDialect::uptime_sql)
            .is_some()
    }

    pub(super) fn set_active_view(self: &Rc<Self>, view: ActiveView) {
        let target = if view == ActiveView::Locks && !self.supports_locks() {
            ActiveView::Processes
        } else {
            view
        };
        if !self.state.borrow_mut().set_active_view(target) {
            return;
        }
        self.sync_commands();
        self.present();
        self.sync_status();
        self.sync_query();
        match target {
            ActiveView::Processes => {
                if !self.state.borrow().has_list() {
                    self.read_processes(ReadKind::Asked);
                }
            }
            ActiveView::Locks => {
                let kind = if self.state.borrow().has_locks() {
                    ReadKind::Automatic
                } else {
                    ReadKind::Asked
                };
                self.read_locks(kind);
            }
        }
    }

    fn on_link_changed(self: &Rc<Self>, generation: LinkGeneration) {
        if generation <= self.last_link.get() {
            return;
        }
        self.last_link.set(generation);
        if !self.supports_locks() && self.state.borrow().active_view == ActiveView::Locks {
            self.toolbar
                .view_toggle
                .set_active_name(Some(ActiveView::Processes.name()));
            self.set_active_view(ActiveView::Processes);
        }
        if !self.supports_uptime() {
            self.state.borrow_mut().uptime_seconds = None;
            self.sync_uptime();
        }
        self.sync_server();
        self.sync_status();
        self.sync_commands();
        if self.state.borrow().read_failed() {
            self.read(ReadKind::Automatic);
        }
    }

    pub(super) fn read(self: &Rc<Self>, kind: ReadKind) {
        if self.shut_down.get() {
            return;
        }
        match self.state.borrow().active_view {
            ActiveView::Processes => self.read_processes(kind),
            ActiveView::Locks => self.read_locks(kind),
        }
        self.read_uptime();
    }

    fn read_processes(self: &Rc<Self>, kind: ReadKind) {
        let started = self.state.borrow_mut().begin_read(kind);
        if kind == ReadKind::Asked && self.state.borrow().active_view == ActiveView::Processes {
            self.present();
            self.say_status();
        }
        let Some(read) = started else {
            return;
        };
        let cancel = self.tab_cancel.child_token();
        self.read_cancel.replace(cancel.clone());
        let issued_on = self.session.link_generation();
        let session = self.session.clone();
        let work = async move { processes::server_processes(&session, &cancel).await };
        let weak = Rc::downgrade(self);
        crate::runtime::spawn_and_deliver(&self.tasks, work, move |joined| {
            if let Some(inner) = weak.upgrade() {
                let outcome = joined.unwrap_or_else(|failure| Err(OperationError::from(failure).into()));
                inner.landed(read, issued_on, outcome);
            }
        });
    }

    fn read_locks(self: &Rc<Self>, kind: ReadKind) {
        if !self.supports_locks() {
            return;
        }
        let started = self.state.borrow_mut().begin_locks_read(kind);
        if kind == ReadKind::Asked && self.state.borrow().active_view == ActiveView::Locks {
            self.present();
            self.say_status();
        }
        let Some(read) = started else {
            return;
        };
        let cancel = self.tab_cancel.child_token();
        let issued_on = self.session.link_generation();
        let session = self.session.clone();
        let work = async move { processes::server_lock_waits(&session, &cancel).await };
        let weak = Rc::downgrade(self);
        crate::runtime::spawn_and_deliver(&self.tasks, work, move |joined| {
            if let Some(inner) = weak.upgrade() {
                let outcome = joined.unwrap_or_else(|failure| Err(OperationError::from(failure).into()));
                inner.landed_locks(read, issued_on, outcome);
            }
        });
    }

    fn read_uptime(self: &Rc<Self>) {
        if self.shut_down.get() || !self.supports_uptime() || self.uptime_reading.replace(true) {
            return;
        }
        let cancel = self.tab_cancel.child_token();
        let session = self.session.clone();
        let work = async move { processes::server_uptime_seconds(&session, &cancel).await };
        let weak = Rc::downgrade(self);
        crate::runtime::spawn_and_deliver(&self.tasks, work, move |joined| {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            inner.uptime_reading.set(false);
            if inner.shut_down.get() {
                return;
            }
            if let Ok(Ok(Some(seconds))) = joined {
                inner.state.borrow_mut().uptime_seconds = Some(seconds);
                inner.sync_uptime();
            }
        });
    }

    fn landed(self: &Rc<Self>, read: u64, issued_on: LinkGeneration, outcome: Result<ProcessList, ProcessError>) {
        if self.shut_down.get() {
            return;
        }
        let Some(kind) = self.state.borrow_mut().finish_read(read) else {
            return;
        };
        let failed = outcome.is_err();
        self.apply(outcome);
        if kind == ReadKind::Asked && self.state.borrow().active_view == ActiveView::Processes {
            self.say_status();
        }
        // A read that failed after its link was already replaced would
        // wait for a reconnect that has come and gone.
        if failed
            && self.session.link_generation() > issued_on
            && self.state.borrow().active_view == ActiveView::Processes
        {
            self.read_processes(ReadKind::Automatic);
        }
    }

    fn landed_locks(
        self: &Rc<Self>,
        read: u64,
        issued_on: LinkGeneration,
        outcome: Result<Option<Vec<LockWait>>, ProcessError>,
    ) {
        if self.shut_down.get() {
            return;
        }
        let Some(kind) = self.state.borrow_mut().finish_locks_read(read) else {
            return;
        };
        let failed = outcome.is_err();
        match outcome {
            Ok(waits) => {
                self.state.borrow_mut().apply_locks(waits.unwrap_or_default());
                self.fill_lock_rows();
            }
            Err(error) => self.state.borrow_mut().fail_locks_read(error),
        }
        if self.state.borrow().active_view == ActiveView::Locks {
            self.present();
            self.sync_status();
            self.sync_query();
            if kind == ReadKind::Asked {
                self.say_status();
            }
        }
        if failed && self.session.link_generation() > issued_on && self.state.borrow().active_view == ActiveView::Locks
        {
            self.read_locks(ReadKind::Automatic);
        }
    }

    fn apply(&self, outcome: Result<ProcessList, ProcessError>) {
        match outcome {
            Ok(list) => {
                let over = self.state.borrow_mut().apply_list(list);
                self.sync_columns();
                self.fill_rows();
                if self.state.borrow().active_view == ActiveView::Processes {
                    self.sync_query();
                }
                if let Some(over) = over {
                    self.toast(wording::over(&over));
                }
            }
            Err(error) => self.state.borrow_mut().fail_read(error),
        }
        if self.state.borrow().active_view == ActiveView::Processes {
            self.present();
            self.sync_status();
        }
        self.sync_commands();
    }

    /// Show the page and the banners for where the active view's reads stand.
    fn present(&self) {
        let (active_view, presentation, empty, hides_details) = {
            let state = self.state.borrow();
            match state.active_view {
                ActiveView::Processes => (
                    ActiveView::Processes,
                    state.presentation(),
                    state.rows.is_empty(),
                    state.hides_details(),
                ),
                ActiveView::Locks => (
                    ActiveView::Locks,
                    state.locks_presentation(),
                    state.locks.is_empty(),
                    false,
                ),
            }
        };
        let page = match (active_view, &presentation.page) {
            (ActiveView::Processes, ContentPage::Spinner) => LOADING,
            (ActiveView::Processes, ContentPage::Content) if empty => EMPTY,
            (ActiveView::Processes, ContentPage::Content) => TABLE,
            (ActiveView::Processes, ContentPage::Error(failure)) => {
                self.error
                    .set_description(Some(&glib::markup_escape_text(&failure.message())));
                ERROR
            }
            (ActiveView::Locks, ContentPage::Spinner) => LOCKS_LOADING,
            (ActiveView::Locks, ContentPage::Content) if empty => LOCKS_EMPTY,
            (ActiveView::Locks, ContentPage::Content) => LOCKS_TABLE,
            (ActiveView::Locks, ContentPage::Error(failure)) => {
                self.locks_error
                    .set_description(Some(&glib::markup_escape_text(&failure.message())));
                LOCKS_ERROR
            }
        };
        if self.stack.visible_child_name().as_deref() != Some(page) {
            a11y::pass_focus(&self.stack, &self.toolbar.refresh);
            self.stack.set_visible_child_name(page);
        }
        match active_view {
            ActiveView::Processes => {
                self.stale.show(presentation.stale.as_ref());
                self.locks_stale.show(None);
            }
            ActiveView::Locks => {
                self.stale.show(None);
                self.locks_stale.show(presentation.stale.as_ref());
            }
        }
        if hides_details {
            let postgres = self
                .session
                .current_dialect()
                .is_some_and(|dialect| dialect.grammar() == SqlGrammar::PostgreSql);
            self.hidden_details.set_title(&wording::hidden_details(postgres));
        }
        self.hidden_details.set_revealed(hides_details && page == TABLE);
    }

    fn status_text(&self) -> String {
        let state = self.state.borrow();
        match state.active_view {
            ActiveView::Processes => {
                if state.is_reading_for_the_person() {
                    gettext("Reading…")
                } else if state.has_list() {
                    wording::count(state.rows.len(), self.session.read_only())
                } else {
                    String::new()
                }
            }
            ActiveView::Locks => {
                if state.is_reading_locks_for_the_person() {
                    gettext("Reading…")
                } else if state.has_locks() {
                    wording::lock_count(state.locks.len())
                } else {
                    String::new()
                }
            }
        }
    }

    fn sync_status(&self) {
        self.toolbar.status.set_label(&self.status_text());
    }

    /// For a read the person asked for. One on the timer would have a
    /// screen reader talk every few seconds.
    fn say_status(&self) {
        let text = self.status_text();
        self.toolbar.status.set_label("");
        a11y::show_status(&self.toolbar.status, &text);
    }

    fn sync_server(&self) {
        self.toolbar.server.set_label(&wording::server(&self.session));
        self.toolbar.view_toggle.set_visible(self.supports_locks());
    }

    fn sync_uptime(&self) {
        match self.state.borrow().uptime_seconds {
            Some(seconds) => {
                self.toolbar.uptime.set_label(&uptime_text(seconds));
                self.toolbar.uptime.set_visible(true);
            }
            None => {
                self.toolbar.uptime.set_label("");
                self.toolbar.uptime.set_visible(false);
            }
        }
    }

    fn sync_columns(&self) {
        let wanted = self.state.borrow().columns.clone();
        if self
            .list
            .columns
            .borrow()
            .iter()
            .map(|(column, _)| column)
            .eq(wanted.iter())
        {
            return;
        }
        self.filling.set(true);
        self.state.borrow_mut().set_order(None);
        for (_, widget) in self.list.columns.take() {
            self.list.view.remove_column(&widget);
        }
        let columns: Vec<_> = wanted
            .into_iter()
            .map(|column| (column, build_column(column)))
            .collect();
        for (_, widget) in &columns {
            self.list.view.append_column(widget);
        }
        self.list.columns.replace(columns);
        self.filling.set(false);
    }

    /// Write the sessions into the rows that already show them, and put
    /// the rows in order.
    fn fill_rows(&self) {
        let (processes, selected) = {
            let state = self.state.borrow();
            (state.rows.clone(), state.selected_index())
        };
        let store = &self.list.store;
        let mut held: HashMap<(i64, Option<String>), ProcessRow> = (0..store.n_items())
            .filter_map(|at| store.item(at).and_downcast::<ProcessRow>())
            .filter_map(|row| row.process().map(|process| ((process.id, process.session_key), row)))
            .collect();
        let rows: Vec<ProcessRow> = processes
            .into_iter()
            .map(
                |process| match held.remove(&(process.id, process.session_key.clone())) {
                    Some(row) => {
                        row.show(process);
                        row
                    }
                    None => ProcessRow::new(process),
                },
            )
            .collect();
        self.filling.set(true);
        crate::ui::store_sync::reorder(store, &rows);
        let selected = selected
            .and_then(|at| u32::try_from(at).ok())
            .unwrap_or(gtk::INVALID_LIST_POSITION);
        self.list.selection.set_selected(selected);
        self.filling.set(false);
    }

    /// Write the lock waits into the rows that already show them, and put
    /// the rows in order.
    fn fill_lock_rows(&self) {
        let (waits, selected) = {
            let state = self.state.borrow();
            (state.locks.clone(), state.selected_lock_index())
        };
        let store = &self.locks_list.store;
        let mut held: HashMap<LockKey, VecDeque<LockRow>> = HashMap::new();
        for at in 0..store.n_items() {
            if let Some(row) = store.item(at).and_downcast::<LockRow>()
                && let Some(wait) = row.wait()
            {
                held.entry(lock_key(&wait)).or_default().push_back(row);
            }
        }
        let rows: Vec<LockRow> = waits
            .into_iter()
            .map(
                |wait| match held.get_mut(&lock_key(&wait)).and_then(VecDeque::pop_front) {
                    Some(row) => {
                        row.show(wait);
                        row
                    }
                    None => LockRow::new(wait),
                },
            )
            .collect();
        self.filling.set(true);
        crate::ui::store_sync::reorder(store, &rows);
        let selected = selected
            .and_then(|at| u32::try_from(at).ok())
            .unwrap_or(gtk::INVALID_LIST_POSITION);
        self.locks_list.selection.set_selected(selected);
        self.filling.set(false);
    }

    fn sync_query(&self) {
        let query = {
            let state = self.state.borrow();
            match state.active_view {
                ActiveView::Processes => state.selected.as_ref().and_then(|process| process.query.clone()),
                ActiveView::Locks => state.selected_lock.as_ref().and_then(|wait| wait.query.clone()),
            }
        };
        let query = query.unwrap_or_default();
        if query.is_empty() {
            self.move_focus_from(&self.query.pane);
        }
        self.query.show(&query);
    }

    fn sync_commands(&self) {
        let offered = server_process_actions(&self.session);
        let (level, read_only) = (self.session.safe_mode(), self.session.read_only());
        let (acting, in_processes) = {
            let state = self.state.borrow();
            (state.acting, state.active_view == ActiveView::Processes)
        };
        for (action, button) in [
            (ProcessAction::Cancel, &self.toolbar.cancel),
            (ProcessAction::Terminate, &self.toolbar.terminate),
        ] {
            let refused = self
                .state
                .borrow()
                .refusal(action, process_gate(level, read_only, action));
            let shown = in_processes && offered.contains(&action);
            if !shown || acting || refused.is_some() {
                self.move_focus_from(button);
            }
            button.set_visible(shown);
            a11y::offer(button, refused.map(wording::refusal).as_deref());
            if acting || !in_processes {
                button.set_sensitive(false);
            }
        }
    }

    /// Before `widget` turns off or hides: GTK would drop the keyboard
    /// focus. An empty list is about to leave the screen.
    fn move_focus_from(&self, widget: &impl IsA<gtk::Widget>) {
        let (view, has_rows) = match self.state.borrow().active_view {
            ActiveView::Processes => (&self.list.view, self.list.store.n_items() > 0),
            ActiveView::Locks => (&self.locks_list.view, self.locks_list.store.n_items() > 0),
        };
        match view.is_mapped() && has_rows {
            true => a11y::pass_focus(widget, view),
            false => a11y::pass_focus(widget, &self.toolbar.refresh),
        };
    }

    fn request_action(self: &Rc<Self>, action: ProcessAction) {
        let Some(process) = self.state.borrow().selected.clone() else {
            return;
        };
        let plan = match processes::plan_process_action(self.session.clone(), action, process.clone()) {
            Ok(plan) => plan,
            Err(error) => {
                self.alert(wording::failed(action, process.id, &error));
                return;
            }
        };
        if !self.state.borrow_mut().begin_action() {
            return;
        }
        self.read_cancel.borrow().cancel();
        self.present();
        self.sync_status();
        self.sync_commands();
        let inner = self.clone();
        glib::spawn_future_local(async move {
            inner.act(action, process, plan).await;
            inner.state.borrow_mut().finish_action();
            if !inner.shut_down.get() {
                inner.sync_commands();
            }
        });
    }

    async fn act(&self, action: ProcessAction, process: ServerProcess, plan: ProcessActionPlan) {
        let asks = plan.gate() == ProcessGate::Confirm;
        if asks {
            let question = wording::question(&self.connection_name, action, &process, plan.statement());
            if !confirm_until(self.root.upcast_ref(), &question, &self.tab_cancel).await {
                return;
            }
        }
        let outcome = match plan.prepare(asks) {
            Ok(step) => {
                let cancel = self.tab_cancel.child_token();
                self.tasks
                    .spawn_task(async move { step.run(&cancel).await })
                    .await
                    .unwrap_or_else(|failure| Ok(ProcessOutcome::Unknown(OperationError::from(failure).into())))
            }
            Err(error) => Err(error),
        };
        if self.shut_down.get() {
            return;
        }
        match outcome {
            Ok(ProcessOutcome::Done) => {
                self.state.borrow_mut().awaited = Some(Awaited { action, process });
                self.read_until_over().await;
                return;
            }
            Ok(ProcessOutcome::Changed) => self.toast(wording::too_late(action, process.id)),
            Ok(ProcessOutcome::Unknown(error)) => self.alert(wording::unanswered(action, process.id, &error)),
            Ok(ProcessOutcome::Failed(error)) | Err(error) => self.alert(wording::failed(action, process.id, &error)),
        }
        // Also for a Refresh pressed meanwhile, which waited for this read.
        self.read_after_action().await;
    }

    /// Past these reads the list on the timer says when it is over: a
    /// long transaction takes time to roll back.
    async fn read_until_over(&self) {
        for read in 0..ENDING_READS {
            if read > 0 {
                glib::timeout_future(ENDING_PAUSE).await;
            }
            if !self.read_after_action().await || self.state.borrow().awaited.is_none() {
                return;
            }
        }
        let awaited = self.state.borrow().awaited.clone();
        if let Some(awaited) = awaited {
            self.toast(wording::not_over_yet(&awaited));
        }
    }

    /// Whether a list landed.
    async fn read_after_action(&self) -> bool {
        if self.shut_down.get() {
            return false;
        }
        let session = self.session.clone();
        let cancel = self.tab_cancel.child_token();
        let outcome = self
            .tasks
            .spawn_task(async move { processes::server_processes(&session, &cancel).await })
            .await
            .unwrap_or_else(|failure| Err(OperationError::from(failure).into()));
        if self.shut_down.get() {
            return false;
        }
        let landed = outcome.is_ok();
        self.apply(outcome);
        landed
    }

    fn toast(&self, text: String) {
        self.emit(ProcessesTabEvent::Toast(text));
    }

    fn alert(&self, (title, body): (String, String)) {
        self.emit(ProcessesTabEvent::Alert { title, body });
    }

    fn emit(&self, event: ProcessesTabEvent) {
        if let Some(events) = self.events.borrow().as_ref() {
            events(event);
        }
    }
}
