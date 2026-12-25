//! GTK4/libadwaita view for the Server Processes tab.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;

use gtk4::subclass::prelude::*;
use gtk4::{self as gtk, gdk, gio, glib, prelude::*};
use libadwaita as adw;
use tablepro_core::admin::{ProcessAction, ProcessColumn, ProcessList, ServerProcess};
use tablepro_session::processes::{
    self, ProcessActionPlan, ProcessError, ProcessGate, ProcessOutcome, process_gate, server_process_actions,
};
use tablepro_session::runtime::{Tasks, WatchForwarder};
use tablepro_session::{LinkGeneration, Session};
use tokio_util::sync::CancellationToken;

use super::{ENDING_PAUSE, ProcessOrder, ProcessesState, RefreshInterval, cell_text, column_title, is_numeric_column};
use crate::i18n::{gettext, gettext_f};
use crate::ui::handler_guard::HandlerGuard;
use crate::ui::write_confirmation::{WriteConfirmation, confirm_until};

const LOADING: &str = "loading";
const TABLE: &str = "table";
const EMPTY: &str = "empty";

mod row_imp {
    use super::*;

    #[derive(Default)]
    pub(super) struct ProcessRowObject {
        pub(super) process: RefCell<Option<ServerProcess>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ProcessRowObject {
        const NAME: &'static str = "TableProProcessRow";
        type Type = ProcessRowObjectWrapper;
    }

    impl ObjectImpl for ProcessRowObject {}
}

glib::wrapper! {
    struct ProcessRowObjectWrapper(ObjectSubclass<row_imp::ProcessRowObject>);
}

impl ProcessRowObjectWrapper {
    fn new(process: ServerProcess) -> Self {
        let obj: Self = glib::Object::new();
        obj.imp().process.replace(Some(process));
        obj
    }

    fn process(&self) -> Option<ServerProcess> {
        self.imp().process.borrow().clone()
    }
}

pub(crate) struct ProcessesTabInit {
    pub session: Arc<Session>,
    pub connection_name: String,
    pub tasks: Tasks,
}

#[derive(Clone)]
pub(crate) struct ProcessesTab {
    inner: Rc<Inner>,
}

struct ToolbarParts {
    bar: gtk::Box,
    server_label: gtk::Label,
    status_label: gtk::Label,
    cancel_button: gtk::Button,
    terminate_button: gtk::Button,
    refresh_button: gtk::Button,
    interval_dropdown: gtk::DropDown,
}

struct QueryParts {
    panel: gtk::Box,
    view: gtk::TextView,
    copy_button: gtk::Button,
}

struct Inner {
    session: Arc<Session>,
    connection_name: String,
    tasks: Tasks,
    root: gtk::Box,
    server_label: gtk::Label,
    status_label: gtk::Label,
    cancel_button: gtk::Button,
    terminate_button: gtk::Button,
    refresh_button: gtk::Button,
    interval_dropdown: gtk::DropDown,
    notice_banner: adw::Banner,
    failure_banner: adw::Banner,
    stack: gtk::Stack,
    column_view: gtk::ColumnView,
    store: gio::ListStore,
    selection: gtk::SingleSelection,
    columns: RefCell<Vec<(ProcessColumn, gtk::ColumnViewColumn)>>,
    query_panel: gtk::Box,
    query_view: gtk::TextView,
    copy_button: gtk::Button,
    state: RefCell<ProcessesState>,
    timer: RefCell<Option<glib::SourceId>>,
    tab_cancel: CancellationToken,
    shut_down: Cell<bool>,
    updating_ui: Cell<bool>,
    rebuilding_columns: Cell<bool>,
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
        let toolbar = build_toolbar();
        let notice_banner = build_notice_banner();
        let failure_banner = build_failure_banner();
        let (stack, column_view, store, selection, empty_refresh) = build_body();
        let query = build_query_panel();

        root.append(&toolbar.bar);
        root.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        root.append(&notice_banner);
        root.append(&failure_banner);
        root.append(&stack);
        root.append(&query.panel);

        let initial_link = init.session.link_generation();
        let inner = Rc::new(Inner {
            session: init.session,
            connection_name: init.connection_name,
            tasks: init.tasks,
            root,
            server_label: toolbar.server_label,
            status_label: toolbar.status_label,
            cancel_button: toolbar.cancel_button,
            terminate_button: toolbar.terminate_button,
            refresh_button: toolbar.refresh_button,
            interval_dropdown: toolbar.interval_dropdown,
            notice_banner,
            failure_banner,
            stack,
            column_view,
            store,
            selection,
            columns: RefCell::new(Vec::new()),
            query_panel: query.panel,
            query_view: query.view,
            copy_button: query.copy_button,
            state: RefCell::new(ProcessesState::new(RefreshInterval::default())),
            timer: RefCell::new(None),
            tab_cancel: CancellationToken::new(),
            shut_down: Cell::new(false),
            updating_ui: Cell::new(false),
            rebuilding_columns: Cell::new(false),
            last_link: Cell::new(initial_link),
            toplevel_guard: RefCell::new(None),
            link_watch: RefCell::new(None),
        });

        connect_signals(&inner, &empty_refresh);
        inner.sync_server_info();
        inner.sync_commands();
        inner.read(false);
        Self { inner }
    }

    pub(crate) fn widget(&self) -> &gtk::Box {
        &self.inner.root
    }

    pub(crate) fn refresh(&self) {
        self.inner.read(false);
    }

    pub(crate) fn refresh_commands(&self) {
        self.inner.sync_server_info();
        self.inner.sync_commands();
    }

    pub(crate) fn set_selected(&self, selected: bool) {
        self.inner.state.borrow_mut().tab_selected = selected;
        self.inner.sync_timer();
    }

    pub(crate) fn shutdown(&self) {
        if self.inner.shut_down.replace(true) {
            return;
        }
        self.inner.tab_cancel.cancel();
        self.inner.stop_timer();
        self.inner.toplevel_guard.borrow_mut().take();
        self.inner.link_watch.borrow_mut().take();
        crate::ui::text_view_teardown::release(&self.inner.query_view);
    }
}

fn build_toolbar() -> ToolbarParts {
    let bar = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(6)
        .margin_start(12)
        .margin_end(12)
        .margin_top(6)
        .margin_bottom(6)
        .build();
    let info_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Horizontal)
        .spacing(8)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    let server_label = gtk::Label::builder()
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    server_label.add_css_class("heading");
    let status_label = gtk::Label::builder()
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    status_label.add_css_class("dimmed");
    status_label.add_css_class("caption");
    info_box.append(&server_label);
    info_box.append(&status_label);

    let cancel_button = gtk::Button::builder()
        .label(gettext("Stop _Query"))
        .use_underline(true)
        .sensitive(false)
        .tooltip_text(gettext("Stop the Running Statement"))
        .build();
    let terminate_button = gtk::Button::builder()
        .label(gettext("End _Session"))
        .use_underline(true)
        .sensitive(false)
        .tooltip_text(gettext("End the Selected Session"))
        .build();
    let refresh_button = gtk::Button::builder()
        .label(gettext("_Refresh"))
        .use_underline(true)
        .tooltip_text(gettext("Refresh Process List"))
        .build();
    let labels: Vec<String> = RefreshInterval::ALL.into_iter().map(RefreshInterval::label).collect();
    let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
    let interval_dropdown = gtk::DropDown::from_strings(&refs);
    interval_dropdown.set_selected(RefreshInterval::default().index());
    interval_dropdown.set_tooltip_text(Some(&gettext("Auto-Refresh Interval")));
    interval_dropdown.update_property(&[gtk::accessible::Property::Label(&gettext("Auto-Refresh Interval"))]);

    bar.append(&info_box);
    bar.append(&cancel_button);
    bar.append(&terminate_button);
    bar.append(&gtk::Separator::new(gtk::Orientation::Vertical));
    bar.append(&refresh_button);
    bar.append(&interval_dropdown);
    ToolbarParts {
        bar,
        server_label,
        status_label,
        cancel_button,
        terminate_button,
        refresh_button,
        interval_dropdown,
    }
}

fn build_notice_banner() -> adw::Banner {
    adw::Banner::builder()
        .button_label(gettext("_Dismiss"))
        .revealed(false)
        .build()
}

fn build_failure_banner() -> adw::Banner {
    adw::Banner::builder()
        .button_label(gettext("_Try Again"))
        .revealed(false)
        .build()
}

fn build_body() -> (
    gtk::Stack,
    gtk::ColumnView,
    gio::ListStore,
    gtk::SingleSelection,
    gtk::Button,
) {
    let stack = gtk::Stack::builder().vexpand(true).hexpand(true).build();
    let loading = crate::ui::loading_page::loading_page(&gettext("Loading Processes"));
    stack.add_named(&loading, Some(LOADING));

    let store = gio::ListStore::new::<ProcessRowObjectWrapper>();
    let selection = gtk::SingleSelection::builder()
        .model(&store)
        .autoselect(false)
        .can_unselect(true)
        .build();
    let column_view = gtk::ColumnView::builder()
        .model(&selection)
        .show_column_separators(false)
        .show_row_separators(true)
        .reorderable(false)
        .vexpand(true)
        .hexpand(true)
        .build();
    column_view.update_property(&[gtk::accessible::Property::Label(&gettext("Server Processes"))]);
    let scrolled = gtk::ScrolledWindow::builder()
        .child(&column_view)
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .vexpand(true)
        .hexpand(true)
        .build();
    stack.add_named(&scrolled, Some(TABLE));

    let description = gettext(
        "No server sessions are visible to this login. Some servers hide other users’ sessions unless the login has permission to view them (for example, pg_read_all_stats in PostgreSQL).",
    );
    let empty_refresh = gtk::Button::builder()
        .label(gettext("_Refresh"))
        .use_underline(true)
        .halign(gtk::Align::Center)
        .build();
    empty_refresh.add_css_class("pill");
    let empty = adw::StatusPage::builder()
        .icon_name(crate::ui::icons::NETWORK_SERVER)
        .title(gettext("No Processes Visible"))
        .description(glib::markup_escape_text(&description))
        .child(&empty_refresh)
        .build();
    stack.add_named(&empty, Some(EMPTY));

    (stack, column_view, store, selection, empty_refresh)
}

fn build_query_panel() -> QueryParts {
    let panel = gtk::Box::builder()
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
    let copy_button = gtk::Button::builder()
        .label(gettext("_Copy"))
        .use_underline(true)
        .tooltip_text(gettext("Copy Selected Query"))
        .build();
    copy_button.add_css_class("flat");
    header.append(&heading);
    header.append(&copy_button);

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
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .min_content_height(96)
        .max_content_height(150)
        .propagate_natural_height(true)
        .build();

    panel.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    panel.append(&header);
    panel.append(&scrolled);
    QueryParts {
        panel,
        view,
        copy_button,
    }
}

fn connect_signals(inner: &Rc<Inner>, empty_refresh: &gtk::Button) {
    connect_buttons(inner, empty_refresh);
    connect_selection_and_sort(inner);
    connect_visibility_and_link(inner);
}

fn connect_buttons(inner: &Rc<Inner>, empty_refresh: &gtk::Button) {
    let weak = Rc::downgrade(inner);
    inner.refresh_button.connect_clicked(move |_| {
        if let Some(inner) = weak.upgrade() {
            inner.read(false);
        }
    });
    let weak = Rc::downgrade(inner);
    empty_refresh.connect_clicked(move |_| {
        if let Some(inner) = weak.upgrade() {
            inner.read(false);
        }
    });
    let weak = Rc::downgrade(inner);
    inner.cancel_button.connect_clicked(move |_| {
        if let Some(inner) = weak.upgrade() {
            inner.request_action(ProcessAction::Cancel);
        }
    });
    let weak = Rc::downgrade(inner);
    inner.terminate_button.connect_clicked(move |_| {
        if let Some(inner) = weak.upgrade() {
            inner.request_action(ProcessAction::Terminate);
        }
    });
    let weak = Rc::downgrade(inner);
    inner.notice_banner.connect_button_clicked(move |banner| {
        banner.set_revealed(false);
        if let Some(inner) = weak.upgrade() {
            inner.state.borrow_mut().clear_follow_up();
        }
    });
    let weak = Rc::downgrade(inner);
    inner.failure_banner.connect_button_clicked(move |_| {
        if let Some(inner) = weak.upgrade() {
            inner.read(false);
        }
    });
    let weak = Rc::downgrade(inner);
    inner.interval_dropdown.connect_selected_notify(move |dropdown| {
        if let Some(inner) = weak.upgrade() {
            inner.state.borrow_mut().interval = RefreshInterval::from_index(dropdown.selected());
            inner.sync_timer();
        }
    });
    let weak = Rc::downgrade(inner);
    inner.copy_button.connect_clicked(move |button| {
        if let Some(inner) = weak.upgrade() {
            let text = inner
                .state
                .borrow()
                .selected
                .as_ref()
                .and_then(|process| process.query.clone())
                .unwrap_or_default();
            if !text.is_empty() && crate::ui::clipboard::put_text(button, text).is_ok() {
                crate::ui::a11y::announce(
                    button,
                    &gettext("Query copied"),
                    gtk::AccessibleAnnouncementPriority::Low,
                );
            }
        }
    });
}

fn connect_selection_and_sort(inner: &Rc<Inner>) {
    let weak = Rc::downgrade(inner);
    inner.selection.connect_selected_item_notify(move |selection| {
        let Some(inner) = weak.upgrade() else {
            return;
        };
        if inner.updating_ui.get() {
            return;
        }
        let selected = selection
            .selected_item()
            .and_downcast::<ProcessRowObjectWrapper>()
            .and_then(|row| row.process());
        inner.state.borrow_mut().selected = selected;
        inner.sync_query_panel();
        inner.sync_commands();
    });
    if let Some(sorter) = inner.column_view.sorter().and_downcast::<gtk::ColumnViewSorter>() {
        let weak = Rc::downgrade(inner);
        sorter.connect_changed(move |sorter, _| {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            if inner.rebuilding_columns.get() {
                return;
            }
            let order = sorter.primary_sort_column().and_then(|primary| {
                let columns = inner.columns.borrow();
                let (column, _) = columns.iter().find(|(_, widget)| widget == &primary)?;
                Some(ProcessOrder {
                    column: *column,
                    ascending: sorter.primary_sort_order() == gtk::SortType::Ascending,
                })
            });
            inner.state.borrow_mut().set_order(order);
            inner.render_rows();
        });
    }
}

fn connect_visibility_and_link(inner: &Rc<Inner>) {
    let weak = Rc::downgrade(inner);
    inner.root.connect_map(move |_| {
        if let Some(inner) = weak.upgrade() {
            inner.attach_toplevel_watch();
        }
    });
    let weak = Rc::downgrade(inner);
    inner.root.connect_unmap(move |_| {
        if let Some(inner) = weak.upgrade() {
            inner.toplevel_guard.borrow_mut().take();
            inner.state.borrow_mut().window_visible = false;
            inner.sync_timer();
        }
    });
    let weak = Rc::downgrade(inner);
    let watch = WatchForwarder::new(
        inner.session.link_changes(),
        move |generation: LinkGeneration| {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            if generation <= inner.last_link.get() {
                return;
            }
            inner.last_link.set(generation);
            inner.sync_server_info();
            inner.sync_commands();
        },
        |future| {
            glib::spawn_future_local(future);
        },
    );
    inner.link_watch.replace(Some(watch));
}

impl Inner {
    fn attach_toplevel_watch(self: &Rc<Self>) {
        self.toplevel_guard.borrow_mut().take();
        let toplevel = self
            .root
            .native()
            .and_then(|native| native.surface())
            .and_downcast::<gdk::Toplevel>();
        if let Some(toplevel) = toplevel {
            let visible = !toplevel
                .state()
                .intersects(gdk::ToplevelState::MINIMIZED | gdk::ToplevelState::SUSPENDED);
            self.state.borrow_mut().window_visible = visible;
            let weak = Rc::downgrade(self);
            let id = toplevel.connect_state_notify(move |surface| {
                if let Some(inner) = weak.upgrade() {
                    let visible = !surface
                        .state()
                        .intersects(gdk::ToplevelState::MINIMIZED | gdk::ToplevelState::SUSPENDED);
                    inner.state.borrow_mut().window_visible = visible;
                    inner.sync_timer();
                }
            });
            self.toplevel_guard.replace(Some(HandlerGuard::new(&toplevel, id)));
        } else {
            self.state.borrow_mut().window_visible = self.root.is_mapped();
        }
        self.sync_timer();
    }

    fn stop_timer(&self) {
        if let Some(source) = self.timer.borrow_mut().take() {
            source.remove();
        }
    }

    fn sync_timer(self: &Rc<Self>) {
        self.stop_timer();
        if self.shut_down.get() {
            return;
        }
        let (interval, tab_selected, window_visible) = {
            let state = self.state.borrow();
            (state.interval, state.tab_selected, state.window_visible)
        };
        let (Some(duration), true, true) = (interval.duration(), tab_selected, window_visible) else {
            return;
        };
        let weak: Weak<Self> = Rc::downgrade(self);
        let source = glib::timeout_add_local(duration, move || {
            let Some(inner) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if inner.shut_down.get() {
                inner.timer.borrow_mut().take();
                return glib::ControlFlow::Break;
            }
            if inner.state.borrow().should_auto_refresh() {
                inner.read(true);
            }
            glib::ControlFlow::Continue
        });
        self.timer.replace(Some(source));
    }

    fn read(self: &Rc<Self>, automatic: bool) {
        if self.shut_down.get() || !self.state.borrow_mut().begin_read() {
            return;
        }
        if !automatic && !self.state.borrow().has_loaded {
            self.stack.set_visible_child_name(LOADING);
        }
        if !automatic {
            self.status_label.set_label(&gettext("Reading…"));
        }
        self.sync_commands();
        let session = self.session.clone();
        let cancel = self.tab_cancel.child_token();
        let work = async move { processes::server_processes(&session, &cancel).await };
        let weak = Rc::downgrade(self);
        crate::runtime::spawn_and_deliver(&self.tasks, work, move |joined| {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            inner.state.borrow_mut().finish_read();
            if inner.shut_down.get() {
                return;
            }
            match joined {
                Ok(Ok(list)) => inner.apply_list(list),
                Ok(Err(ProcessError::Cancelled)) => {}
                Ok(Err(error)) => inner.show_refresh_failure(&process_error_text(&error)),
                Err(failure) => inner.show_refresh_failure(&crate::ui::error_text::task_failure_message(&failure)),
            }
            inner.sync_commands();
        });
    }

    fn apply_list(&self, list: ProcessList) {
        self.failure_banner.set_revealed(false);
        let (ended, stopped) = {
            let mut state = self.state.borrow_mut();
            let prev_cancelled = state.cancelled.clone();
            let ended = state.apply_list(list);
            let stopped = prev_cancelled.filter(|_| state.cancelled.is_none());
            (ended, stopped)
        };
        self.sync_columns();
        self.render_rows();
        let count = self.state.borrow().rows.len();
        self.stack
            .set_visible_child_name(if count == 0 { EMPTY } else { TABLE });
        self.status_label.set_label(&process_count_text(count));
        if let Some(ended) = ended {
            self.show_notice(&gettext_f("Ended session {id}.", &[("id", &ended.id.to_string())]));
        } else if let Some(stopped) = stopped {
            self.show_notice(&gettext_f(
                "Stopped query on session {id}.",
                &[("id", &stopped.id.to_string())],
            ));
        }
    }

    // Only a failed timer refresh touches `failure_banner`, leaving `notice_banner` intact.
    fn show_refresh_failure(&self, message: &str) {
        self.failure_banner.set_title(message);
        self.failure_banner.set_revealed(true);
        if !self.state.borrow().has_loaded {
            self.stack.set_visible_child_name(EMPTY);
        }
        self.status_label.set_label(&gettext("Could not refresh"));
    }

    fn show_notice(&self, message: &str) {
        self.notice_banner.set_title(message);
        self.notice_banner.set_revealed(true);
        crate::ui::a11y::announce(
            &self.notice_banner,
            message,
            gtk::AccessibleAnnouncementPriority::Medium,
        );
    }

    fn sync_columns(&self) {
        let wanted = self.state.borrow().columns.clone();
        let current: Vec<ProcessColumn> = self.columns.borrow().iter().map(|(col, _)| *col).collect();
        if wanted == current {
            return;
        }
        self.rebuilding_columns.set(true);
        self.state.borrow_mut().set_order(None);
        for (_, widget) in self.columns.borrow_mut().drain(..) {
            self.column_view.remove_column(&widget);
        }
        let mut built = Vec::with_capacity(wanted.len());
        for column in wanted {
            let widget = build_column(column);
            self.column_view.append_column(&widget);
            built.push((column, widget));
        }
        self.columns.replace(built);
        self.rebuilding_columns.set(false);
    }

    fn render_rows(&self) {
        let (rows, selected_index) = {
            let state = self.state.borrow();
            (state.rows.clone(), state.selected_index())
        };
        let objects: Vec<ProcessRowObjectWrapper> = rows.into_iter().map(ProcessRowObjectWrapper::new).collect();
        self.updating_ui.set(true);
        let old_len = self.store.n_items();
        self.store.splice(0, old_len, &objects);
        match selected_index {
            Some(index) => {
                if let Ok(pos) = u32::try_from(index) {
                    self.selection.set_selected(pos);
                }
            }
            None => self.selection.set_selected(gtk::INVALID_LIST_POSITION),
        }
        self.updating_ui.set(false);
        self.sync_query_panel();
    }

    fn sync_query_panel(&self) {
        let query = self
            .state
            .borrow()
            .selected
            .as_ref()
            .and_then(|process| process.query.clone());
        let has_query = query.as_deref().is_some_and(|text| !text.is_empty());
        self.query_panel.set_visible(has_query);
        self.copy_button.set_sensitive(has_query);
        self.query_view.buffer().set_text(query.as_deref().unwrap_or(""));
    }

    fn sync_server_info(&self) {
        self.server_label.set_label(&server_label(&self.session));
    }

    fn sync_commands(&self) {
        let offered = server_process_actions(&self.session);
        let level = self.session.safe_mode();
        let read_only = self.session.read_only();
        let state = self.state.borrow();
        let selected = state.selected.as_ref();

        for (action, button) in [
            (ProcessAction::Cancel, &self.cancel_button),
            (ProcessAction::Terminate, &self.terminate_button),
        ] {
            let visible = offered.contains(&action);
            button.set_visible(visible);
            let gate = process_gate(level, read_only, action);
            let enabled = visible && selected.is_some_and(|process| state.can_act(action, process, offered, gate));
            button.set_sensitive(enabled);
        }
        self.refresh_button.set_sensitive(!state.reading && !state.acting);
    }

    fn request_action(self: &Rc<Self>, action: ProcessAction) {
        let Some(process) = self.state.borrow().selected.clone() else {
            return;
        };
        let plan = match processes::plan_process_action(self.session.clone(), action, process.clone()) {
            Ok(plan) => plan,
            Err(error) => {
                self.show_notice(&process_error_text(&error));
                return;
            }
        };
        if plan.gate() == ProcessGate::Refuse {
            self.show_notice(&gettext("This connection is read-only."));
            return;
        }
        if !self.state.borrow_mut().begin_action() {
            return;
        }
        self.sync_commands();
        let inner = self.clone();
        glib::spawn_future_local(async move {
            inner.run_action(action, process, plan).await;
            inner.state.borrow_mut().finish_action();
            if !inner.shut_down.get() {
                inner.sync_commands();
            }
        });
    }

    async fn run_action(self: &Rc<Self>, action: ProcessAction, process: ServerProcess, plan: ProcessActionPlan) {
        let asks = plan.gate() == ProcessGate::Confirm;
        if asks {
            let confirmation = action_confirmation(&self.connection_name, action, &process, plan.statement());
            let parent: gtk::Widget = self
                .root
                .root()
                .and_downcast::<gtk::Widget>()
                .unwrap_or_else(|| self.root.clone().upcast());
            let approved = confirm_until(&parent, &confirmation, &self.tab_cancel).await;
            if !approved || self.shut_down.get() {
                return;
            }
        }
        let step = match plan.prepare(asks) {
            Ok(step) => step,
            Err(error) => {
                self.show_notice(&process_error_text(&error));
                return;
            }
        };
        let cancel = self.tab_cancel.child_token();
        let joined = self.tasks.spawn_task(async move { step.run(&cancel).await }).await;
        if self.shut_down.get() {
            return;
        }
        match joined {
            Ok(result) => self.handle_action_result(action, process, result).await,
            Err(failure) => {
                self.state.borrow_mut().clear_follow_up();
                self.show_notice(&crate::ui::error_text::task_failure_message(&failure));
            }
        }
    }

    async fn handle_action_result(
        self: &Rc<Self>,
        action: ProcessAction,
        process: ServerProcess,
        result: Result<ProcessOutcome, ProcessError>,
    ) {
        let id = process.id.to_string();
        let should_reread = match result {
            Ok(ProcessOutcome::Done) if action == ProcessAction::Terminate => {
                self.state.borrow_mut().start_ending(process);
                self.show_notice(&gettext_f("Ending session {id}…", &[("id", &id)]));
                true
            }
            Ok(ProcessOutcome::Done) => {
                self.state.borrow_mut().start_cancelling(process);
                self.show_notice(&gettext_f("Stopping query on session {id}…", &[("id", &id)]));
                true
            }
            Ok(ProcessOutcome::Changed) => {
                self.state.borrow_mut().clear_follow_up();
                self.show_notice(&changed_text(action, &id));
                true
            }
            Ok(ProcessOutcome::Failed(error)) => {
                self.state.borrow_mut().clear_follow_up();
                self.show_notice(&process_error_text(&error));
                false
            }
            Ok(ProcessOutcome::Unknown(error)) => {
                self.state.borrow_mut().clear_follow_up();
                self.show_notice(&gettext_f(
                    "Outcome unknown: {reason}",
                    &[("reason", &process_error_text(&error))],
                ));
                true
            }
            Err(ProcessError::Cancelled) => false,
            Err(error) => {
                self.state.borrow_mut().clear_follow_up();
                self.show_notice(&process_error_text(&error));
                false
            }
        };
        if should_reread {
            self.reread_after_action().await;
        }
    }

    async fn reread_after_action(self: &Rc<Self>) {
        if !self.reread_once().await {
            return;
        }
        while !self.shut_down.get() && self.state.borrow().needs_follow_up_read() {
            glib::timeout_future(ENDING_PAUSE).await;
            if self.shut_down.get() {
                return;
            }
            self.state.borrow_mut().consume_follow_up_read();
            if !self.reread_once().await {
                return;
            }
        }
        let (still_ending, still_cancelled) = {
            let mut state = self.state.borrow_mut();
            (state.ending.take(), state.cancelled.take())
        };
        if let Some(process) = still_ending {
            self.show_notice(&gettext_f(
                "Asked the server to end session {id}; it may still be rolling back.",
                &[("id", &process.id.to_string())],
            ));
        } else if let Some(process) = still_cancelled {
            self.show_notice(&gettext_f(
                "Asked the server to stop the query on session {id}; it may still be stopping.",
                &[("id", &process.id.to_string())],
            ));
        }
    }

    async fn reread_once(self: &Rc<Self>) -> bool {
        let session = self.session.clone();
        let cancel = self.tab_cancel.child_token();
        let joined = self
            .tasks
            .spawn_task(async move { processes::server_processes(&session, &cancel).await })
            .await;
        if self.shut_down.get() {
            return false;
        }
        match joined {
            Ok(Ok(list)) => {
                self.apply_list(list);
                true
            }
            Ok(Err(ProcessError::Cancelled)) => false,
            Ok(Err(error)) => {
                self.show_refresh_failure(&process_error_text(&error));
                false
            }
            Err(failure) => {
                self.show_refresh_failure(&crate::ui::error_text::task_failure_message(&failure));
                false
            }
        }
    }
}

fn build_column(column: ProcessColumn) -> gtk::ColumnViewColumn {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let numeric = is_numeric_column(column);
        let label = gtk::Label::builder()
            .xalign(if numeric { 1.0 } else { 0.0 })
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .single_line_mode(true)
            .build();
        if numeric {
            label.add_css_class("numeric");
        }
        if column == ProcessColumn::Query {
            label.add_css_class("monospace");
        }
        item.set_child(Some(&label));
    });
    factory.connect_bind(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let Some(label) = item.child().and_downcast::<gtk::Label>() else {
            return;
        };
        let text = item
            .item()
            .and_downcast::<ProcessRowObjectWrapper>()
            .and_then(|obj| obj.process())
            .map_or_else(String::new, |process| cell_text(&process, column));
        label.set_label(&text);
        label.set_tooltip_text((!text.is_empty()).then_some(text.as_str()));
    });
    // The actual ordering runs in `ProcessesState::set_order` when `ColumnViewSorter::changed` fires.
    let sorter = gtk::CustomSorter::new(|_, _| gtk::Ordering::Equal);
    let view_column = gtk::ColumnViewColumn::builder()
        .title(column_title(column))
        .factory(&factory)
        .resizable(true)
        .sorter(&sorter)
        .build();
    if column == ProcessColumn::Query {
        view_column.set_expand(true);
    }
    view_column
}

fn action_confirmation(
    connection: &str,
    action: ProcessAction,
    process: &ServerProcess,
    statement: &str,
) -> WriteConfirmation {
    let id = process.id.to_string();
    let statement_preview = process.query.as_deref().unwrap_or("");
    let args = [("connection", connection), ("id", id.as_str())];
    let (heading, mut body, proceed, destructive) = match action {
        ProcessAction::Cancel => (
            gettext_f("Stop Query on Session {id}?", &args),
            gettext_f(
                "Stop the running statement on session {id} in “{connection}”. The session stays open.",
                &args,
            ),
            gettext("Stop _Query"),
            false,
        ),
        ProcessAction::Terminate => (
            gettext_f("End Session {id}?", &args),
            gettext_f(
                "End session {id} on “{connection}”. This cannot be undone and rolls back any open transaction.",
                &args,
            ),
            gettext("End _Session"),
            true,
        ),
    };
    if !statement_preview.is_empty() {
        body.push('\n');
        body.push_str(&gettext_f("Statement: {sql}", &[("sql", statement_preview)]));
    }
    WriteConfirmation {
        heading,
        body,
        sql: statement.to_owned(),
        proceed,
        destructive,
    }
}

fn changed_text(action: ProcessAction, id: &str) -> String {
    match action {
        ProcessAction::Cancel => gettext_f(
            "The statement on session {id} already finished or changed, so nothing was sent.",
            &[("id", id)],
        ),
        ProcessAction::Terminate => gettext_f(
            "Session {id} already ended or changed, so nothing was sent.",
            &[("id", id)],
        ),
    }
}

fn process_count_text(count: usize) -> String {
    crate::i18n::ngettext_f("{n} process", "{n} processes", count, &[("n", &count.to_string())])
}

fn server_label(session: &Session) -> String {
    let Some(info) = session.server_info() else {
        return String::new();
    };
    let release = info.release.trim();
    if release.is_empty() {
        info.product
    } else {
        format!("{} {release}", info.product)
    }
}

fn process_error_text(error: &ProcessError) -> String {
    match error {
        ProcessError::NotConnected => gettext("The connection is closed."),
        ProcessError::NoProcessList => gettext("This engine has no process list."),
        ProcessError::Unsupported(reason) => reason.to_string(),
        ProcessError::SafeModeChanged => gettext("Safe Mode changed after this action was planned. Try again."),
        ProcessError::Unreadable => gettext("The process list could not be read."),
        ProcessError::ReadOnly => gettext("This connection is read-only."),
        ProcessError::NotConfirmed => gettext("Confirmation was required before running this action."),
        ProcessError::AlreadyRun => gettext("This action already ran."),
        ProcessError::NotAsPlanned => gettext("The connection changed before this action ran. Try again."),
        ProcessError::TimedOut => gettext("The request timed out."),
        ProcessError::Cancelled => gettext("Stopped."),
        ProcessError::Operation(error) => crate::ui::error_text::operation_error_message(error),
        ProcessError::Driver(error) => crate::ui::error_text::driver_message(error),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tablepro_core::column::{ColumnType, ResultColumn};
    use tablepro_core::{QueryResult, ServerInfo, Value};
    use tablepro_driver_postgres::PgDialect;
    use tablepro_test_support::{ConnectionScript, FakeReply};

    use super::*;
    use crate::test_support::{FakeSession, wait_until};

    fn postgres_processes_script() -> ConnectionScript {
        let mut script = ConnectionScript {
            dialect: Arc::new(PgDialect::new(&ServerInfo::new("PostgreSQL", "16.2", 16, 2, 0))),
            server_info: ServerInfo::new("PostgreSQL", "16.2", 16, 2, 0),
            ..ConnectionScript::default()
        };
        let columns = vec![
            ResultColumn::new("process_id", ColumnType::untyped_text("int")),
            ResultColumn::new("session_key", ColumnType::untyped_text("text")),
            ResultColumn::new("statement_key", ColumnType::untyped_text("text")),
            ResultColumn::new("user_name", ColumnType::untyped_text("text")),
            ResultColumn::new("state", ColumnType::untyped_text("text")),
            ResultColumn::new("seconds", ColumnType::untyped_text("int")),
            ResultColumn::new("query_text", ColumnType::untyped_text("text")),
        ];
        let rows = vec![vec![
            Value::Int(101),
            Value::Text("sess-101".to_owned()),
            Value::Text("stmt-1".to_owned()),
            Value::Text("app".to_owned()),
            Value::Text("active".to_owned()),
            Value::Int(7),
            Value::Text("SELECT pg_sleep(60)".to_owned()),
        ]];
        script
            .query_bound
            .when_sql_contains("pg_stat_activity", FakeReply::ok(QueryResult::new(columns, rows)));
        script
    }

    #[gtk4::test]
    fn loads_rows_displays_query_and_respects_read_only_gate() {
        adw::init().expect("libadwaita initialises under the test backend");
        let runtime = crate::test_support::test_runtime();
        let fake = FakeSession::start(postgres_processes_script(), [], runtime.tasks());
        let tab = ProcessesTab::new(ProcessesTabInit {
            session: fake.session.clone(),
            connection_name: "Prod".to_owned(),
            tasks: runtime.tasks(),
        });

        wait_until(Duration::from_secs(5), || tab.inner.store.n_items() == 1).expect("process row loaded");
        assert_eq!(tab.inner.server_label.label(), "PostgreSQL 16.2");
        assert_eq!(tab.inner.stack.visible_child_name().as_deref(), Some(TABLE));
        assert!(!tab.inner.cancel_button.is_sensitive());
        assert!(!tab.inner.terminate_button.is_sensitive());

        tab.inner.selection.set_selected(0);
        assert!(tab.inner.query_panel.is_visible());
        assert!(tab.inner.cancel_button.is_sensitive());
        assert!(tab.inner.terminate_button.is_sensitive());
        let buffer = tab.inner.query_view.buffer();
        let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false);
        assert_eq!(text, "SELECT pg_sleep(60)");

        // Read-only refuses both Cancel and Terminate even when a row is selected.
        let mut ro_script = postgres_processes_script();
        ro_script.read_only = true;
        let ro_fake = FakeSession::start(ro_script, [], runtime.tasks());
        let ro_tab = ProcessesTab::new(ProcessesTabInit {
            session: ro_fake.session.clone(),
            connection_name: "Replica".to_owned(),
            tasks: runtime.tasks(),
        });
        wait_until(Duration::from_secs(5), || ro_tab.inner.store.n_items() == 1).expect("read-only row loaded");
        ro_tab.inner.selection.set_selected(0);
        assert!(!ro_tab.inner.cancel_button.is_sensitive());
        assert!(!ro_tab.inner.terminate_button.is_sensitive());

        tab.shutdown();
        ro_tab.shutdown();
        runtime.shutdown();
    }

    #[gtk4::test]
    fn failed_refresh_keeps_existing_notice_banner() {
        adw::init().expect("libadwaita initialises under the test backend");
        let runtime = crate::test_support::test_runtime();
        let fake = FakeSession::start(postgres_processes_script(), [], runtime.tasks());
        let tab = ProcessesTab::new(ProcessesTabInit {
            session: fake.session.clone(),
            connection_name: "Prod".to_owned(),
            tasks: runtime.tasks(),
        });
        wait_until(Duration::from_secs(5), || tab.inner.store.n_items() == 1).expect("process row loaded");

        tab.inner.show_notice("Ended session 101.");
        tab.inner.show_refresh_failure("Connection lost");

        assert!(tab.inner.notice_banner.is_revealed());
        assert_eq!(tab.inner.notice_banner.title(), "Ended session 101.");
        assert!(tab.inner.failure_banner.is_revealed());
        assert_eq!(tab.inner.failure_banner.title(), "Connection lost");
        tab.shutdown();
        runtime.shutdown();
    }

    #[test]
    fn terminate_confirmation_names_connection_session_and_statement_and_is_destructive() {
        let process = ServerProcess {
            session_key: Some("s1".to_owned()),
            statement_key: Some("q1".to_owned()),
            query: Some("SELECT pg_sleep(60)".to_owned()),
            ..ServerProcess::new(42)
        };
        let confirmation = action_confirmation(
            "Prod",
            ProcessAction::Terminate,
            &process,
            "SELECT pg_catalog.pg_terminate_backend(42)",
        );
        assert!(confirmation.destructive);
        assert!(confirmation.heading.contains("42"));
        assert!(confirmation.body.contains("Prod"));
        assert!(confirmation.body.contains("42"));
        assert!(confirmation.body.contains("SELECT pg_sleep(60)"));
        assert_eq!(confirmation.sql, "SELECT pg_catalog.pg_terminate_backend(42)");
    }

    #[test]
    fn notice_and_failure_banner_buttons_have_unique_access_keys() {
        assert_eq!(
            crate::test_support::access_keys::access_keys(&gettext("_Dismiss")),
            ['D']
        );
        assert_eq!(
            crate::test_support::access_keys::access_keys(&gettext("_Try Again")),
            ['T']
        );
    }

    #[test]
    fn button_and_menu_access_keys_are_unique() {
        let labels = [
            gettext("Stop _Query"),
            gettext("End _Session"),
            gettext("_Refresh"),
            gettext("_Copy"),
        ];
        let page = crate::test_support::access_keys::MenuPage {
            labels: labels.to_vec(),
        };
        assert!(crate::test_support::access_keys::access_key_problems(&[page]).is_empty());
    }
}
