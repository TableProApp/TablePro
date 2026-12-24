use std::collections::HashSet;

use gtk4 as gtk;
use libadwaita as adw;
use libadwaita::prelude::*;
use uuid::Uuid;

use super::close_blocker_dialog::ask_stop;
use super::open_transaction_dialog::confirm_open_transactions;
use super::save_changes_dialog::{SaveChoice, ask_save_changes};
use super::unknown_outcome_dialog::{UnknownChoice, resolve_unknown_outcome};
use super::waiting_dialog::wait_for_saves;
use super::{CloseDecision, CloseScope, CloseStep, DirtyTab, SaveRejection, SaveStart, WorkspaceHandle};

/// Decides whether a tab, or every tab of a window, may close.
///
/// It reads the workspaces again after every answer and every settled
/// save rather than following a plan made up front, so a save that
/// rolls back is asked about again and one that lands is not.
pub(crate) struct CloseGuard;

impl CloseGuard {
    /// `handles` are the workspaces of every session the close covers,
    /// asked in one pass: each question that is not Save Changes is
    /// settled for the workspace it is about first, then one Save Changes
    /// lists the tabs of all of them, so a Cancel there keeps every one.
    /// `acknowledged` holds the tabs whose open transactions or file
    /// changes the user already agreed to lose, and gains the ones
    /// agreed to here.
    pub(crate) async fn run(
        parent: &gtk::Widget,
        handles: &[WorkspaceHandle],
        scope: CloseScope,
        acknowledged: &mut HashSet<Uuid>,
    ) -> CloseDecision {
        let _asking: Vec<_> = handles.iter().map(|handle| handle.claim_for_prompt(scope)).collect();
        loop {
            let mut unsaved: Vec<(&WorkspaceHandle, Vec<DirtyTab>)> = Vec::new();
            let mut next = None;
            for handle in handles {
                match handle.close_step(scope, acknowledged) {
                    CloseStep::Approve => {}
                    CloseStep::AskSaveChanges(tabs) => unsaved.push((handle, tabs)),
                    step => {
                        next = Some((handle, step));
                        break;
                    }
                }
            }
            if let Some((handle, step)) = next {
                if !settle_step(parent, handle, scope, step, acknowledged).await {
                    return CloseDecision::Cancelled;
                }
                continue;
            }
            if unsaved.is_empty() {
                return CloseDecision::Approved;
            }
            let tabs: Vec<DirtyTab> = unsaved.iter().flat_map(|(_, tabs)| tabs.iter().cloned()).collect();
            let (save, discard) = match ask_save_changes(parent, &tabs).await {
                SaveChoice::Cancel => return CloseDecision::Cancelled,
                SaveChoice::Proceed { save, discard } => (save, discard),
            };
            for (handle, theirs) in &unsaved {
                let dropped = of_tabs(&discard, theirs);
                handle.discard(&dropped, false);
                // A file's text has no tracker to clear: it goes with the
                // tab, once the user agreed to that.
                acknowledged.extend(dropped);
            }
            let mut refused = Vec::new();
            let mut declined = false;
            for (handle, theirs) in &unsaved {
                let (not_started, review_declined) = start_saves(parent, handle, &of_tabs(&save, theirs)).await;
                refused.extend(not_started);
                if review_declined {
                    declined = true;
                    break;
                }
            }
            if !refused.is_empty() {
                show_refused(parent, &tabs, &refused);
            }
            if declined || !refused.is_empty() {
                return CloseDecision::Cancelled;
            }
        }
    }
}

/// Settle one question that is not Save Changes for `handle`. False when
/// the user kept the close from going ahead.
async fn settle_step(
    parent: &gtk::Widget,
    handle: &WorkspaceHandle,
    scope: CloseScope,
    step: CloseStep,
    acknowledged: &mut HashSet<Uuid>,
) -> bool {
    match step {
        CloseStep::Approve | CloseStep::AskSaveChanges(_) => true,
        CloseStep::StopBlocker { blocker, prompt } => {
            if !ask_stop(parent, &prompt).await {
                return false;
            }
            handle.stop_blocker(blocker).await;
            true
        }
        CloseStep::WaitForSaves => wait_for_saves(parent, handle, scope).await,
        CloseStep::ResolveUnknownOutcome(tabs) => match resolve_unknown_outcome(parent, &tabs).await {
            UnknownChoice::KeepOpen => false,
            UnknownChoice::Reload => {
                handle.discard(&ids(&tabs), true);
                false
            }
            UnknownChoice::Discard => {
                handle.discard(&ids(&tabs), false);
                true
            }
        },
        CloseStep::ConfirmOpenTransactions(tabs) => {
            if !confirm_open_transactions(parent, &tabs).await {
                return false;
            }
            handle.agree_to_lose(&ids(&tabs));
            acknowledged.extend(ids(&tabs));
            true
        }
    }
}

/// The tabs of `chosen` that are among `theirs`.
fn of_tabs(chosen: &[Uuid], theirs: &[DirtyTab]) -> Vec<Uuid> {
    chosen
        .iter()
        .copied()
        .filter(|id| theirs.iter().any(|tab| tab.id == *id))
        .collect()
}

/// Start each save in turn, and give back the ones refused and whether
/// the user declined a review. A declined review is the user keeping the
/// window open, not a save that failed, so the saves after it are not
/// started and their reviews never shown. The drops and truncates that
/// wait come last, and run only once every save before them landed.
async fn start_saves(
    parent: &gtk::Widget,
    handle: &WorkspaceHandle,
    tabs: &[Uuid],
) -> (Vec<(Uuid, SaveRejection)>, bool) {
    let mut refused = Vec::new();
    let mut started = HashSet::new();
    let failed_before = handle.failed_saves();
    // A query tab is listed once for its rows and once for its file, and one save takes both.
    for tab in tabs.iter().filter(|tab| started.insert(**tab)) {
        let starts = match *tab == handle.catalog_tab() {
            true if !refused.is_empty() => break,
            true => vec![handle.save_catalog_after(parent, failed_before).await],
            false => handle.save(parent, &[*tab]).await,
        };
        for start in starts {
            match start {
                SaveStart::Rejected(SaveRejection::ReviewDeclined) => return (refused, true),
                SaveStart::Rejected(rejection) => refused.push((*tab, rejection)),
                SaveStart::Started(_) | SaveStart::Saved | SaveStart::NothingToSave => {}
            }
        }
    }
    (refused, false)
}

fn ids(tabs: &[DirtyTab]) -> Vec<Uuid> {
    tabs.iter().map(|tab| tab.id).collect()
}

/// A save that could not start keeps its tab open, with the reason.
fn show_refused(parent: &gtk::Widget, tabs: &[DirtyTab], refused: &[(Uuid, SaveRejection)]) {
    let lines: Vec<String> = refused
        .iter()
        .map(|(id, rejection)| {
            let name = tabs
                .iter()
                .find(|tab| tab.id == *id)
                .map(|tab| tab.title.clone())
                .unwrap_or_default();
            crate::i18n::gettext_f("“{tab}”: {reason}", &[("tab", &name), ("reason", &rejection.message())])
        })
        .collect();
    let dialog = adw::AlertDialog::new(Some(&crate::i18n::gettext("Could Not Save")), Some(&lines.join("\n")));
    dialog.add_response("close", &crate::i18n::gettext("_Close"));
    dialog.set_close_response("close");
    dialog.set_default_response(Some("close"));
    dialog.present(Some(parent));
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use tablepro_core::{DriverError, LossPhase, WriteReport};
    use tablepro_test_support::{CallCounters, ConnectionScript, FakeReply};
    use tokio_util::sync::CancellationToken;

    use super::*;
    use crate::test_support::wait_until;
    use crate::workspace::dialog_response::{answer, visible_alert};
    use crate::workspace::test_workspace::{WAIT, Workspace, edited_table, window};
    use crate::workspace::{PendingState, WorkspaceEvent};

    fn without_n(draft: &mut tablepro_core::ddl::TableDraft) {
        draft.columns.retain(|column| column.name != "n");
    }

    fn guard(window: &adw::Window, handle: &WorkspaceHandle, scope: CloseScope) -> Rc<RefCell<Option<CloseDecision>>> {
        let decision = Rc::new(RefCell::new(None));
        let sink = decision.clone();
        let parent = window.clone().upcast::<gtk::Widget>();
        let handle = handle.clone();
        gtk::glib::spawn_future_local(async move {
            let decided = CloseGuard::run(&parent, std::slice::from_ref(&handle), scope, &mut HashSet::new()).await;
            sink.replace(Some(decided));
        });
        decision
    }

    /// Wait for an alert with `heading` other than `seen`, and answer
    /// it with `response`. Returns the alert answered.
    fn answer_next(
        window: &adw::Window,
        heading: &str,
        response: &str,
        seen: Option<&adw::AlertDialog>,
    ) -> adw::AlertDialog {
        let mut shown = None;
        wait_until(WAIT, || {
            shown = visible_alert(window)
                .filter(|alert| alert.heading().as_deref() == Some(heading) && Some(alert) != seen);
            shown.is_some()
        })
        .unwrap_or_else(|_| panic!("no “{heading}” alert"));
        assert!(answer(window, response));
        shown.expect("the alert")
    }

    fn decided(decision: &Rc<RefCell<Option<CloseDecision>>>) -> CloseDecision {
        wait_until(WAIT, || decision.borrow().is_some()).expect("the guard to decide");
        decision.borrow().expect("a decision")
    }

    fn rolled_back() -> DriverError {
        DriverError::RolledBack {
            statement_index: 0,
            source: Box::new(DriverError::server("duplicate key")),
        }
    }

    #[gtk4::test]
    fn cancel_keeps_window() {
        let workspace = Workspace::open(ConnectionScript::default());
        let window = window();

        let decision = guard(&window, &workspace.handle, CloseScope::Window);
        answer_next(&window, "Save Changes?", "cancel", None);

        assert_eq!(decided(&decision), CloseDecision::Cancelled);
        assert_eq!(workspace.tracker.pending_state(), PendingState::Unsaved);
        assert_eq!(CallCounters::get(&workspace.counters().write_batch), 0);
    }

    #[gtk4::test]
    fn discard_closes() {
        let workspace = Workspace::open(ConnectionScript::default());
        let window = window();

        let decision = guard(&window, &workspace.handle, CloseScope::Window);
        answer_next(&window, "Save Changes?", "discard", None);

        assert_eq!(decided(&decision), CloseDecision::Approved);
        assert_eq!(workspace.tracker.pending_state(), PendingState::Clean);
        assert!(workspace.events.borrow().iter().any(|event| matches!(
            event,
            WorkspaceEvent::Discarded { tabs, reload: false } if tabs == &[workspace.tab]
        )));
    }

    #[gtk4::test]
    fn save_closes_once_the_save_lands() {
        let mut script = ConnectionScript::default();
        script
            .write_batch
            .always(FakeReply::ok(WriteReport::new(vec![Some(1)])));
        let workspace = Workspace::open(script);
        let window = window();

        let decision = guard(&window, &workspace.handle, CloseScope::Window);
        answer_next(&window, "Save Changes?", "save", None);

        assert_eq!(decided(&decision), CloseDecision::Approved);
        assert_eq!(workspace.tracker.pending_state(), PendingState::Clean);
        assert_eq!(CallCounters::get(&workspace.counters().write_batch), 1);
        assert_eq!(
            workspace.settled_in_prompt(),
            [true],
            "the prompt's save settled outside it"
        );
    }

    #[gtk4::test]
    fn a_save_left_running_by_keep_open_settles_outside_the_prompt() {
        let mut script = ConnectionScript::default();
        script
            .write_batch
            .always(FakeReply::StoppedWith(Err(DriverError::RolledBack {
                statement_index: 0,
                source: Box::new(DriverError::Cancelled),
            })));
        let workspace = Workspace::open(script);
        let window = window();

        let decision = guard(&window, &workspace.handle, CloseScope::Window);
        answer_next(&window, "Save Changes?", "save", None);
        answer_next(&window, "Saving Changes", "keep", None);
        assert_eq!(decided(&decision), CloseDecision::Cancelled);
        workspace.handle.stop_saves(CloseScope::Window);
        workspace.settle();

        assert_eq!(workspace.settled_in_prompt(), [false]);
    }

    #[gtk4::test]
    fn rolled_back_save_represents() {
        let mut script = ConnectionScript::default();
        script.write_batch.always(FakeReply::err(rolled_back()));
        let workspace = Workspace::open(script);
        let window = window();

        let decision = guard(&window, &workspace.handle, CloseScope::Window);
        let first = answer_next(&window, "Save Changes?", "save", None);
        answer_next(&window, "Save Changes?", "cancel", Some(&first));

        assert_eq!(decided(&decision), CloseDecision::Cancelled);
        assert_eq!(CallCounters::get(&workspace.counters().write_batch), 1);
        assert_eq!(workspace.tracker.pending_state(), PendingState::Unsaved);
    }

    /// The save lands only once the dialog is up, so a slow machine
    /// cannot settle it inside the quiet period the dialog waits out.
    #[gtk4::test]
    fn in_flight_save_waiting_dialog_force_closes_on_settle() {
        let release = CancellationToken::new();
        let mut script = ConnectionScript::default();
        script.write_batch.always(FakeReply::UntilReleased {
            release: release.clone(),
            outcome: Ok(WriteReport::new(vec![Some(1)])),
        });
        let workspace = Workspace::open(script);
        let window = window();
        assert!(matches!(workspace.start().as_slice(), [SaveStart::Started(_)]));

        let decision = guard(&window, &workspace.handle, CloseScope::Window);
        wait_until(WAIT, || {
            visible_alert(&window).is_some_and(|alert| alert.heading().as_deref() == Some("Saving Changes"))
        })
        .expect("the waiting dialog");
        assert!(
            decision.borrow().is_none(),
            "the guard decided with the save still running"
        );
        release.cancel();

        assert_eq!(decided(&decision), CloseDecision::Approved);
        crate::test_support::drain_main_context();
        assert!(visible_alert(&window).is_none(), "the waiting dialog stayed up");
        assert_eq!(workspace.tracker.pending_state(), PendingState::Clean);
    }

    #[gtk4::test]
    fn unknown_reload_cancels_close_and_write_batch_count_stays_one() {
        let mut script = ConnectionScript::default();
        script
            .write_batch
            .always(FakeReply::err(DriverError::CommitOutcomeUnknown {
                token: None,
                source: Box::new(DriverError::ConnectionLost {
                    during: LossPhase::Commit,
                }),
            }));
        let workspace = Workspace::open(script);
        let window = window();
        workspace.save();
        assert!(matches!(
            workspace.tracker.pending_state(),
            PendingState::OutcomeUnknown(_)
        ));

        let decision = guard(&window, &workspace.handle, CloseScope::Window);
        answer_next(&window, "Save Result Unknown", "reload", None);

        assert_eq!(decided(&decision), CloseDecision::Cancelled);
        assert_eq!(CallCounters::get(&workspace.counters().write_batch), 1);
        assert_eq!(workspace.tracker.pending_state(), PendingState::Clean);
        assert!(
            workspace
                .events
                .borrow()
                .iter()
                .any(|event| matches!(event, WorkspaceEvent::Discarded { reload: true, .. }))
        );
    }

    #[gtk4::test]
    fn stop_saving_settles_and_reevaluates() {
        let mut script = ConnectionScript::default();
        script
            .write_batch
            .always(FakeReply::StoppedWith(Err(DriverError::RolledBack {
                statement_index: 0,
                source: Box::new(DriverError::Cancelled),
            })));
        let workspace = Workspace::open(script);
        let window = window();
        assert!(matches!(workspace.start().as_slice(), [SaveStart::Started(_)]));

        let decision = guard(&window, &workspace.handle, CloseScope::Window);
        answer_next(&window, "Saving Changes", "stop", None);
        answer_next(&window, "Save Changes?", "cancel", None);

        assert_eq!(decided(&decision), CloseDecision::Cancelled);
        let observed = workspace.fake.connection.observed_cancels("write_batch");
        assert!(!observed.is_empty(), "the write never ran");
        assert!(
            observed.iter().all(|cancel| cancel.is_cancelled()),
            "the write never saw the stop"
        );
        assert_eq!(workspace.handle.ledger().in_flight(), 0);
        assert_eq!(workspace.tracker.pending_state(), PendingState::Unsaved);
        assert!(visible_alert(&window).is_none(), "a waiting dialog stayed up");
    }

    #[gtk4::test]
    fn window_close_asks_about_open_editor_transactions_once() {
        let workspace = Workspace::open(ConnectionScript::default());
        workspace.open_transaction_tab();
        let window = window();

        let decision = guard(&window, &workspace.handle, CloseScope::Window);
        answer_next(&window, "Close With Open Transactions?", "close", None);
        answer_next(&window, "Save Changes?", "discard", None);

        assert_eq!(decided(&decision), CloseDecision::Approved);
    }

    #[gtk4::test]
    fn an_open_transaction_cancel_keeps_the_window() {
        let workspace = Workspace::open(ConnectionScript::default());
        workspace.handle.discard(&[workspace.tab], false);
        workspace.open_transaction_tab();
        let window = window();

        let decision = guard(&window, &workspace.handle, CloseScope::Window);
        answer_next(&window, "Close With Open Transactions?", "cancel", None);

        assert_eq!(decided(&decision), CloseDecision::Cancelled);
    }

    #[gtk4::test]
    fn a_tab_close_asks_only_about_that_tab() {
        let workspace = Workspace::open(ConnectionScript::default());
        let editor = workspace.open_transaction_tab();
        let window = window();

        let decision = guard(&window, &workspace.handle, CloseScope::Tab(editor));
        answer_next(&window, "Close With Open Transactions?", "close", None);

        assert_eq!(decided(&decision), CloseDecision::Approved);
        assert_eq!(workspace.tracker.pending_state(), PendingState::Unsaved);
    }

    #[gtk4::test]
    fn close_guard_save_also_reviews() {
        let mut script = ConnectionScript::default();
        script.write_batch.always(FakeReply::ok(WriteReport::new(vec![None])));
        let workspace = Workspace::open_structure(script, edited_table(without_n));
        let window = window();

        let decision = guard(&window, &workspace.handle, CloseScope::Window);
        let asked = answer_next(&window, "Save Changes?", "save", None);
        answer_next(&window, "Save 1 Change to “t”?", "apply", Some(&asked));

        assert_eq!(decided(&decision), CloseDecision::Approved);
        assert_eq!(CallCounters::get(&workspace.counters().write_batch), 1);
        assert_eq!(workspace.structure.pending_state(), PendingState::Clean);
    }

    #[gtk4::test]
    fn a_declined_review_keeps_the_window_open_without_an_alert() {
        let workspace = Workspace::open_structure(ConnectionScript::default(), edited_table(without_n));
        let window = window();

        let decision = guard(&window, &workspace.handle, CloseScope::Window);
        let asked = answer_next(&window, "Save Changes?", "save", None);
        answer_next(&window, "Save 1 Change to “t”?", "cancel", Some(&asked));

        assert_eq!(decided(&decision), CloseDecision::Cancelled);
        crate::test_support::drain_main_context();
        assert!(
            visible_alert(&window).is_none(),
            "a declined review was reported as a failure"
        );
        assert_eq!(CallCounters::get(&workspace.counters().write_batch), 0);
        assert_eq!(workspace.structure.pending_state(), PendingState::Unsaved);
    }

    #[gtk4::test]
    fn a_declined_review_stops_the_saves_after_it() {
        let workspace = Workspace::open_structure(ConnectionScript::default(), edited_table(without_n));
        let second = workspace.add_structure_tab("u", edited_table(without_n));
        let window = window();

        let decision = guard(&window, &workspace.handle, CloseScope::Window);
        let asked = answer_next(&window, "Save Changes?", "save", None);
        answer_next(&window, "Save 1 Change to “t”?", "cancel", Some(&asked));

        assert_eq!(decided(&decision), CloseDecision::Cancelled);
        crate::test_support::drain_main_context();
        assert!(visible_alert(&window).is_none(), "the next tab's review opened");
        assert_eq!(CallCounters::get(&workspace.counters().write_batch), 0);
        assert_eq!(second.pending_state(), PendingState::Unsaved);
    }

    fn wait_to_drop(workspace: &Workspace, table: &str) {
        workspace
            .handle
            .catalog()
            .stage_drop(tablepro_core::meta::TableRef::unqualified(table));
    }

    #[gtk4::test]
    fn waiting_drops_are_asked_about_with_the_tabs_and_discard_forgets_them() {
        let workspace = Workspace::open(ConnectionScript::default());
        wait_to_drop(&workspace, "users");
        let window = window();
        let asked: Vec<String> = workspace.handle.dirty_tabs().into_iter().map(|tab| tab.title).collect();
        assert_eq!(asked, ["t", "Drop users"]);

        let kept = guard(&window, &workspace.handle, CloseScope::Window);
        let first = answer_next(&window, "Save Changes?", "cancel", None);
        assert_eq!(decided(&kept), CloseDecision::Cancelled);
        assert_eq!(workspace.handle.catalog().len(), 1);

        let discarded = guard(&window, &workspace.handle, CloseScope::Window);
        answer_next(&window, "Save Changes?", "discard", Some(&first));
        assert_eq!(
            decided(&discarded),
            CloseDecision::Approved,
            "a second question was asked"
        );
        assert!(workspace.handle.catalog().is_empty());
        assert_eq!(CallCounters::get(&workspace.counters().write_batch), 0);
    }

    #[gtk4::test]
    fn closing_one_tab_does_not_ask_about_a_waiting_drop() {
        let workspace = Workspace::open(ConnectionScript::default());
        workspace.handle.discard(&[workspace.tab], false);
        wait_to_drop(&workspace, "users");
        let window = window();

        let decision = guard(&window, &workspace.handle, CloseScope::Tab(workspace.tab));

        assert_eq!(decided(&decision), CloseDecision::Approved);
        assert_eq!(workspace.handle.catalog().len(), 1);
    }

    #[gtk4::test]
    fn save_runs_the_drops_after_the_rows_and_closes_once_both_landed() {
        let mut script = ConnectionScript::default();
        script
            .write_batch
            .always(FakeReply::ok(WriteReport::new(vec![Some(1)])));
        let workspace = Workspace::open(script);
        wait_to_drop(&workspace, "a");
        wait_to_drop(&workspace, "b");
        let window = window();

        let decision = guard(&window, &workspace.handle, CloseScope::Window);
        answer_next(&window, "Save Changes?", "save", None);

        assert_eq!(decided(&decision), CloseDecision::Approved);
        assert_eq!(workspace.tracker.pending_state(), PendingState::Clean);
        assert!(workspace.handle.catalog().is_empty());
        assert_eq!(
            CallCounters::get(&workspace.counters().write_batch),
            2,
            "one write for the rows, and one for both drops"
        );
        let settled: Vec<&str> = workspace
            .events
            .borrow()
            .iter()
            .filter_map(|event| match event {
                WorkspaceEvent::SaveSettled { .. } => Some("rows"),
                WorkspaceEvent::CatalogSaveSettled { in_prompt: true, .. } => Some("drops"),
                _ => None,
            })
            .collect();
        assert_eq!(settled, ["rows", "drops"]);
    }

    #[gtk4::test]
    fn a_failed_row_save_leaves_the_drops_waiting() {
        let mut script = ConnectionScript::default();
        script.write_batch.always(FakeReply::err(rolled_back()));
        let workspace = Workspace::open(script);
        wait_to_drop(&workspace, "users");
        let window = window();

        let decision = guard(&window, &workspace.handle, CloseScope::Window);
        let first = answer_next(&window, "Save Changes?", "save", None);
        answer_next(&window, "Save Changes?", "cancel", Some(&first));

        assert_eq!(decided(&decision), CloseDecision::Cancelled);
        assert_eq!(
            CallCounters::get(&workspace.counters().write_batch),
            1,
            "a drop ran after a save that did not land"
        );
        assert_eq!(workspace.handle.catalog().len(), 1);
    }

    #[gtk4::test]
    fn stop_saving_rolls_the_drops_back_and_keeps_them_waiting() {
        let mut script = ConnectionScript::default();
        script
            .write_batch
            .always(FakeReply::StoppedWith(Err(DriverError::RolledBack {
                statement_index: 0,
                source: Box::new(DriverError::Cancelled),
            })));
        let workspace = Workspace::open(script);
        workspace.handle.discard(&[workspace.tab], false);
        wait_to_drop(&workspace, "users");
        let (handle, window) = (workspace.handle.clone(), window());
        let parent = window.clone().upcast::<gtk::Widget>();
        gtk::glib::spawn_future_local(async move { handle.save_catalog(&parent).await });
        wait_until(WAIT, || CallCounters::get(&workspace.counters().write_batch) == 1).expect("the drop to be sent");
        assert!(workspace.handle.catalog().is_saving());

        workspace
            .handle
            .stop_saves(CloseScope::Tab(workspace.handle.catalog_tab()));

        wait_until(WAIT, || workspace.handle.ledger().in_flight() == 0).expect("the save to settle");
        assert!(!workspace.handle.catalog().is_saving());
        assert_eq!(workspace.handle.catalog_locked(), None);
        assert_eq!(workspace.handle.catalog_titles(), ["Drop users"]);
    }

    #[gtk4::test]
    fn an_unknown_outcome_of_the_drops_locks_save_until_they_are_discarded() {
        let mut script = ConnectionScript::default();
        script
            .write_batch
            .always(FakeReply::err(DriverError::CommitOutcomeUnknown {
                token: None,
                source: Box::new(DriverError::ConnectionLost {
                    during: LossPhase::Commit,
                }),
            }));
        let workspace = Workspace::open(script);
        workspace.handle.discard(&[workspace.tab], false);
        wait_to_drop(&workspace, "users");
        let window = window();

        let kept = guard(&window, &workspace.handle, CloseScope::Window);
        answer_next(&window, "Save Changes?", "save", None);
        let first = answer_next(&window, "Save Result Unknown", "cancel", None);
        assert_eq!(decided(&kept), CloseDecision::Cancelled);
        assert_eq!(workspace.handle.catalog_locked(), Some(SaveRejection::OutcomeUnknown));
        let parent = window.clone().upcast::<gtk::Widget>();
        let handle = workspace.handle.clone();
        let again = crate::test_support::finish_on_main(WAIT, async move { handle.save_catalog(&parent).await })
            .expect("the save to be refused");
        assert_eq!(again, SaveStart::Rejected(SaveRejection::OutcomeUnknown));

        let discarded = guard(&window, &workspace.handle, CloseScope::Window);
        answer_next(&window, "Save Result Unknown", "discard", Some(&first));
        assert_eq!(decided(&discarded), CloseDecision::Approved);
        assert!(workspace.handle.catalog().is_empty());
        assert_eq!(workspace.handle.catalog_locked(), None);
        assert_eq!(CallCounters::get(&workspace.counters().write_batch), 1);
    }
}
