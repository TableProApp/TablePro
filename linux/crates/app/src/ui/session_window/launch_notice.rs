use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use gtk4::{gio, glib};
use libadwaita as adw;
use tablepro_account::support::AskAnswer;

use super::SessionWindow;
use crate::i18n::{gettext, gettext_f};
use crate::ui::file_reveal::reveal_failure_toast;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LaunchNotice {
    Crash(PathBuf),
    Update(String),
    // From the 30th day of use by someone who has not paid.
    LicenseAsk,
}

impl LaunchNotice {
    fn same_kind(&self, other: &Self) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

type ShownToast = (adw::Toast, glib::SignalHandlerId);

pub(super) struct Said {
    notice: LaunchNotice,
    toast: Option<ShownToast>,
}

impl SessionWindow {
    // A later notice replaces the earlier one of its kind and leaves the other kind's toast alone.
    pub(crate) fn announce(&self, notice: LaunchNotice) {
        let replaced = {
            let mut notices = self.imp().launch_notices.borrow_mut();
            let at = notices.iter().position(|said| said.notice.same_kind(&notice));
            at.and_then(|at| notices.remove(at).toast)
        };
        if let Some(toast) = replaced {
            withdraw(toast);
        }
        let toast = self.say(&notice);
        self.imp().launch_notices.borrow_mut().push(Said {
            notice,
            toast: Some(toast),
        });
    }

    // A toast lives in the overlay of the page it was added to, and a restored session goes from
    // the picker through connecting to its workspace, so each page shown says what is unread.
    pub(super) fn show_launch_notices(&self) {
        let notices = self.withdraw_launch_toasts();
        for notice in notices {
            let toast = self.say(&notice);
            if let Some(said) = self
                .imp()
                .launch_notices
                .borrow_mut()
                .iter_mut()
                .find(|said| said.notice == notice)
            {
                said.toast = Some(toast);
            }
        }
    }

    // Before the overlay its toasts are in goes away, which dismisses them as if the user had; the notices stay to
    // be said on the next page.
    pub(super) fn withdraw_launch_toasts(&self) -> Vec<LaunchNotice> {
        let (shown, notices): (Vec<_>, Vec<_>) = self
            .imp()
            .launch_notices
            .borrow_mut()
            .iter_mut()
            .map(|said| (said.toast.take(), said.notice.clone()))
            .unzip();
        shown.into_iter().flatten().for_each(withdraw);
        notices
    }

    // Seen before any widget of the window takes the event, so a key a text view handles still counts; neither one
    // claims or stops anything.
    pub(super) fn follow_input(&self) {
        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let window = self.downgrade();
        keys.connect_key_pressed(move |_, _, _, _| {
            if let Some(window) = window.upgrade() {
                window.imp().last_input.set(Some(Instant::now()));
            }
            glib::Propagation::Proceed
        });
        self.add_controller(keys);
        let clicks = gtk4::GestureClick::new();
        clicks.set_button(0);
        clicks.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let window = self.downgrade();
        clicks.connect_pressed(move |_, _, _, _| {
            if let Some(window) = window.upgrade() {
                window.imp().last_input.set(Some(Instant::now()));
            }
        });
        self.add_controller(clicks);
    }

    // A window no one has typed or clicked in has been idle as long as can be.
    pub(crate) fn since_input(&self) -> Duration {
        self.imp()
            .last_input
            .get()
            .map_or(Duration::MAX, |input| input.elapsed())
    }

    // The person has paid, so the ask goes with no answer and is not said again.
    pub(crate) fn withdraw_license_ask(&self) {
        let shown = {
            let mut notices = self.imp().launch_notices.borrow_mut();
            let at = notices.iter().position(|said| said.notice == LaunchNotice::LicenseAsk);
            at.and_then(|at| notices.remove(at).toast)
        };
        if let Some(toast) = shown {
            withdraw(toast);
        }
    }

    // The window is going, and no notice is said again.
    pub(super) fn forget_launch_notices(&self) {
        let notices = self.imp().launch_notices.take();
        notices.into_iter().filter_map(|said| said.toast).for_each(withdraw);
    }

    // The one way a toast reaches the overlay of one of this window's pages. The license ask stays until dismissed,
    // and an overlay shows a normal toast only once the one shown goes, so a toast said while the ask is up comes
    // first and the ask shows again once it has gone.
    pub(crate) fn add_toast_to(&self, overlay: &adw::ToastOverlay, toast: adw::Toast) {
        if self.shows_license_ask_on(overlay) {
            toast.set_priority(adw::ToastPriority::High);
        }
        overlay.add_toast(toast);
    }

    // The ask is said only on the page shown, so only that page's overlay can hold it, shown or in its queue.
    fn shows_license_ask_on(&self, overlay: &adw::ToastOverlay) -> bool {
        let asked = self.imp().launch_notices.try_borrow().is_ok_and(|notices| {
            notices
                .iter()
                .any(|said| said.notice == LaunchNotice::LicenseAsk && said.toast.is_some())
        });
        asked
            && self
                .imp()
                .page_toasts
                .try_borrow()
                .is_ok_and(|page| page.as_ref() == Some(overlay))
    }

    fn say(&self, notice: &LaunchNotice) -> ShownToast {
        // Set by Buy a License, whose click libadwaita follows with the toast's dismissed.
        let bought = Rc::new(Cell::new(false));
        let toast = match notice {
            LaunchNotice::Crash(report) => {
                let toast = adw::Toast::builder()
                    .title(gettext("TablePro quit unexpectedly last time"))
                    .button_label(gettext("_Show Report"))
                    .use_markup(false)
                    .build();
                let window = self.downgrade();
                let report = report.clone();
                toast.connect_button_clicked(move |_| {
                    if let Some(window) = window.upgrade() {
                        window.reveal_crash_report(&report);
                    }
                });
                toast
            }
            LaunchNotice::Update(version) => adw::Toast::builder()
                // Translators: {version} is the TablePro version this launch updated to, such as 0.2.0.
                .title(gettext_f("TablePro was updated to {version}", &[("version", version)]))
                .button_label(gettext("_What’s New"))
                .action_name("app.about")
                .use_markup(false)
                .build(),
            // Until dismissed: one that goes on its own after 5 seconds is gone before someone at work reads it, and
            // the 90 days it waits are spent all the same. app.buy-license sends Buy's answer.
            LaunchNotice::LicenseAsk => {
                let toast = adw::Toast::builder()
                    .title(gettext("If TablePro saves you time, please buy a license"))
                    .button_label(gettext("_Buy a License"))
                    .action_name("app.buy-license")
                    .timeout(0)
                    .use_markup(false)
                    .build();
                let clicked = bought.clone();
                toast.connect_button_clicked(move |_| clicked.set(true));
                toast
            }
        };
        let window = self.downgrade();
        let notice = notice.clone();
        let dismissed = toast.connect_dismissed(move |_| {
            let Some(window) = window.upgrade() else {
                return;
            };
            window
                .imp()
                .launch_notices
                .borrow_mut()
                .retain(|said| said.notice != notice);
            // Every other way a toast leaves, a page change, a teardown or the window closing, withdraws it first.
            if notice == LaunchNotice::LicenseAsk && !bought.get() {
                window.license_ask_answered(AskAnswer::NotNow);
            }
        });
        self.add_toast(toast.clone());
        (toast, dismissed)
    }

    fn license_ask_answered(&self, answer: AskAnswer) {
        #[cfg(test)]
        self.imp().ask_answers.borrow_mut().push(answer);
        if let Some(state) = self.state() {
            state.services.telemetry().support_ask_answered(answer);
        }
    }

    fn reveal_crash_report(&self, report: &Path) {
        let Some(state) = self.imp().state.get() else {
            return;
        };
        let revealing = state
            .services
            .file_revealer
            .reveal(gio::File::for_path(report), Some(self.clone().upcast()));
        let window = self.downgrade();
        glib::spawn_future_local(async move {
            let revealed = revealing.await;
            if let (Some(toast), Some(window)) = (reveal_failure_toast(&revealed), window.upgrade()) {
                window.add_toast(toast);
            }
        });
    }
}

// An overlay that goes away dismisses its toasts, which must not count as the user dismissing one.
fn withdraw((toast, dismissed): ShownToast) {
    toast.disconnect(dismissed);
    toast.dismiss();
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use libadwaita::prelude::*;

    use super::super::SessionWindowInput;
    use super::super::tests::{Script, TestWindow, WAIT};
    use super::*;
    use chrono::{TimeDelta, Utc};
    use tablepro_account::{AccountStatus, LicenseClaim, SignedIn, fakes};
    use tokio::sync::watch;

    use crate::runtime::DeliverInput;
    use crate::services::account_service::{AccountHandle, AccountStart};
    use crate::test_support::{descendants, drain_main_context, wait_until};
    use crate::ui::file_reveal::RecordingRevealer;
    use crate::ui::workspace::WorkspaceInput;

    const CRASHED: &str = "TablePro quit unexpectedly last time";
    const UPDATED: &str = "TablePro was updated to 2.0";
    const ASK: &str = "If TablePro saves you time, please buy a license";

    fn said(window: &SessionWindow, title: &str) -> usize {
        window
            .imp()
            .toasts
            .borrow()
            .iter()
            .filter(|toast| toast.title().as_deref() == Some(title))
            .count()
    }

    fn last_said(window: &SessionWindow, title: &str) -> adw::Toast {
        window
            .imp()
            .toasts
            .borrow()
            .iter()
            .rev()
            .find(|toast| toast.title().as_deref() == Some(title))
            .cloned()
            .expect("the toast")
    }

    // The AdwToastWidget on screen whose title is `title`.
    fn toast_on_screen(window: &SessionWindow, title: &str) -> Option<gtk4::Widget> {
        let label = descendants(window)
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk4::Label>().ok())
            .find(|label| label.label().as_str() == title && label.is_mapped())?;
        let mut widget = label.parent();
        while let Some(parent) = widget {
            if parent.type_().name() == "AdwToastWidget" {
                return Some(parent);
            }
            widget = parent.parent();
        }
        None
    }

    fn answers(window: &SessionWindow) -> Vec<AskAnswer> {
        window.imp().ask_answers.borrow().clone()
    }

    fn mapped_button(window: &SessionWindow, label: &str) -> Option<gtk4::Button> {
        descendants(window)
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk4::Button>().ok())
            .find(|button| button.label().as_deref() == Some(label) && button.is_mapped())
    }

    #[gtk4::test]
    fn a_crash_report_is_said_on_each_page_until_the_user_opens_it() {
        let revealer = Rc::new(RecordingRevealer::succeeding());
        let test = TestWindow::with_script(
            "CrashNotice",
            Script {
                revealer: Some(revealer.clone()),
                ..Script::default()
            },
        );
        let report = test.dir().join("crash-20261017T000000Z-1.txt");

        test.window.announce(LaunchNotice::Crash(report.clone()));
        assert_eq!(said(&test.window, CRASHED), 1);

        test.window
            .send(SessionWindowInput::OpenSaved(Box::new(test.saved.clone())));
        test.wait_for_page("workspace");
        assert!(said(&test.window, CRASHED) > 1, "the toast stayed on the picker");
        wait_until(WAIT, || mapped_button(&test.window, "_Show Report").is_some()).expect("the toast on the workspace");

        mapped_button(&test.window, "_Show Report")
            .expect("the button")
            .emit_clicked();
        drain_main_context();

        assert_eq!(revealer.revealed(), [report]);
        assert!(test.window.imp().launch_notices.borrow().is_empty());
        let before = said(&test.window, CRASHED);
        test.window.show_launch_notices();
        assert_eq!(said(&test.window, CRASHED), before, "a dismissed notice came back");
    }

    #[gtk4::test]
    fn an_update_and_a_crash_are_each_said_on_each_page() {
        let test = TestWindow::picker("UpdateBesideCrash");
        let report = test.dir().join("crash-20261017T000000Z-1.txt");

        test.window.announce(LaunchNotice::Update("2.0".to_owned()));
        test.window.announce(LaunchNotice::Crash(report));
        assert_eq!(said(&test.window, UPDATED), 1);
        assert_eq!(said(&test.window, CRASHED), 1);

        test.window
            .send(SessionWindowInput::OpenSaved(Box::new(test.saved.clone())));
        test.wait_for_page("workspace");

        assert!(said(&test.window, UPDATED) > 1, "the update toast stayed on the picker");
        assert!(said(&test.window, CRASHED) > 1, "the crash toast stayed on the picker");
        assert_eq!(test.window.imp().launch_notices.borrow().len(), 2);
    }

    #[gtk4::test]
    fn a_second_notice_of_a_kind_replaces_only_its_own_toast() {
        let test = TestWindow::picker("UpdateReplaced");
        let report = test.dir().join("crash-20261017T000000Z-1.txt");
        test.window.announce(LaunchNotice::Crash(report.clone()));
        test.window.announce(LaunchNotice::Update("1.0".to_owned()));

        test.window.announce(LaunchNotice::Update("2.0".to_owned()));

        let notices: Vec<LaunchNotice> = test
            .window
            .imp()
            .launch_notices
            .borrow()
            .iter()
            .map(|said| said.notice.clone())
            .collect();
        assert_eq!(
            notices,
            [LaunchNotice::Crash(report), LaunchNotice::Update("2.0".to_owned())]
        );
        assert_eq!(said(&test.window, CRASHED), 1, "the crash toast was said again");
    }

    #[gtk4::test]
    fn whats_new_opens_the_about_dialog_and_the_notice_stays_read() {
        let test = TestWindow::picker("UpdateWhatsNew");
        test.window.announce(LaunchNotice::Update("2.0".to_owned()));
        wait_until(WAIT, || mapped_button(&test.window, "_What’s New").is_some()).expect("the toast's button");

        mapped_button(&test.window, "_What’s New")
            .expect("the button")
            .emit_clicked();
        drain_main_context();

        let dialog = test.window.visible_dialog().expect("a dialog over the window");
        assert!(dialog.is::<adw::AboutDialog>(), "{}", dialog.type_().name());
        assert!(test.window.imp().launch_notices.borrow().is_empty());
        dialog.force_close();
        let before = said(&test.window, UPDATED);
        test.window.show_launch_notices();
        assert_eq!(said(&test.window, UPDATED), before, "a read notice came back");
    }

    #[gtk4::test]
    fn closing_the_license_ask_answers_not_now() {
        let test = TestWindow::picker("AskNotNow");
        test.window.announce(LaunchNotice::LicenseAsk);
        let toast = last_said(&test.window, ASK);

        toast.dismiss();
        drain_main_context();

        assert_eq!(toast.timeout(), 0, "the ask went on its own");
        assert_eq!(answers(&test.window), [AskAnswer::NotNow]);
        assert!(test.window.imp().launch_notices.borrow().is_empty());
    }

    // libadwaita emits button-clicked and then, on idle, dismissed; the click's own answer is app.buy-license's.
    #[gtk4::test]
    fn the_dismissal_that_follows_buy_is_no_second_answer() {
        let test = TestWindow::picker("AskBought");
        test.window.announce(LaunchNotice::LicenseAsk);
        let toast = last_said(&test.window, ASK);

        toast.emit_by_name::<()>("button-clicked", &[]);
        toast.dismiss();
        drain_main_context();

        assert!(answers(&test.window).is_empty(), "{:?}", answers(&test.window));
        assert!(test.window.imp().launch_notices.borrow().is_empty());
    }

    #[gtk4::test]
    fn a_page_change_or_the_window_going_is_no_answer() {
        let test = TestWindow::connected("AskTornDown");
        test.window.announce(LaunchNotice::LicenseAsk);

        test.window.send(SessionWindowInput::Disconnect);
        test.wait_for_page("picker");
        drain_main_context();
        let kept = test.window.imp().launch_notices.borrow().len();
        crate::test_support::drop_focus(&test.window);
        test.window.destroy();
        drain_main_context();

        assert_eq!(kept, 1, "the ask was not said on the picker");
        assert!(answers(&test.window).is_empty(), "{:?}", answers(&test.window));
    }

    #[gtk4::test]
    fn a_toast_said_after_the_license_ask_comes_before_it() {
        let test = TestWindow::picker("AskYields");
        let before = crate::ui::plain_toast("Said before the ask");
        test.window.add_toast(before.clone());
        test.window.announce(LaunchNotice::LicenseAsk);
        let after = crate::ui::plain_toast("Said after the ask");

        test.window.add_toast(after.clone());

        assert_eq!(before.priority(), adw::ToastPriority::Normal);
        assert_eq!(last_said(&test.window, ASK).priority(), adw::ToastPriority::Normal);
        assert_eq!(after.priority(), adw::ToastPriority::High);
    }

    // A tab's toast reaches the workspace's overlay through the workspace, not through the window.
    #[gtk4::test]
    fn a_workspace_toast_shows_over_the_license_ask_and_the_ask_comes_back_after() {
        const SAID: &str = "Said by a tab while the ask is up";
        let test = TestWindow::connected("AskYieldsToWorkspace");
        test.window.announce(LaunchNotice::LicenseAsk);
        wait_until(WAIT, || toast_on_screen(&test.window, ASK).is_some()).expect("the ask on screen");

        test.workspace()
            .sender()
            .expect("the workspace's input")
            .deliver(WorkspaceInput::ShowToast(SAID.to_owned()));
        wait_until(WAIT, || {
            toast_on_screen(&test.window, SAID).is_some() && toast_on_screen(&test.window, ASK).is_none()
        })
        .expect("the tab's toast in front of the ask");
        let shown = toast_on_screen(&test.window, SAID).expect("the tab's toast");
        descendants(&shown)
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk4::Button>().ok())
            .find(|button| button.icon_name().as_deref() == Some("window-close-symbolic"))
            .expect("the toast's close button")
            .emit_clicked();

        wait_until(WAIT, || {
            toast_on_screen(&test.window, ASK).is_some() && toast_on_screen(&test.window, SAID).is_none()
        })
        .expect("the ask back on screen");
        assert!(answers(&test.window).is_empty(), "{:?}", answers(&test.window));
    }

    // A sign-in from Preferences, or a refresh, that brings a license while the ask shows.
    #[gtk4::test]
    fn a_license_that_arrives_while_the_ask_shows_takes_it_down_with_no_answer() {
        let test = TestWindow::connected("AskPaid");
        let dir = tempfile::tempdir().expect("a temporary directory");
        let (status, receiver) = watch::channel(AccountStatus::SignedOut);
        let account = crate::test_support::development_account(dir.path(), status.clone());
        test.services.follow_test_account(AccountHandle {
            status: receiver,
            start: watch::channel(AccountStart::Ready(account)).1,
            restored: watch::channel(true).1,
            signed_out_by: watch::channel(None).1,
            portal: String::new(),
        });
        test.window.announce(LaunchNotice::LicenseAsk);
        wait_until(WAIT, || toast_on_screen(&test.window, ASK).is_some()).expect("the ask on screen");
        let mut claims = fakes::claims(Utc::now() - TimeDelta::days(1), TimeDelta::days(14), &[]);
        claims.licenses.push(LicenseClaim {
            id: "lic_1".to_owned(),
            plan: "starter".to_owned(),
            cycle: "lifetime".to_owned(),
            source: "order".to_owned(),
            status: "active".to_owned(),
            renews_at: None,
            ends_at: None,
            team: None,
        });

        status.send_replace(AccountStatus::SignedIn(Box::new(SignedIn {
            entitlement: Some(fakes::entitlement(&claims).expect("an entitlement")),
            problem: None,
            remembered: true,
            session_id: None,
            method: None,
        })));
        wait_until(WAIT, || toast_on_screen(&test.window, ASK).is_none()).expect("the ask taken down");
        let said_before = said(&test.window, ASK);
        test.window.send(SessionWindowInput::Disconnect);
        test.wait_for_page("picker");
        drain_main_context();

        assert!(test.window.imp().launch_notices.borrow().is_empty());
        assert_eq!(
            said(&test.window, ASK),
            said_before,
            "the ask was said again on the picker"
        );
        assert!(answers(&test.window).is_empty(), "{:?}", answers(&test.window));
    }
}
