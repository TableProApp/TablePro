//! The Locks view: which sessions wait for a lock and whom they wait for,
//! with the query of the one picked. It asks the server only while it is
//! on screen, since the answer holds up every lock for a moment.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gtk4::{self as gtk, gio, glib, prelude::*};
use libadwaita as adw;
use tablepro_core::admin::LockWait;
use tablepro_session::processes::{self, ProcessError};
use tablepro_session::runtime::Tasks;
use tablepro_session::{OperationError, Session};
use tokio_util::sync::CancellationToken;

use super::ReadKind;
use super::list_cells::{build_column, row_names};
use super::lock_row::{LockColumn, LockRow};
use super::view::{EMPTY, ERROR, LOADING, QueryPane, TABLE, error_page, list_view};
use crate::i18n::gettext;
use crate::ui::a11y;
use crate::ui::tab_load::{ContentLoad, ContentPage, LoadFailure, StaleBanner};

pub(super) struct LocksView {
    session: Arc<Session>,
    tasks: Tasks,
    tab_cancel: CancellationToken,
    pub(super) root: gtk::Box,
    stale: StaleBanner,
    pub(super) stack: gtk::Stack,
    pub(super) error: adw::StatusPage,
    pub(super) view: gtk::ColumnView,
    pub(super) store: gio::ListStore,
    pub(super) selection: gtk::SingleSelection,
    pub(super) query: QueryPane,
    refresh: gtk::Button,
    load: RefCell<ContentLoad>,
    running: RefCell<Option<(ReadKind, CancellationToken)>>,
    /// Told whenever the status changed, and whether to say it.
    changed: Box<dyn Fn(bool)>,
}

impl LocksView {
    /// `refresh` takes the focus from what leaves the screen.
    pub(super) fn new(
        session: Arc<Session>,
        tasks: Tasks,
        tab_cancel: CancellationToken,
        refresh: gtk::Button,
        changed: impl Fn(bool) + 'static,
    ) -> Rc<Self> {
        let store = gio::ListStore::new::<LockRow>();
        let (scrolled, view, selection) = list_view(&store, &row_names::<LockRow>(), &gettext("Lock Waits"));
        for column in LockColumn::ALL {
            view.append_column(&build_column::<LockRow>(column, &column.title(), column.look()));
        }
        let (error, try_again) = error_page(&gettext("Could Not Read the Lock Waits"));
        let empty = adw::StatusPage::builder()
            .icon_name(crate::ui::icons::CHANGES_PREVENT)
            .title(gettext("No Lock Waits"))
            .description(gettext("No session is waiting for a lock."))
            .build();
        let loading = crate::ui::loading_page::loading_page(&gettext("Loading Lock Waits"));
        let stack = gtk::Stack::builder().vexpand(true).hexpand(true).build();
        stack.add_named(&loading, Some(LOADING));
        stack.add_named(&scrolled, Some(TABLE));
        stack.add_named(&empty, Some(EMPTY));
        stack.add_named(&error, Some(ERROR));
        let banner = adw::Banner::new(&gettext("The lock waits could not be read again."));
        let query = QueryPane::build();
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.append(&banner);
        root.append(&stack);
        root.append(&query.pane);

        let locks = Rc::new_cyclic(|this: &std::rc::Weak<Self>| {
            let this = this.clone();
            let stale = StaleBanner::new(banner, move || {
                if let Some(locks) = this.upgrade() {
                    locks.read(ReadKind::Asked);
                }
            });
            Self {
                session,
                tasks,
                tab_cancel,
                root,
                stale,
                stack,
                error,
                view,
                store,
                selection,
                query,
                refresh,
                load: RefCell::default(),
                running: RefCell::default(),
                changed: Box::new(changed),
            }
        });
        locks.connect(&try_again);
        locks
    }

    fn connect(self: &Rc<Self>, try_again: &gtk::Button) {
        let weak = Rc::downgrade(self);
        try_again.connect_clicked(move |_| {
            if let Some(locks) = weak.upgrade() {
                locks.read(ReadKind::Asked);
            }
        });
        let weak = Rc::downgrade(self);
        self.selection.connect_selected_item_notify(move |_| {
            if let Some(locks) = weak.upgrade() {
                locks.sync_query();
            }
        });
        let weak = Rc::downgrade(self);
        self.root.connect_map(move |_| {
            if let Some(locks) = weak.upgrade() {
                let kind = match locks.load.borrow().has_content() {
                    true => ReadKind::Automatic,
                    false => ReadKind::Asked,
                };
                locks.read(kind);
            }
        });
        let weak = Rc::downgrade(self);
        self.root.connect_unmap(move |_| {
            let Some(locks) = weak.upgrade() else {
                return;
            };
            if let Some((_, cancel)) = locks.running.take() {
                cancel.cancel();
                locks.load.borrow_mut().abandon();
            }
        });
    }

    pub(super) fn read(self: &Rc<Self>, kind: ReadKind) {
        if !self.root.is_mapped() || self.tab_cancel.is_cancelled() {
            return;
        }
        let started = self.begin(kind);
        if kind == ReadKind::Asked {
            self.present();
            (self.changed)(true);
        }
        let Some(cancel) = started else {
            return;
        };
        let issued_on = self.session.link_generation();
        let (session, token) = (self.session.clone(), cancel.clone());
        let work = async move { processes::server_lock_waits(&session, &token).await };
        let weak = Rc::downgrade(self);
        crate::runtime::spawn_and_deliver(&self.tasks, work, move |joined| {
            let Some(locks) = weak.upgrade().filter(|_| !cancel.is_cancelled()) else {
                return;
            };
            let outcome = joined.unwrap_or_else(|failure| Err(OperationError::from(failure).into()));
            let failed = outcome.is_err();
            locks.landed(outcome.map(Option::unwrap_or_default));
            // A read that failed after its link was already replaced would
            // wait for a reconnect that has come and gone.
            if failed && locks.session.link_generation() > issued_on {
                locks.read(ReadKind::Automatic);
            }
        });
    }

    /// None while a read is running, which one asked for then takes over.
    fn begin(&self, kind: ReadKind) -> Option<CancellationToken> {
        if kind == ReadKind::Asked {
            self.load.borrow_mut().begin();
        }
        let mut running = self.running.borrow_mut();
        if let Some((running, _)) = running.as_mut() {
            if kind == ReadKind::Asked {
                *running = kind;
            }
            return None;
        }
        let cancel = self.tab_cancel.child_token();
        *running = Some((kind, cancel.clone()));
        Some(cancel)
    }

    fn landed(&self, outcome: Result<Vec<LockWait>, ProcessError>) {
        let asked = self.running.take().is_some_and(|(kind, _)| kind == ReadKind::Asked);
        match outcome {
            Ok(waits) => {
                self.load.borrow_mut().succeed();
                self.fill(waits);
                self.sync_query();
            }
            Err(error) => {
                self.load.borrow_mut().fail(LoadFailure::Processes(Arc::new(error)));
            }
        }
        self.present();
        (self.changed)(asked);
    }

    /// Write the waits into the rows that already show their sessions, and
    /// put the rows in order. The list keeps the row picked.
    fn fill(&self, waits: Vec<LockWait>) {
        let mut held: HashMap<i64, LockRow> = (0..self.store.n_items())
            .filter_map(|at| self.store.item(at).and_downcast::<LockRow>())
            .filter_map(|row| row.wait().map(|wait| (wait.id, row)))
            .collect();
        let rows: Vec<LockRow> = waits
            .into_iter()
            .map(|wait| {
                let row = held.remove(&wait.id).unwrap_or_default();
                row.show(wait);
                row
            })
            .collect();
        crate::ui::store_sync::reorder(&self.store, &rows);
    }

    fn present(&self) {
        let presentation = self.load.borrow().presentation();
        let page = match &presentation.page {
            ContentPage::Spinner => LOADING,
            ContentPage::Content if self.store.n_items() == 0 => EMPTY,
            ContentPage::Content => TABLE,
            ContentPage::Error(failure) => {
                self.error
                    .set_description(Some(&glib::markup_escape_text(&failure.message())));
                ERROR
            }
        };
        if self.stack.visible_child_name().as_deref() != Some(page) {
            a11y::pass_focus(&self.stack, &self.refresh);
            self.stack.set_visible_child_name(page);
        }
        self.stale.show(presentation.stale.as_ref());
    }

    fn sync_query(&self) {
        let query = self
            .selection
            .selected_item()
            .and_downcast::<LockRow>()
            .and_then(|row| row.wait()?.query)
            .unwrap_or_default();
        if query.is_empty() {
            match self.store.n_items() {
                0 => a11y::pass_focus(&self.query.pane, &self.refresh),
                _ => a11y::pass_focus(&self.query.pane, &self.view),
            };
        }
        self.query.show(&query);
    }

    /// The last read failed, so what is on screen is old or an error.
    pub(super) fn read_failed(&self) -> bool {
        matches!(*self.load.borrow(), ContentLoad::Stale(_) | ContentLoad::Failed(_))
    }

    #[cfg(test)]
    pub(super) fn is_reading(&self) -> bool {
        self.running.borrow().is_some()
    }

    pub(super) fn status_text(&self) -> String {
        if matches!(*self.running.borrow(), Some((ReadKind::Asked, _))) {
            gettext("Reading…")
        } else if self.load.borrow().has_content() {
            super::wording::lock_count(self.store.n_items())
        } else {
            String::new()
        }
    }
}
