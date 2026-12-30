use std::rc::Rc;
use std::sync::Arc;

use gtk4::prelude::*;
use gtk4::subclass::prelude::ObjectSubclassIsExt;
use gtk4::{gdk, gio};
use tablepro_core::ErrorCategory;
use tablepro_core::ui_model::{
    TableAutoRefreshDecision, TableAutoRefreshGate, TableAutoRefreshInterval, TableAutoRefreshPause,
};
use tablepro_session::OperationError;

use super::column_recheck::ColumnRecheck;
use super::{BrowseModel, BrowseRequestKind, BrowseTab, Effects, PageReply};
use crate::i18n::gettext;
use crate::ui::tab_load::LoadFailure;
use crate::ui::window_visibility::is_seen;

// What holds a refresh from outside the tab.
pub struct AutoRefreshHost {
    pub holds_transaction: Rc<dyn Fn() -> bool>,
    pub has_sidebar_data_work: Rc<dyn Fn() -> bool>,
}

// For as long as the tab is open: the saved session does not keep it.
#[derive(Debug, Default)]
pub(super) struct AutoRefresh {
    interval: TableAutoRefreshInterval,
    // Why the last tick read nothing, where that is worth a word.
    pause: Option<TableAutoRefreshPause>,
}

impl BrowseModel {
    pub(super) fn set_auto_refresh(&mut self, seconds: u64) {
        let Some(interval) = TableAutoRefreshInterval::from_seconds(seconds) else {
            return;
        };
        if interval == self.auto_refresh.interval {
            return;
        }
        self.sequencer.cancel(BrowseRequestKind::QuietPage);
        self.show_auto_refresh(interval, None);
    }

    pub(super) fn on_auto_refresh_tick(&mut self) {
        if !self.sequencer.is_pending(BrowseRequestKind::QuietPage) && self.may_auto_refresh(false) {
            self.fetch_quiet_page();
        }
    }

    // The tab may have changed since the tick, so the rows go in only if a refresh may still run.
    pub(super) fn on_quiet_page(&mut self, value: Result<PageReply, OperationError>, fx: &mut Effects) {
        if self.may_auto_refresh(false) {
            match value {
                Ok(reply) if ColumnRecheck::matches(&self.current_columns, &reply.result.columns, &reply.layout) => {
                    self.on_rows_refreshed(reply, fx);
                }
                Ok(_) => self.reload(fx),
                Err(OperationError::Cancelled) => {}
                // The session may not have said so yet; the next tick waits for the connection.
                Err(error) if error.category() == Some(ErrorCategory::ConnectionLost) => {}
                Err(error) => {
                    self.may_auto_refresh(true);
                    self.on_load_failed(LoadFailure::Page(Arc::new(error)), fx);
                }
            }
        }
        self.restart_auto_refresh();
    }

    // The wait for the next tick starts over.
    pub(super) fn restart_auto_refresh(&self) {
        if let Some(tab) = self.this.upgrade() {
            tab.run_auto_refresh_timer(self.auto_refresh.interval);
        }
    }

    fn may_auto_refresh(&mut self, last_failed: bool) -> bool {
        let interval = self.auto_refresh.interval;
        match self.auto_refresh_gate(last_failed).decision() {
            TableAutoRefreshDecision::Refresh => {
                self.show_auto_refresh(interval, None);
                true
            }
            TableAutoRefreshDecision::Wait(pause) => {
                self.show_auto_refresh(interval, pause.has_note().then_some(pause));
                false
            }
            TableAutoRefreshDecision::Stop => {
                self.show_auto_refresh(TableAutoRefreshInterval::Off, None);
                false
            }
        }
    }

    fn auto_refresh_gate(&self, last_failed: bool) -> TableAutoRefreshGate {
        let tab = self.this.upgrade();
        TableAutoRefreshGate {
            is_table_tab: tab.is_some(),
            previous_tick_failed: last_failed,
            has_loaded: self.load.has_content(),
            window_is_visible: tab.as_ref().is_some_and(is_on_screen),
            is_connected: self.session.health().borrow().is_online(),
            is_data_view: tab.is_some_and(|tab| tab.shows_data()),
            holds_transaction: (self.auto_refresh_host.holds_transaction)(),
            holds_unsaved_work: self.tracker.pending_count() > 0 || self.saving.get(),
            has_sidebar_data_work: (self.auto_refresh_host.has_sidebar_data_work)(),
            is_editing_cell: self.grid.is_editing(),
            grid_holds_transient_ui: self.grid.holds_transient_ui(),
            is_loading: self.load.is_running()
                || self.sequencer.is_pending(BrowseRequestKind::Page)
                || self.sequencer.is_pending(BrowseRequestKind::Columns),
            is_count_pending: self.sequencer.is_pending(BrowseRequestKind::Count),
            has_selection: self.grid.selected_count() > 0,
            has_primary_key: self.has_primary_key(),
            ..TableAutoRefreshGate::default()
        }
    }

    fn show_auto_refresh(&mut self, interval: TableAutoRefreshInterval, pause: Option<TableAutoRefreshPause>) {
        let changed = interval != self.auto_refresh.interval;
        if !changed && pause == self.auto_refresh.pause {
            return;
        }
        self.auto_refresh = AutoRefresh { interval, pause };
        self.actions.auto_refresh.set_state(&interval.seconds().to_variant());
        if let Some(tab) = self.this.upgrade()
            && let Some(menu) = tab.imp().auto_refresh_menu.get()
        {
            show_pause(menu, pause);
        }
        if changed {
            self.restart_auto_refresh();
        }
    }
}

// The tab bar maps only the tab it shows.
fn is_on_screen(tab: &BrowseTab) -> bool {
    tab.is_mapped()
        && tab
            .native()
            .and_then(|native| native.surface())
            .and_downcast::<gdk::Toplevel>()
            .is_none_or(|window| is_seen(&window))
}

pub(super) fn menu() -> gio::Menu {
    let intervals = gio::Menu::new();
    for interval in TableAutoRefreshInterval::ALL {
        let item = gio::MenuItem::new(Some(&interval_label(interval)), None);
        item.set_action_and_target_value(Some("browse.auto-refresh"), Some(&interval.seconds().to_variant()));
        intervals.append_item(&item);
    }
    let menu = gio::Menu::new();
    menu.append_section(None, &intervals);
    menu
}

// The intervals stay as they are, since the menu may be open.
fn show_pause(menu: &gio::Menu, pause: Option<TableAutoRefreshPause>) {
    if menu.n_items() > 1 {
        menu.remove(1);
    }
    if let Some(note) = pause.and_then(pause_note) {
        let notes = gio::Menu::new();
        notes.append(Some(&note), Some("browse.auto-refresh-note"));
        menu.append_section(None, &notes);
    }
}

fn interval_label(interval: TableAutoRefreshInterval) -> String {
    match interval {
        TableAutoRefreshInterval::Off => gettext("Off"),
        TableAutoRefreshInterval::FiveSeconds => gettext("Every 5 Seconds"),
        TableAutoRefreshInterval::TenSeconds => gettext("Every 10 Seconds"),
        TableAutoRefreshInterval::ThirtySeconds => gettext("Every 30 Seconds"),
        TableAutoRefreshInterval::OneMinute => gettext("Every Minute"),
        TableAutoRefreshInterval::FiveMinutes => gettext("Every 5 Minutes"),
    }
}

fn pause_note(pause: TableAutoRefreshPause) -> Option<String> {
    let note = match pause {
        TableAutoRefreshPause::Disconnected => gettext("Auto Refresh waits until the connection is back."),
        TableAutoRefreshPause::OpenTransaction => gettext("Auto Refresh waits while a transaction is open."),
        TableAutoRefreshPause::UnsavedChanges => gettext("Auto Refresh waits while there are unsaved changes."),
        TableAutoRefreshPause::Editing => gettext("Auto Refresh waits while a cell is being edited."),
        TableAutoRefreshPause::Loading => gettext("Auto Refresh waits while rows load."),
        TableAutoRefreshPause::UnkeyedSelection => {
            gettext("Auto Refresh waits while rows are selected in a table without a primary key.")
        }
        TableAutoRefreshPause::NotVisible
        | TableAutoRefreshPause::OtherViewMode
        | TableAutoRefreshPause::Interacting
        | TableAutoRefreshPause::ValueWindowOpen
        | TableAutoRefreshPause::SafeModePrompt => return None,
    };
    Some(note)
}
