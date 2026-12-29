//! The tab's widgets, its timer and its reads.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use gtk4::{self as gtk, gdk, gio, glib, prelude::*};
use libadwaita as adw;
use tablepro_core::admin::{ProcessAction, ProcessColumn, ProcessList, ServerProcess};
use tablepro_core::sql_syntax::SqlGrammar;
use tablepro_session::processes::{
    self, ProcessActionPlan, ProcessError, ProcessGate, ProcessOutcome, process_gate, server_process_actions,
};
use tablepro_session::runtime::{Tasks, WatchForwarder};
use tablepro_session::{LinkGeneration, OperationError, Session};
use tokio_util::sync::CancellationToken;

use super::list_cells::row_names;
use super::locks::LocksView;
use super::process_row::{ProcessRow, process_column};
use super::{Awaited, ENDING_PAUSE, ENDING_READS, ProcessOrder, ProcessesState, ReadKind, RefreshInterval, wording};
use crate::i18n::gettext;
use crate::ui::a11y;
use crate::ui::handler_guard::HandlerGuard;
use crate::ui::tab_load::{ContentPage, StaleBanner};
use crate::ui::write_confirmation::confirm_until;

pub(super) const LOADING: &str = "loading";
pub(super) const TABLE: &str = "table";
pub(super) const EMPTY: &str = "empty";
pub(super) const ERROR: &str = "error";

const PROCESSES: &str = "processes";
pub(super) const LOCKS: &str = "locks";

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
    pub(super) views: adw::ViewStack,
    pub(super) locks: Rc<LocksView>,
    pub(super) hidden_details: adw::Banner,
    stale: StaleBanner,
    pub(super) stack: gtk::Stack,
    pub(super) error: adw::StatusPage,
    pub(super) list: List,
    pub(super) query: QueryPane,
    pub(super) state: RefCell<ProcessesState>,
    /// When the server started, where it says so.
    started: Cell<Option<SystemTime>>,
    pub(super) timer: RefCell<Option<glib::SourceId>>,
    /// Ends the read under way, which an action starting makes old.
    read_cancel: RefCell<CancellationToken>,
    tab_cancel: CancellationToken,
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
        let views = adw::ViewStack::builder().vhomogeneous(false).build();
        let toolbar = Toolbar::build(&views);
        let hidden_details = adw::Banner::builder().use_markup(false).build();
        let stale_banner = adw::Banner::new(&gettext("The sessions could not be read again."));
        let list = List::build();
        let (error, try_again) = error_page(&gettext("Could Not Read the Sessions"));
        let stack = gtk::Stack::builder().vexpand(true).hexpand(true).build();
        let loading = crate::ui::loading_page::loading_page(&gettext("Loading Sessions"));
        stack.add_named(&loading, Some(LOADING));
        stack.add_named(&list.scrolled, Some(TABLE));
        stack.add_named(&empty_page(), Some(EMPTY));
        stack.add_named(&error, Some(ERROR));
        let query = QueryPane::build();

        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        body.append(&hidden_details);
        body.append(&stale_banner);
        body.append(&stack);
        body.append(&query.pane);
        root.append(&toolbar.bar);
        root.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        root.append(&views);

        let link = init.session.link_generation();
        let tab_cancel = CancellationToken::new();
        let inner = Rc::new_cyclic(|this: &std::rc::Weak<Inner>| {
            let tab = this.clone();
            let locks = LocksView::new(
                init.session.clone(),
                init.tasks.clone(),
                tab_cancel.clone(),
                toolbar.refresh.clone(),
                move |say| {
                    if let Some(inner) = tab.upgrade() {
                        inner.locks_changed(say);
                    }
                },
            );
            for (name, title, child) in [
                (PROCESSES, gettext("_Processes"), &body),
                (LOCKS, gettext("_Locks"), &locks.root),
            ] {
                views
                    .add_titled(&scrolled_when_short(child), Some(name), &title)
                    .set_use_underline(true);
            }
            let this = this.clone();
            let stale = StaleBanner::new(stale_banner, move || {
                if let Some(inner) = this.upgrade() {
                    inner.read(ReadKind::Asked);
                }
            });
            Inner {
                session: init.session,
                connection_name: init.connection_name,
                tasks: init.tasks,
                root,
                toolbar,
                views,
                locks,
                hidden_details,
                stale,
                stack,
                error,
                list,
                query,
                state: RefCell::new(ProcessesState::new(RefreshInterval::default())),
                started: Cell::new(None),
                timer: RefCell::new(None),
                read_cancel: RefCell::new(CancellationToken::new()),
                tab_cancel,
                shut_down: Cell::new(false),
                filling: Cell::new(false),
                events: RefCell::new(None),
                last_link: Cell::new(link),
                toplevel_guard: RefCell::new(None),
                link_watch: RefCell::new(None),
            }
        });

        connect_buttons(&inner, &try_again);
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
        crate::ui::text_view_teardown::release(&inner.locks.query.view);
    }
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
    pub(super) switcher: adw::InlineViewSwitcher,
    pub(super) status: gtk::Label,
    pub(super) cancel: gtk::Button,
    pub(super) terminate: gtk::Button,
    pub(super) refresh: gtk::Button,
    pub(super) interval: gtk::DropDown,
}

impl Toolbar {
    /// The actions go below the rest in a tab too narrow for one line.
    fn build(views: &adw::ViewStack) -> Self {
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
        let uptime = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .visible(false)
            .build();
        uptime.add_css_class("dimmed");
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

        let switcher = adw::InlineViewSwitcher::builder()
            .stack(views)
            .display_mode(adw::InlineViewSwitcherDisplayMode::Labels)
            .valign(gtk::Align::Center)
            .build();

        let cancel = text_button(&gettext("Stop _Query"));
        let terminate = text_button(&gettext("Terminate _Session"));
        let actions = adw::WrapBox::builder().child_spacing(6).line_spacing(6).build();
        actions.append(&cancel);
        actions.append(&terminate);

        bar.append(&about);
        bar.append(&switcher);
        bar.append(&actions);
        Self {
            bar,
            server,
            uptime,
            switcher,
            status,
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
        let (scrolled, view, selection) = list_view(&store, &row_names::<ProcessRow>(), &gettext("Sessions"));
        Self {
            scrolled,
            view,
            store,
            selection,
            columns: RefCell::new(Vec::new()),
        }
    }
}

pub(super) fn list_view(
    store: &gio::ListStore,
    rows: &gtk::SignalListItemFactory,
    label: &str,
) -> (gtk::ScrolledWindow, gtk::ColumnView, gtk::SingleSelection) {
    let selection = gtk::SingleSelection::builder()
        .model(store)
        .autoselect(false)
        .can_unselect(true)
        .build();
    let view = gtk::ColumnView::builder()
        .model(&selection)
        .row_factory(rows)
        .show_row_separators(true)
        .reorderable(false)
        .build();
    view.update_property(&[gtk::accessible::Property::Label(label)]);
    let scrolled = gtk::ScrolledWindow::builder()
        .child(&view)
        .vexpand(true)
        .hexpand(true)
        .min_content_height(96)
        .build();
    (scrolled, view, selection)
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

pub(super) fn error_page(title: &str) -> (adw::StatusPage, gtk::Button) {
    let try_again = text_button(&gettext("_Try Again"));
    try_again.set_halign(gtk::Align::Center);
    try_again.add_css_class("pill");
    let page = adw::StatusPage::builder()
        .icon_name(crate::ui::icons::DIALOG_ERROR)
        .title(title)
        .child(&try_again)
        .build();
    (page, try_again)
}

pub(super) struct QueryPane {
    pub(super) pane: gtk::Box,
    pub(super) view: gtk::TextView,
}

impl QueryPane {
    pub(super) fn build() -> Self {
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
        let shown = view.downgrade();
        copy.connect_clicked(move |button| {
            let text = shown.upgrade().map(|view| text_of(&view)).unwrap_or_default();
            if !text.is_empty() && crate::ui::clipboard::put_text(button, text.to_string()).is_ok() {
                a11y::announce(
                    button,
                    &gettext("Query copied"),
                    gtk::AccessibleAnnouncementPriority::Low,
                );
            }
        });
        Self { pane, view }
    }

    /// The same text again is left alone: writing it would drop what the
    /// person selected in it.
    pub(super) fn show(&self, query: &str) {
        if text_of(&self.view) != query {
            self.view.buffer().set_text(query);
        }
        self.pane.set_visible(!query.is_empty());
    }
}

fn text_of(view: &gtk::TextView) -> glib::GString {
    let buffer = view.buffer();
    buffer.text(&buffer.start_iter(), &buffer.end_iter(), false)
}

fn connect_buttons(inner: &Rc<Inner>, try_again: &gtk::Button) {
    for button in [&inner.toolbar.refresh, try_again] {
        let weak = Rc::downgrade(inner);
        button.connect_clicked(move |_| {
            if let Some(inner) = weak.upgrade() {
                inner.read(ReadKind::Asked);
            }
        });
    }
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
    inner.views.connect_visible_child_notify(move |_| {
        if let Some(inner) = weak.upgrade() {
            inner.sync_commands();
            inner.sync_status();
            if !inner.shows_locks() {
                inner.read(ReadKind::Automatic);
            }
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

    fn on_link_changed(self: &Rc<Self>, generation: LinkGeneration) {
        if generation <= self.last_link.get() {
            return;
        }
        self.last_link.set(generation);
        self.started.set(None);
        self.sync_server();
        self.read_uptime();
        self.sync_status();
        self.sync_commands();
        let failed = match self.shows_locks() {
            true => self.locks.read_failed(),
            false => self.state.borrow().read_failed(),
        };
        if failed {
            self.read(ReadKind::Automatic);
        }
    }

    fn shows_locks(&self) -> bool {
        self.views.visible_child_name().as_deref() == Some(LOCKS)
    }

    fn locks_changed(&self, say: bool) {
        match say {
            true => self.say_status(),
            false => self.sync_status(),
        }
    }

    /// Asked with the reads the person asks for: the label counts on by
    /// itself. A server that does not say shows no uptime, and no error.
    fn read_uptime(self: &Rc<Self>) {
        let session = self.session.clone();
        let cancel = self.tab_cancel.child_token();
        let work = async move { processes::server_uptime_seconds(&session, &cancel).await };
        let weak = Rc::downgrade(self);
        crate::runtime::spawn_and_deliver(&self.tasks, work, move |joined| {
            let (Some(inner), Ok(Ok(Some(seconds)))) = (weak.upgrade(), joined) else {
                return;
            };
            let up = Duration::from_secs(u64::try_from(seconds).unwrap_or(0));
            inner.started.set(SystemTime::now().checked_sub(up));
            inner.sync_status();
        });
    }

    pub(super) fn read(self: &Rc<Self>, kind: ReadKind) {
        if self.shut_down.get() {
            return;
        }
        if kind == ReadKind::Asked {
            self.read_uptime();
        }
        if self.shows_locks() {
            self.locks.read(kind);
            return;
        }
        let started = self.state.borrow_mut().begin_read(kind);
        if kind == ReadKind::Asked {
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

    fn landed(self: &Rc<Self>, read: u64, issued_on: LinkGeneration, outcome: Result<ProcessList, ProcessError>) {
        if self.shut_down.get() {
            return;
        }
        let Some(kind) = self.state.borrow_mut().finish_read(read) else {
            return;
        };
        let failed = outcome.is_err();
        self.apply(outcome);
        if kind == ReadKind::Asked {
            self.say_status();
        }
        // A read that failed after its link was already replaced would
        // wait for a reconnect that has come and gone.
        if failed && self.session.link_generation() > issued_on {
            self.read(ReadKind::Automatic);
        }
    }

    fn apply(&self, outcome: Result<ProcessList, ProcessError>) {
        match outcome {
            Ok(list) => {
                let over = self.state.borrow_mut().apply_list(list);
                self.sync_columns();
                self.fill_rows();
                self.sync_query();
                if let Some(over) = over {
                    self.toast(wording::over(&over));
                }
            }
            Err(error) => self.state.borrow_mut().fail_read(error),
        }
        self.present();
        self.sync_status();
        self.sync_commands();
    }

    /// Show the page and the banners for where the reads stand.
    fn present(&self) {
        let (presentation, empty, hides_details) = {
            let state = self.state.borrow();
            (state.presentation(), state.rows.is_empty(), state.hides_details())
        };
        let page = match &presentation.page {
            ContentPage::Spinner => LOADING,
            ContentPage::Content if empty => EMPTY,
            ContentPage::Content => TABLE,
            ContentPage::Error(failure) => {
                self.error
                    .set_description(Some(&glib::markup_escape_text(&failure.message())));
                ERROR
            }
        };
        if self.stack.visible_child_name().as_deref() != Some(page) {
            a11y::pass_focus(&self.stack, &self.toolbar.refresh);
            self.stack.set_visible_child_name(page);
        }
        self.stale.show(presentation.stale.as_ref());
        if hides_details {
            let postgres = self
                .session
                .current_dialect()
                .is_some_and(|dialect| dialect.grammar() == SqlGrammar::PostgreSql)
                && !self
                    .session
                    .server_info()
                    .is_some_and(|info| info.product.starts_with("CockroachDB"));
            self.hidden_details.set_title(&wording::hidden_details(postgres));
        }
        self.hidden_details.set_revealed(hides_details && page == TABLE);
    }

    fn status_text(&self) -> String {
        if self.shows_locks() {
            return self.locks.status_text();
        }
        let state = self.state.borrow();
        if state.is_reading_for_the_person() {
            gettext("Reading…")
        } else if state.has_list() {
            wording::count(state.rows.len(), self.session.read_only())
        } else {
            String::new()
        }
    }

    fn sync_status(&self) {
        self.toolbar.status.set_label(&self.status_text());
        let up = self
            .started
            .get()
            .map(|started| wording::uptime(started.elapsed().unwrap_or_default().as_secs()));
        self.toolbar.uptime.set_label(up.as_deref().unwrap_or_default());
        self.toolbar.uptime.set_visible(up.is_some());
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
        let says_locks = self.session.current_dialect().is_some_and(|dialect| {
            dialect
                .activity()
                .is_some_and(|activity| activity.lock_waits_sql().is_some())
        });
        self.toolbar.switcher.set_visible(says_locks);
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
            .map(|column| (column, process_column(column)))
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
        let mut held: HashMap<(String, Option<String>), ProcessRow> = (0..store.n_items())
            .filter_map(|at| store.item(at).and_downcast::<ProcessRow>())
            .filter_map(|row| row.process().map(|process| ((process.id, process.session_key), row)))
            .collect();
        let rows: Vec<ProcessRow> = processes
            .into_iter()
            .map(
                |process| match held.remove(&(process.id.clone(), process.session_key.clone())) {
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

    fn sync_query(&self) {
        let query = self
            .state
            .borrow()
            .selected
            .as_ref()
            .and_then(|process| process.query.clone());
        let query = query.unwrap_or_default();
        if query.is_empty() {
            self.move_focus_from(&self.query.pane);
        }
        self.query.show(&query);
    }

    fn sync_commands(&self) {
        let offered = server_process_actions(&self.session);
        let (level, read_only) = (self.session.safe_mode(), self.session.read_only());
        let acting = self.state.borrow().acting;
        for (action, button) in [
            (ProcessAction::Cancel, &self.toolbar.cancel),
            (ProcessAction::Terminate, &self.toolbar.terminate),
        ] {
            let refused = self
                .state
                .borrow()
                .refusal(action, process_gate(level, read_only, action));
            let shown = !self.shows_locks() && offered.contains(&action);
            if !shown || acting || refused.is_some() {
                self.move_focus_from(button);
            }
            button.set_visible(shown);
            a11y::offer(button, refused.map(wording::refusal).as_deref());
            if acting {
                button.set_sensitive(false);
            }
        }
    }

    /// Before `widget` turns off or hides: GTK would drop the keyboard
    /// focus. An empty list is about to leave the screen.
    fn move_focus_from(&self, widget: &impl IsA<gtk::Widget>) {
        match self.list.view.is_mapped() && self.list.store.n_items() > 0 {
            true => a11y::pass_focus(widget, &self.list.view),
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
                self.alert(wording::failed(action, &process.id, &error));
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
            Ok(ProcessOutcome::Changed) => self.toast(wording::too_late(action, &process.id)),
            Ok(ProcessOutcome::Unknown(error)) => self.alert(wording::unanswered(action, &process.id, &error)),
            Ok(ProcessOutcome::Failed(error)) | Err(error) => self.alert(wording::failed(action, &process.id, &error)),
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
