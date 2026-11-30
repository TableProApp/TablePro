use std::time::{Duration, Instant};

use chrono::{Local, NaiveDate};
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use libadwaita::prelude::*;
use tablepro_account::support::{self, INPUT_IDLE_PERIOD, SupportAskState};

use super::TableProApplication;
use crate::services::license_ask;
use crate::ui::{LaunchNotice, SessionWindow};

// How many idle periods a finished query waits for the person to pause; after that the next finished query tries.
const QUIET_CHECKS: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Moment {
    Ask,
    // The person has not paused yet.
    Later,
    // Not due, or whether they paid is not known yet.
    NotNow,
}

// The core's rules, in the order the app can tell them: a pause after the query first, then whether this person is
// due. Whether they paid is None until the account has restored its sign-in, and someone who may have paid is never
// asked.
fn moment(
    since_launch: Duration,
    since_input: Duration,
    busy: bool,
    has_paid: Option<bool>,
    state: &SupportAskState,
    today: NaiveDate,
) -> Moment {
    if !support::is_quiet_moment(since_launch, since_input, busy) {
        return Moment::Later;
    }
    match has_paid {
        Some(has_paid) if state.is_due(has_paid, today) => Moment::Ask,
        _ => Moment::NotNow,
    }
}

impl TableProApplication {
    // From the primary instance's startup: the day counts, and the quiet period after launch starts.
    pub(super) fn start_license_ask(&self) {
        let imp = self.imp();
        if imp.launched_at.get().is_some() {
            return;
        }
        imp.launched_at.set(Some(Instant::now()));
        self.record_use(false);
        if let Some(services) = imp.services.get() {
            let app = self.downgrade();
            services.on_paid(move || {
                if let Some(app) = app.upgrade() {
                    app.withdraw_license_ask();
                }
            });
        }
    }

    // Someone who signs in to a license, or whose refresh brings one, while the ask shows is not asked again on the
    // next page.
    fn withdraw_license_ask(&self) {
        for window in self.windows() {
            if let Ok(window) = window.downcast::<SessionWindow>() {
                window.withdraw_license_ask();
            }
        }
    }

    // Each time one of the windows takes the focus.
    pub(super) fn window_activated(&self) {
        if self.imp().launched_at.get().is_none() {
            return;
        }
        self.record_use(false);
    }

    // A query in `window` finished without an error: TablePro did its job, and the pause that follows is the one
    // moment the ask may use.
    pub(crate) fn query_finished(&self, window: &SessionWindow) {
        let imp = self.imp();
        if imp.launched_at.get().is_none() {
            return;
        }
        self.record_use(true);
        let check = imp.ask_check.get().wrapping_add(1);
        imp.ask_check.set(check);
        self.check_after_idle(window, check, QUIET_CHECKS);
    }

    // A query is a day of use too, for a window that stays in front past midnight.
    fn record_use(&self, query: bool) {
        let Some(services) = self.imp().services.get() else {
            return;
        };
        let today = Local::now().date_naive();
        let recorded = license_ask::update(&services.settings, |state| {
            let state = state.recorded_use(today);
            if query { state.recorded_query() } else { state }
        });
        if let Err(error) = recorded {
            tracing::warn!(%error, "the day of use or the query was not counted");
        }
    }

    fn check_after_idle(&self, window: &SessionWindow, check: u64, checks_left: u32) {
        let (app, window) = (self.downgrade(), window.downgrade());
        glib::timeout_add_local_once(INPUT_IDLE_PERIOD, move || {
            if let (Some(app), Some(window)) = (app.upgrade(), window.upgrade())
                && app.imp().ask_check.get() == check
            {
                app.ask_if_quiet(&window, check, checks_left);
            }
        });
    }

    // A toast, not a dialog: GNOME's guidelines never let a dialog open unless the user asked for one.
    fn ask_if_quiet(&self, window: &SessionWindow, check: u64, checks_left: u32) {
        let imp = self.imp();
        let (Some(services), Some(launched)) = (imp.services.get(), imp.launched_at.get()) else {
            return;
        };
        let today = Local::now().date_naive();
        let state = license_ask::read(&services.settings);
        let busy = any_tab_loading(window.upcast_ref());
        let has_paid = services.account().has_paid();
        match moment(launched.elapsed(), window.since_input(), busy, has_paid, &state, today) {
            Moment::Later if checks_left > 1 => {
                self.check_after_idle(window, check, checks_left - 1);
                return;
            }
            Moment::Later | Moment::NotNow => return,
            Moment::Ask => {}
        }
        // Only the window someone works in, with nothing presented over it.
        let in_front = self
            .active_window()
            .and_downcast::<SessionWindow>()
            .is_some_and(|active| &active == window);
        if !in_front || !window.is_active() || window.visible_dialog().is_some() {
            return;
        }
        // Recorded as it shows, so quitting while it shows still counts as an ask.
        if let Err(error) = license_ask::write(&services.settings, &state, &state.clone().asked(today)) {
            tracing::warn!(%error, "the license ask was not recorded, so it is not shown");
            return;
        }
        tracing::info!(
            days = state.usage_days,
            queries = state.completed_queries,
            "asking about a license"
        );
        services.telemetry().support_ask_shown();
        window.announce(LaunchNotice::LicenseAsk);
    }
}

// A running query or a page still loading shows as its tab's spinner; the ask never lands on one.
fn any_tab_loading(root: &gtk4::Widget) -> bool {
    let mut pending = vec![root.clone()];
    while let Some(widget) = pending.pop() {
        if let Some(view) = widget.downcast_ref::<libadwaita::TabView>() {
            let pages = view.pages();
            let loading = (0..pages.n_items())
                .filter_map(|index| pages.item(index).and_downcast::<libadwaita::TabPage>())
                .any(|page| page.is_loading());
            if loading {
                return true;
            }
        }
        let mut child = widget.first_child();
        while let Some(next) = child {
            child = next.next_sibling();
            pending.push(next);
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use tablepro_account::support::{FIRST_ASK_DAY, FIRST_ASK_QUERIES, LAUNCH_QUIET_PERIOD};

    use super::*;

    fn due() -> SupportAskState {
        SupportAskState {
            usage_days: FIRST_ASK_DAY,
            completed_queries: FIRST_ASK_QUERIES,
            ..SupportAskState::default()
        }
    }

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 30).expect("a day")
    }

    #[test]
    fn the_ask_waits_for_a_pause_then_asks_only_someone_due_who_has_not_paid() {
        let (launch, idle) = (LAUNCH_QUIET_PERIOD, INPUT_IDLE_PERIOD);
        let typing = INPUT_IDLE_PERIOD - Duration::from_millis(1);

        assert_eq!(
            moment(launch, typing, false, Some(false), &due(), today()),
            Moment::Later
        );
        assert_eq!(moment(launch, idle, true, Some(false), &due(), today()), Moment::Later);
        assert_eq!(
            moment(
                launch - Duration::from_secs(1),
                idle,
                false,
                Some(false),
                &due(),
                today()
            ),
            Moment::Later
        );
        assert_eq!(moment(launch, idle, false, Some(false), &due(), today()), Moment::Ask);
        assert_eq!(moment(launch, idle, false, None, &due(), today()), Moment::NotNow);
        assert_eq!(moment(launch, idle, false, Some(true), &due(), today()), Moment::NotNow);
        let early = SupportAskState {
            completed_queries: FIRST_ASK_QUERIES - 1,
            ..due()
        };
        assert_eq!(
            moment(launch, idle, false, Some(false), &early, today()),
            Moment::NotNow
        );
    }

    #[gtk4::test]
    fn a_loading_tab_anywhere_in_the_window_counts() {
        let view = libadwaita::TabView::new();
        let page = view.append(&gtk4::Label::new(Some("tab")));
        let outer = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        let inner = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        inner.append(&view);
        outer.append(&inner);

        let idle = any_tab_loading(outer.upcast_ref());
        page.set_loading(true);

        assert!(!idle);
        assert!(any_tab_loading(outer.upcast_ref()));
    }
}
