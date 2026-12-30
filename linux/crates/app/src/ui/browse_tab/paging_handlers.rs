use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use tablepro_core::FilterSet;
use tablepro_core::ui_model::{TableAutoRefreshDecision, TableAutoRefreshGate, TableAutoRefreshInterval};
use tablepro_session::SessionHealth;

use super::browse_pager::PageTarget;
use super::columns_fetch::ColumnFreshness;
use super::fetch::filter_failure;
use super::{BrowseModel, BrowseRequestKind, BrowseTabOutput, Effects, PagingInput, RowTotal};

impl BrowseModel {
    pub(super) fn on_paging(&mut self, input: PagingInput, fx: &mut Effects) {
        match input {
            PagingInput::Refresh => self.reload(fx),
            // The window asks first when the tab has unsaved changes, and
            // what is typed in an open editor is one of them.
            PagingInput::RequestRefresh => {
                self.grid.commit_edit();
                fx.output(BrowseTabOutput::RefreshRequested);
            }
            PagingInput::ToggleFilterStrip => self.filter_strip.toggle(),
            PagingInput::ShowFilterStrip => self.filter_strip.open(),
            PagingInput::FilterApplied(set) => self.apply_filter(set, fx),
            PagingInput::FirstPage => self.turn_page(self.pager.first(), fx),
            PagingInput::PrevPage => self.turn_page(self.pager.prev(), fx),
            PagingInput::NextPage => self.turn_page(self.pager.next(self.rows_on_page()), fx),
            PagingInput::LastPage => self.turn_page(self.pager.last(&self.total), fx),
            PagingInput::PageSizeChanged(size) => {
                if self.pager.page_size() == size {
                    return;
                }
                self.cancel_quiet_page();
                self.reset_auto_refresh_timer();
                self.pager.resize(size);
                self.actions.page_size.set_state(&size.to_variant());
                self.fetch(BrowseRequestKind::Page, fx);
                fx.output(BrowseTabOutput::StateChanged);
            }
            PagingInput::CountRows => self.count_rows(fx),
            PagingInput::SetAutoRefresh(seconds) => self.set_auto_refresh(seconds),
            PagingInput::AutoRefreshTick => self.on_auto_refresh_tick(),
            PagingInput::SetSelected(selected) => {
                if let Some(tab) = self.this.upgrade() {
                    tab.imp().selected_in_window.set(selected);
                }
                self.sync_auto_refresh_pause();
            }
            PagingInput::SetWindowVisible(visible) => {
                if let Some(tab) = self.this.upgrade() {
                    tab.imp().window_visible.set(visible);
                }
                self.sync_auto_refresh_pause();
            }
        }
    }

    /// F5: read the columns again, in case the table changed under the
    /// tab, then the page and the count built from them. The rows on
    /// screen stay until the new page lands.
    pub(super) fn reload(&mut self, fx: &mut Effects) {
        self.cancel_quiet_page();
        self.reset_auto_refresh_timer();
        self.begin_read(fx);
        self.stop_count(true);
        self.reload_from_columns(ColumnFreshness::Refetch);
    }

    pub(super) fn cancel_quiet_page(&mut self) {
        self.sequencer.cancel(BrowseRequestKind::QuietPage);
    }

    pub(super) fn stop_auto_refresh(&mut self) {
        self.cancel_quiet_page();
        if self.auto_refresh.stop() {
            self.sync_auto_refresh_ui();
        }
    }

    pub(super) fn auto_refresh_held_mid_read(&self) -> bool {
        let is_connected = matches!(*self.session.health().borrow(), SessionHealth::Online);
        let hidden_or_other_view = self.this.upgrade().is_some_and(|tab| {
            !tab.shows_data() || !tab.imp().window_visible.get() || !tab.imp().selected_in_window.get()
        });
        !is_connected
            || hidden_or_other_view
            || self.grid.is_editing()
            || self.tracker.pending_count() > 0
            || self.saving.get()
            || self.grid.holds_transient_ui()
            || (self.grid.selected_count() > 0 && !self.has_primary_key())
            || (self.auto_refresh_host.holds_transaction)()
            || (self.auto_refresh_host.has_sidebar_data_work)()
    }

    fn set_auto_refresh(&mut self, seconds: u64) {
        let Some(interval) = TableAutoRefreshInterval::from_seconds(seconds) else {
            return;
        };
        if !interval.is_on() {
            self.cancel_quiet_page();
        }
        if self.auto_refresh.set_interval(interval) {
            self.sync_auto_refresh_ui();
        }
    }

    fn reset_auto_refresh_timer(&self) {
        if self.auto_refresh.is_on()
            && let Some(tab) = self.this.upgrade()
        {
            tab.sync_auto_refresh_timer(self.auto_refresh.interval);
        }
    }

    fn sync_auto_refresh_ui(&self) {
        self.actions
            .auto_refresh
            .set_state(&self.auto_refresh.interval.seconds().to_variant());
        if let Some(tab) = self.this.upgrade() {
            if let Some(menu) = tab.imp().auto_refresh_menu.get() {
                super::auto_refresh::populate_menu(menu, self.auto_refresh.interval, self.auto_refresh.pause);
            }
            tab.sync_auto_refresh_timer(self.auto_refresh.interval);
        }
    }

    fn sync_auto_refresh_pause(&mut self) {
        if !self.auto_refresh.is_on() {
            return;
        }
        let changed = match self.auto_refresh_gate().decision() {
            TableAutoRefreshDecision::Wait(pause) => self.auto_refresh.record_pause(pause),
            TableAutoRefreshDecision::Refresh => self.auto_refresh.clear_pause(),
            TableAutoRefreshDecision::Stop => {
                self.stop_auto_refresh();
                return;
            }
        };
        if changed
            && let Some(tab) = self.this.upgrade()
            && let Some(menu) = tab.imp().auto_refresh_menu.get()
        {
            super::auto_refresh::populate_menu(menu, self.auto_refresh.interval, self.auto_refresh.pause);
        }
    }

    fn auto_refresh_gate(&self) -> TableAutoRefreshGate {
        let Some(tab) = self.this.upgrade() else {
            return TableAutoRefreshGate {
                is_table_tab: false,
                ..TableAutoRefreshGate::default()
            };
        };
        let imp = tab.imp();
        TableAutoRefreshGate {
            is_table_tab: true,
            previous_tick_failed: false,
            has_loaded: self.load.has_content(),
            window_is_visible: imp.window_visible.get(),
            is_selected_in_window: imp.selected_in_window.get(),
            is_connected: matches!(*self.session.health().borrow(), SessionHealth::Online),
            is_data_view: tab.shows_data(),
            holds_transaction: (self.auto_refresh_host.holds_transaction)(),
            holds_unsaved_work: self.tracker.pending_count() > 0 || self.saving.get(),
            has_sidebar_data_work: (self.auto_refresh_host.has_sidebar_data_work)(),
            is_editing_cell: self.grid.is_editing(),
            grid_holds_transient_ui: self.grid.holds_transient_ui(),
            grid_is_tracking_interaction: false,
            inspector_holds_value_window: false,
            is_loading: self.load.is_running()
                || self.sequencer.is_pending(BrowseRequestKind::QuietPage)
                || self.sequencer.is_pending(BrowseRequestKind::Page)
                || self.sequencer.is_pending(BrowseRequestKind::Columns),
            is_count_pending: self.sequencer.is_pending(BrowseRequestKind::Count),
            is_loading_more: false,
            shows_safe_mode_prompt: false,
            has_selection: self.grid.selected_count() > 0,
            has_primary_key: self.has_primary_key(),
        }
    }

    fn on_auto_refresh_tick(&mut self) {
        if !self.auto_refresh.is_on() {
            return;
        }
        match self.auto_refresh_gate().decision() {
            TableAutoRefreshDecision::Stop => {
                self.stop_auto_refresh();
            }
            TableAutoRefreshDecision::Wait(pause) => {
                if self.auto_refresh.record_pause(pause)
                    && let Some(tab) = self.this.upgrade()
                    && let Some(menu) = tab.imp().auto_refresh_menu.get()
                {
                    super::auto_refresh::populate_menu(menu, self.auto_refresh.interval, self.auto_refresh.pause);
                }
            }
            TableAutoRefreshDecision::Refresh => {
                if self.auto_refresh.clear_pause()
                    && let Some(tab) = self.this.upgrade()
                    && let Some(menu) = tab.imp().auto_refresh_menu.get()
                {
                    super::auto_refresh::populate_menu(menu, self.auto_refresh.interval, self.auto_refresh.pause);
                }
                self.fetch_quiet_page();
            }
        }
    }

    fn apply_filter(&mut self, set: FilterSet, fx: &mut Effects) {
        // The same rules again would only duplicate F5.
        if set == self.current_filter {
            return;
        }
        self.cancel_quiet_page();
        self.reset_auto_refresh_timer();
        self.current_filter = set.clone();
        if let Some(state_key) = self.state_key.as_ref() {
            self.filter_settings
                .set_filters(state_key, self.schema.as_deref(), &self.table, set.clone());
        }
        // Filtered counts shift, so back to page 1.
        self.pager.restart();
        self.refresh_filter_chrome();
        self.filter_strip.set_filter(&set);
        self.stop_count(false);
        self.fetch(BrowseRequestKind::Page, fx);
        self.fetch(BrowseRequestKind::Estimate, fx);
        fx.output(BrowseTabOutput::StateChanged);
    }

    /// A sort the headers did not make, which they show too.
    /// Read the first page in `next` order.
    pub(super) fn sort_by(&mut self, next: Option<(usize, bool)>, fx: &mut Effects) {
        self.default_sort = None;
        // One header click can report the same sort twice.
        if self.current_sort == next {
            return;
        }
        self.cancel_quiet_page();
        self.reset_auto_refresh_timer();
        self.current_sort = next;
        self.pager.restart();
        self.fetch(BrowseRequestKind::Page, fx);
        fx.output(BrowseTabOutput::StateChanged);
    }

    fn count_rows(&mut self, fx: &mut Effects) {
        if let Some(problem) = self.filter_problem() {
            let reason = filter_failure(problem).message();
            let estimate = self.total.estimate();
            self.set_total(RowTotal::Unavailable { estimate, reason }, fx);
            return;
        }
        if self.total.exact().is_none() && !self.sequencer.is_pending(BrowseRequestKind::Count) {
            self.start_count(self.total.estimate(), fx);
        }
    }

    /// Read the page a paginator move landed on, if it moved.
    fn turn_page(&mut self, target: Option<PageTarget>, fx: &mut Effects) {
        let Some(target) = target else {
            return;
        };
        self.cancel_quiet_page();
        self.reset_auto_refresh_timer();
        self.pager.move_to(target);
        self.fetch(BrowseRequestKind::Page, fx);
        fx.output(BrowseTabOutput::StateChanged);
    }

    pub(super) fn refresh_filter_chrome(&self) {
        let n = self.current_filter.len();
        if n == 0 {
            self.widgets.filter_badge.set_visible(false);
            self.widgets.filter_badge.set_label("");
            self.widgets
                .filter_button
                .set_tooltip_text(Some(&crate::i18n::gettext("Filter Rows")));
        } else {
            self.widgets.filter_badge.set_label(&n.to_string());
            self.widgets.filter_badge.set_visible(true);
            self.widgets
                .filter_button
                .set_tooltip_text(Some(&crate::i18n::ngettext_f(
                    "{n} Filter Rule Active",
                    "{n} Filter Rules Active",
                    n,
                    &[("n", &n.to_string())],
                )));
        }
    }

    /// A page turn moves the pager before its read lands, so a failed
    /// read leaves the pager on a page the grid does not show. The way
    /// back goes from the pager, and Next waits for a page on screen.
    pub(super) fn sync_pager_buttons(&self) {
        self.widgets.pager_bar.show_position(&self.pager, self.rows_on_page());
    }
}
