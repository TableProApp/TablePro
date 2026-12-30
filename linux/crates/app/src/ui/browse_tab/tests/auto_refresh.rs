use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::subclass::prelude::ObjectSubclassIsExt;
use tablepro_core::{DriverError, LossPhase, QueryResult};
use tablepro_session::fakes::FakeEstablish;
use tablepro_test_support::{CallCounters, ConnectionScript, FakeReply};

use super::super::PagingInput;
use super::{
    Harness, Opening, RowTotal, Shown, TabStores, WAIT, full_page, key, not_null_name, rename, rows, rows_from,
    serving_table, text,
};
use crate::test_support::{drain_main_context, wait_until};

// Long enough that only the test ticks.
const INTERVAL: u64 = 300;

struct Watched {
    _window: Shown,
    transaction: Rc<Cell<bool>>,
    harness: Harness,
}

impl Watched {
    // A table on screen, loaded and counted, with Auto Refresh on.
    fn open(script: ConnectionScript, reconnects: impl IntoIterator<Item = FakeEstablish>) -> Self {
        let transaction = Rc::new(Cell::new(false));
        let opening = Opening {
            transaction: transaction.clone(),
            ..Opening::users()
        };
        let harness = Harness::open_configured(script, reconnects, opening, TabStores::new());
        let window = Shown::new(harness.tab());
        wait_until(WAIT, || harness.tab().is_mapped()).expect("the tab on screen");
        wait_until(WAIT, || {
            let model = harness.tab().imp().model.borrow();
            model
                .as_ref()
                .is_some_and(|model| model.page.is_some() && matches!(model.total, RowTotal::Exact(_)))
        })
        .expect("the page and its count");
        harness.tab().send(PagingInput::SetAutoRefresh(INTERVAL));
        Self {
            _window: window,
            transaction,
            harness,
        }
    }

    fn tick(&self) {
        self.harness.tab().send(PagingInput::AutoRefreshTick);
    }

    // A tick whose read is on its way.
    fn tick_reading(&self) {
        let before = self.reads();
        self.tick();
        wait_until(WAIT, || self.reads() == before + 1).expect("the tick reads the page");
    }

    fn reads(&self) -> usize {
        CallCounters::get(&self.harness.connection.counters().query_bound)
    }

    fn stopped(&self) -> usize {
        CallCounters::get(&self.harness.connection.counters().stopped)
    }

    // The interval the menu checks.
    fn interval(&self) -> u64 {
        let model = self.harness.tab().imp().model.borrow();
        let action = &model.as_ref().expect("the tab has a model").actions.auto_refresh;
        let state = action.state().expect("a stateful action");
        state.get::<u64>().expect("an interval")
    }

    // Why the menu says Auto Refresh waits.
    fn note(&self) -> Option<String> {
        let menu = self.harness.tab().imp().auto_refresh_menu.get().expect("the submenu");
        (menu.n_items() > 1).then(|| {
            menu.item_link(1, "section")
                .and_then(|notes| notes.item_attribute_value(0, "label", None))
                .and_then(|label| label.get::<String>())
                .expect("a note")
        })
    }

    fn is_stale(&self) -> bool {
        self.harness.tab().imp().stale_banner.is_revealed()
    }

    fn paginator(&self) -> String {
        let pager_bar = self.harness.tab().imp().pager_bar.get();
        pager_bar.imp().paginator_label.label().to_string()
    }
}

fn first_then(first: QueryResult, next: FakeReply<QueryResult>) -> ConnectionScript {
    let mut script = serving_table();
    script.query_bound.once(FakeReply::ok(first)).always(next);
    script
}

fn late(page: QueryResult) -> FakeReply<QueryResult> {
    FakeReply::Late {
        after: Duration::from_millis(300),
        outcome: Ok(page),
    }
}

// Long enough for the late page to have come back.
fn settle() {
    std::thread::sleep(Duration::from_millis(500));
    drain_main_context();
}

#[gtk4::test]
fn a_tick_shows_the_new_rows_and_keeps_the_selection_by_key() {
    let next = rows_from(1, &["Grace", "Edsger"]);
    let watched = Watched::open(first_then(rows(&["Ada", "Grace"]), FakeReply::ok(next)), []);
    watched.harness.select(1..2);

    watched.tick();

    wait_until(WAIT, || watched.harness.shown() == text(&["Grace", "Edsger"])).expect("the new rows");
    let selected = watched.harness.grid().selected_rows();
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].key(), Some(key(1)));
}

#[gtk4::test]
fn a_selected_row_that_is_gone_is_no_longer_counted() {
    let watched = Watched::open(first_then(rows(&["a", "b", "c"]), FakeReply::ok(rows(&["a"]))), []);
    watched.harness.select(0..3);
    let label = watched.harness.tab().imp().selection_label.get();
    wait_until(WAIT, || label.label() == "3 selected").expect("the count of the selection");

    watched.tick();

    wait_until(WAIT, || watched.harness.shown().len() == 1).expect("the new rows");
    assert_eq!(watched.harness.grid().selected_count(), 1);
    assert!(!label.is_visible());
}

#[gtk4::test]
fn a_tick_that_finds_the_same_rows_says_nothing() {
    let page = rows(&["Ada", "Grace"]);
    let watched = Watched::open(first_then(page.clone(), late(page)), []);
    let before = watched.paginator();

    watched.tick_reading();
    assert!(!watched.harness.tab().is_loading(), "a tick showed the tab as loading");
    settle();

    assert_eq!(watched.paginator(), before);
}

#[gtk4::test]
fn a_page_that_shrank_corrects_the_count() {
    let watched = Watched::open(first_then(rows(&["Ada", "Grace"]), FakeReply::ok(rows(&["Ada"]))), []);

    watched.tick();

    wait_until(WAIT, || watched.harness.shown().len() == 1).expect("the new rows");
    let label = watched.paginator();
    assert!(label.starts_with("Rows 1 – 1 of 1"), "{label}");
}

#[gtk4::test]
fn unsaved_changes_hold_the_tick_and_the_menu_says_so() {
    let watched = Watched::open(first_then(rows(&["Ada"]), FakeReply::ok(rows(&["theirs"]))), []);
    let harness = &watched.harness;
    harness.apply_delta(&harness.tracker.apply(rename(0, "Ada", "Ada Lovelace")));

    watched.tick();
    settle();

    assert_eq!(watched.reads(), 1);
    assert_eq!(
        watched.note().as_deref(),
        Some("Auto Refresh waits while there are unsaved changes.")
    );
    assert_eq!(watched.interval(), INTERVAL);
}

#[gtk4::test]
fn an_open_transaction_holds_the_tick_until_it_ends() {
    let watched = Watched::open(first_then(rows(&["Ada"]), FakeReply::ok(rows(&["Grace"]))), []);
    watched.transaction.set(true);

    watched.tick();
    settle();
    assert_eq!(watched.reads(), 1);
    assert_eq!(
        watched.note().as_deref(),
        Some("Auto Refresh waits while a transaction is open.")
    );

    watched.transaction.set(false);
    watched.tick();
    wait_until(WAIT, || watched.harness.shown() == text(&["Grace"])).expect("the read after the transaction");
    assert_eq!(watched.note(), None);
}

#[gtk4::test]
fn an_edit_made_during_the_read_keeps_the_rows_it_was_made_on() {
    let watched = Watched::open(first_then(rows(&["Ada"]), late(rows(&["theirs"]))), []);
    let harness = &watched.harness;
    watched.tick_reading();

    harness.apply_delta(&harness.tracker.apply(rename(0, "Ada", "Ada Lovelace")));
    settle();

    assert_eq!(harness.shown(), text(&["Ada"]));
    assert_eq!(harness.tracker.pending_count(), 1);
}

#[gtk4::test]
fn turning_the_page_or_filtering_replaces_the_read() {
    for (input, asked_for) in [
        (PagingInput::NextPage, full_page(100)),
        (
            PagingInput::FilterApplied(not_null_name()),
            rows_from(100, &["filtered"]),
        ),
    ] {
        let mut script = serving_table();
        script.count_rows.always(FakeReply::ok(1_000));
        script
            .query_bound
            .once(FakeReply::ok(full_page(0)))
            .once(FakeReply::UntilStopped)
            .always(FakeReply::ok(asked_for));
        let watched = Watched::open(script, []);
        watched.tick_reading();

        watched.harness.tab().send(input);

        wait_until(WAIT, || watched.stopped() == 1).expect("the read to stop");
        wait_until(WAIT, || {
            let shown = watched.harness.saved_rows();
            shown.first().and_then(|row| row.key()) == Some(key(100))
        })
        .expect("the page asked for");
        assert_eq!(watched.interval(), INTERVAL);
    }
}

#[gtk4::test]
fn a_tab_that_leaves_the_screen_stops_its_read_and_starts_no_other() {
    let watched = Watched::open(first_then(rows(&["Ada"]), FakeReply::UntilStopped), []);
    watched.tick_reading();

    watched.harness.tab().set_visible(false);
    wait_until(WAIT, || watched.stopped() == 1).expect("the read to stop");
    watched.tick();
    settle();

    assert_eq!(watched.reads(), 2);
    assert_eq!(watched.interval(), INTERVAL);
}

#[gtk4::test]
fn turning_auto_refresh_off_stops_the_read() {
    let watched = Watched::open(first_then(rows(&["Ada"]), FakeReply::UntilStopped), []);
    watched.tick_reading();

    watched.harness.tab().send(PagingInput::SetAutoRefresh(0));

    wait_until(WAIT, || watched.stopped() == 1).expect("the read to stop");
    assert_eq!(watched.interval(), 0);
}

#[gtk4::test]
fn a_refused_read_keeps_the_rows_and_turns_auto_refresh_off() {
    let refused = FakeReply::err(DriverError::server("denied"));
    let watched = Watched::open(first_then(rows(&["Ada"]), refused), []);

    watched.tick();

    wait_until(WAIT, || watched.is_stale()).expect("the banner");
    assert_eq!(watched.harness.shown(), text(&["Ada"]));
    assert_eq!(watched.interval(), 0);
}

#[gtk4::test]
fn a_lost_connection_leaves_auto_refresh_on_for_the_next_one() {
    let lost = FakeReply::err(DriverError::ConnectionLost {
        during: LossPhase::Statement,
    });
    let mut second = serving_table();
    second.query_bound.always(FakeReply::ok(rows(&["after"])));
    let watched = Watched::open(first_then(rows(&["before"]), lost), [FakeEstablish::Connect(second)]);
    let session = watched.harness.session.clone();

    watched.tick();
    wait_until(WAIT, || {
        session.link_generation().get() == 1 && session.health().borrow().is_online()
    })
    .expect("the reconnect");
    drain_main_context();
    assert!(!watched.is_stale());
    assert_eq!(watched.interval(), INTERVAL);

    watched.tick();
    wait_until(WAIT, || watched.harness.shown() == text(&["after"])).expect("the rows of the new connection");
}
