//! A connection's other databases open beside it and live and go with
//! its session (0030).

use std::time::Duration;

use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use libadwaita::prelude::*;
use tablepro_core::WriteReport;
use tablepro_session::SessionKey;
use tablepro_session::fakes::FakeEstablish;
use tablepro_test_support::{CallCounters, CloseBehaviour, ConnectionScript, FakeReply};

use super::{Script, TestWindow, WAIT, editors, pick_level, refused};
use crate::test_support::{drain_main_context, wait_until};
use crate::ui::SessionWindowInput;
use crate::workspace::{answer, visible_alert};

const ANALYTICS: &str = "analytics";

/// A server connection whose password is stored, which another of its
/// databases opens with, unasked. `establish` is what each connect gets
/// before the test's connection from then on.
fn network_window(name: &str, establish: Vec<FakeEstablish>) -> TestWindow {
    network_window_with(
        name,
        Script {
            establish,
            ..Script::default()
        },
    )
}

fn network_window_with(name: &str, script: Script) -> TestWindow {
    let test = TestWindow::with_script(
        name,
        Script {
            network: true,
            ..script
        },
    );
    let (vault, id) = (test.vault.clone(), test.saved.id);
    crate::test_support::finish_on_main(WAIT, async move {
        tablepro_core::credentials::SecretVault::store(
            &*vault,
            id,
            tablepro_core::credentials::SecretKind::DatabasePassword,
            &secrecy::SecretString::from("s3cret"),
            "label",
        )
        .await
    })
    .expect("the store to end")
    .expect("the password stored");
    test
}

fn connect(test: &TestWindow) {
    test.window
        .send(SessionWindowInput::OpenSaved(Box::new(test.saved.clone())));
    test.wait_for_page("workspace");
}

fn analytics(test: &TestWindow) -> SessionKey {
    SessionKey::SavedIn {
        id: test.saved.id,
        database: ANALYTICS.to_owned(),
    }
}

/// A connection that answers what a workspace asks as it opens.
fn answering() -> FakeEstablish {
    FakeEstablish::Connect(answering_script())
}

fn answering_script() -> ConnectionScript {
    let mut connection = ConnectionScript::default();
    connection.probe.always(FakeReply::ok(()));
    connection.list_schemas.always(FakeReply::ok(Vec::new()));
    connection.list_objects.always(FakeReply::ok(Vec::new()));
    connection
}

/// The connection connects; another of its databases never answers
/// until its open is stopped.
fn opening_never_ends() -> Vec<FakeEstablish> {
    vec![answering(), FakeEstablish::UntilCancelled]
}

#[gtk4::test]
fn another_database_opens_beside_the_connection_and_goes_with_it() {
    let test = network_window("OtherDatabase", Vec::new());
    connect(&test);
    let sibling = analytics(&test);

    test.window.open_database(test.saved.id, ANALYTICS.to_owned());

    wait_until(WAIT, || test.window.held_session(&sibling).is_some()).expect("the database to open");
    let session = test.window.held_session(&sibling).expect("the database's session");
    assert_eq!(session.database(), Some(ANALYTICS));
    let calls = test.connector.calls();
    assert!(
        !calls.last().expect("a connect for the database").attended,
        "opening the database asked for a secret"
    );
    assert_eq!(test.window.workspaces().len(), 2, "the database has no workspace");

    test.window.open_database(test.saved.id, ANALYTICS.to_owned());
    drain_main_context();
    assert_eq!(
        test.connector.calls().len(),
        calls.len(),
        "the open database opened again"
    );

    test.window.send(SessionWindowInput::DisconnectSession(test.key()));
    wait_until(WAIT, || test.window.held_session(&sibling).is_none()).expect("the database to go with it");
    assert_eq!(test.services.sessions.window_for(&sibling), None);
}

/// A database still opening when its connection disconnects stops, and
/// its key is free for the next connect to open it again.
#[gtk4::test]
fn a_database_still_opening_goes_with_its_connection() {
    let test = network_window("OtherDatabaseOpening", opening_never_ends());
    connect(&test);
    let sibling = analytics(&test);
    test.window.open_database(test.saved.id, ANALYTICS.to_owned());
    wait_until(WAIT, || test.connector.calls().len() == 2).expect("the database to start opening");
    assert_eq!(
        test.services.sessions.window_for(&sibling),
        Some(test.window.id()),
        "the opening holds no claim"
    );

    test.window.send(SessionWindowInput::DisconnectSession(test.key()));

    wait_until(WAIT, || test.services.sessions.window_for(&sibling).is_none()).expect("the opening to let its key go");
    connect(&test);
    test.window.open_database(test.saved.id, ANALYTICS.to_owned());
    wait_until(WAIT, || test.window.held_session(&sibling).is_some()).expect("the database to open again");
}

/// Closing the window stops a database still opening and lets its key
/// go.
#[gtk4::test]
fn a_database_still_opening_goes_with_the_window() {
    let test = network_window("OtherDatabaseWindowClosed", opening_never_ends());
    connect(&test);
    let sibling = analytics(&test);
    test.window.open_database(test.saved.id, ANALYTICS.to_owned());
    wait_until(WAIT, || test.connector.calls().len() == 2).expect("the database to start opening");

    test.window.close();

    wait_until(WAIT, || test.services.sessions.window_for(&sibling).is_none()).expect("the opening to let its key go");
}

/// A level on the other side of Read-Only reconnects the connection, and
/// its other databases open again beside it at that level.
#[gtk4::test]
fn read_only_reopens_the_other_databases_at_the_new_level() {
    let test = network_window("OtherDatabaseReadOnly", Vec::new());
    connect(&test);
    let sibling = analytics(&test);
    test.window.open_database(test.saved.id, ANALYTICS.to_owned());
    wait_until(WAIT, || test.window.held_session(&sibling).is_some()).expect("the database to open");
    let before = test.window.held_session(&sibling).expect("the database's session");

    pick_level(&test, "read-only");

    wait_until(WAIT, || {
        test.window
            .held_session(&sibling)
            .is_some_and(|session| !std::sync::Arc::ptr_eq(&session, &before))
    })
    .expect("the database to open again");
    let reopened = test.window.held_session(&sibling).expect("the database's session");
    assert_eq!(reopened.safe_mode(), tablepro_core::SafeModeLevel::ReadOnly);
    let request = test.connector.calls().pop().expect("the database's connect").request;
    assert!(request.workspace_settings.read_only);
}

/// A reconnect for Read-Only that fails keeps the connection's other
/// databases with its failure, and Try Again opens them beside it again.
#[gtk4::test]
fn a_failed_reconnect_reopens_the_other_databases_on_retry() {
    let test = network_window("OtherDatabaseRetry", vec![answering(), answering(), refused()]);
    connect(&test);
    let sibling = analytics(&test);
    test.window.open_database(test.saved.id, ANALYTICS.to_owned());
    wait_until(WAIT, || test.window.held_session(&sibling).is_some()).expect("the database to open");

    pick_level(&test, "read-only");
    test.wait_for_page("connect-failed");
    assert!(test.window.held_session(&sibling).is_none());
    test.window.send(SessionWindowInput::RetryConnect);

    wait_until(WAIT, || test.window.held_session(&sibling).is_some()).expect("the database to open again");
}

/// A level picked while one of the connection's other databases is in
/// front is the connection's, and moves every one of its sessions.
#[gtk4::test]
fn a_level_picked_in_another_database_moves_the_connection() {
    let test = network_window("OtherDatabaseLevel", Vec::new());
    connect(&test);
    let sibling = analytics(&test);
    test.window.open_database(test.saved.id, ANALYTICS.to_owned());
    wait_until(WAIT, || test.window.held_session(&sibling).is_some()).expect("the database to open");

    test.window.send(SessionWindowInput::SetSafeMode {
        key: sibling.clone(),
        level: tablepro_core::SafeModeLevel::Alert,
    });

    for key in [test.key(), sibling] {
        wait_until(WAIT, || {
            test.window
                .held_session(&key)
                .is_some_and(|session| session.safe_mode() == tablepro_core::SafeModeLevel::Alert)
        })
        .unwrap_or_else(|_| panic!("{key:?} kept its level"));
    }
    assert_eq!(test.connector.calls().len(), 2, "a level that writes reconnected");
}

fn on_engine(name: &str, dialect: std::sync::Arc<dyn tablepro_core::dialect::SqlDialect>) -> TestWindow {
    network_window_with(
        name,
        Script {
            connection: ConnectionScript {
                dialect,
                ..ConnectionScript::default()
            },
            ..Script::default()
        },
    )
}

/// Each editor tab of the connection, `count` of them, moved to
/// `ANALYTICS` from the editor bar.
fn move_new_tabs(test: &TestWindow, count: usize) -> Vec<crate::ui::editor::SqlEditor> {
    let connection = crate::ui::session_target::to_variant(&test.key());
    for _ in 0..count {
        WidgetExt::activate_action(&test.window, "win.new-query-in", Some(&connection)).expect("win.new-query-in");
    }
    wait_until(WAIT, || editors(&test.window).len() == count).expect("the tabs");
    let tabs = editors(&test.window);
    for editor in &tabs {
        WidgetExt::activate_action(editor, "editor.database", Some(&ANALYTICS.to_variant())).expect("editor.database");
    }
    tabs
}

/// Tabs moved to a database whose engine's catalog holds only the
/// connection's own read that database's session, which opens once for
/// all of them.
#[gtk4::test]
fn tabs_moved_to_another_database_read_its_session() {
    let test = on_engine(
        "FollowDatabase",
        std::sync::Arc::new(tablepro_driver_postgres::PgDialect::new(
            &tablepro_core::ServerInfo::new("PostgreSQL", "18.0", 18, 0, 0),
        )),
    );
    connect(&test);
    let sibling = analytics(&test);

    let tabs = move_new_tabs(&test, 2);

    wait_until(WAIT, || test.window.held_session(&sibling).is_some()).expect("the database to open");
    wait_until(WAIT, || {
        tabs.iter()
            .all(|editor| editor.followed_catalog().as_deref() == Some(ANALYTICS))
    })
    .expect("every moved tab to read the database's catalog");
    assert_eq!(test.connector.calls().len(), 2, "the database opened once per tab");
}

/// An engine whose connection lists every database already opens no
/// session for a moved tab.
#[gtk4::test]
fn a_tab_moved_where_the_catalog_lists_every_database_opens_nothing() {
    let test = on_engine(
        "FollowDatabaseListed",
        std::sync::Arc::new(tablepro_driver_mysql::MySqlDialect::new(
            tablepro_driver_mysql::MySqlFlavour::MySql,
            &tablepro_core::ServerInfo::new("MySQL", "8.4.0", 8, 4, 0),
        )),
    );
    connect(&test);

    let tabs = move_new_tabs(&test, 1);
    drain_main_context();

    assert!(
        test.window.held_session(&analytics(&test)).is_none(),
        "the database opened"
    );
    assert_eq!(test.connector.calls().len(), 1, "a session opened for the database");
    assert_eq!(tabs[0].followed_catalog(), None);
    assert_eq!(selected_session(&test), Some(test.key()));
}

fn postgres() -> std::sync::Arc<dyn tablepro_core::dialect::SqlDialect> {
    std::sync::Arc::new(tablepro_driver_postgres::PgDialect::new(
        &tablepro_core::ServerInfo::new("PostgreSQL", "18.0", 18, 0, 0),
    ))
}

/// A PostgreSQL connection that writes what it is sent and answers what
/// a workspace asks as it opens.
fn writing_postgres() -> ConnectionScript {
    let mut connection = answering_script();
    connection.dialect = postgres();
    connection
        .write_batch
        .always(FakeReply::ok(WriteReport::new(vec![None])));
    connection
}

/// A PostgreSQL connection whose own session writes what it is sent,
/// and whose `ANALYTICS` takes `close` to close. `later` answers the
/// connects after those two.
fn dropping_window(name: &str, close: CloseBehaviour, later: Vec<FakeEstablish>) -> TestWindow {
    let mut database = answering_script();
    database.dialect = postgres();
    database.close = close;
    let mut establish = vec![
        FakeEstablish::Connect(writing_postgres()),
        FakeEstablish::Connect(database),
    ];
    establish.extend(later);
    network_window_with(
        name,
        Script {
            establish,
            connection: ConnectionScript {
                dialect: postgres(),
                ..ConnectionScript::default()
            },
            ..Script::default()
        },
    )
}

/// The connection's own session, which drops its other databases while
/// one of them can be in front.
fn root(test: &TestWindow) -> crate::ui::workspace::Workspace {
    test.window
        .workspaces()
        .into_iter()
        .find(|workspace| workspace.key().as_ref() == Some(&test.key()))
        .expect("the connection's workspace")
}

/// Confirm the drop as `confirm_dropping_analytics` does, and save it from
/// the connection's bar, which shows over the tabs of the database too.
fn save_dropping_analytics(test: &TestWindow, edited: bool) -> SessionKey {
    let sibling = confirm_dropping_analytics(test, edited);
    save_waiting_drop(test);
    sibling
}

fn save_waiting_drop(test: &TestWindow) {
    let root = root(test);
    let handle = root.handle().expect("the connection's handle");
    wait_until(WAIT, || handle.catalog_titles() == ["Drop database analytics"]).expect("the drop to wait");
    let bar = root.imp().pending_bar.get();
    wait_until(WAIT, || bar.imp().revealer.reveals_child()).expect("the bar");
    bar.imp().save_button.emit_clicked();
}

/// Open `ANALYTICS` beside the connection, with an unsaved edit in it
/// when `edited`, then confirm Drop Database on its row.
fn confirm_dropping_analytics(test: &TestWindow, edited: bool) -> SessionKey {
    connect(test);
    let sibling = analytics(test);
    test.window.open_database(test.saved.id, ANALYTICS.to_owned());
    wait_until(WAIT, || test.window.held_session(&sibling).is_some()).expect("the database to open");
    if edited {
        let held = test
            .window
            .workspaces()
            .into_iter()
            .find(|workspace| workspace.key().as_ref() == Some(&sibling))
            .expect("the database's workspace");
        super::sessions::edit_a_table(&held, "events");
    }

    test.window.send(SessionWindowInput::DropDatabaseIn(sibling.clone()));
    wait_for_alert(test, "Drop Database “analytics”?");
    assert!(answer(&test.window, "drop"));
    sibling
}

fn wait_for_alert(test: &TestWindow, heading: &str) {
    wait_until(WAIT, || {
        visible_alert(&test.window).is_some_and(|alert| alert.heading().as_deref() == Some(heading))
    })
    .unwrap_or_else(|_| panic!("no alert {heading:?}"));
}

fn sent_drop(connection: &tablepro_test_support::FakeConnection) -> bool {
    connection
        .observed_sql("write_batch")
        .iter()
        .flatten()
        .any(|sql| sql.contains("DROP DATABASE \"analytics\""))
}

/// The server refuses to drop a database a session is on, so the
/// window's own session there closes, down to its last connection,
/// before the DROP leaves (0034).
#[gtk4::test]
fn dropping_another_database_closes_it_through_its_prompts_first() {
    let test = dropping_window(
        "DropOtherDatabase",
        CloseBehaviour::Delay(Duration::from_millis(300)),
        Vec::new(),
    );
    let sibling = save_dropping_analytics(&test, true);
    wait_for_alert(&test, "Save Changes?");
    let connections = test.connector.connections();
    let (connection, database) = (connections[0].clone(), connections[1].clone());

    assert!(answer(&test.window, "discard"));

    wait_until(WAIT, || sent_drop(&connection)).expect("the drop");
    assert!(
        database.close_finished(),
        "the drop left before the database's session closed"
    );
    assert!(test.window.held_session(&sibling).is_none());
    assert_eq!(test.services.sessions.window_for(&sibling), None);
}

/// Confirming the drop closes nothing: the database stays open, and
/// closing its connection asks about the drop with the rest.
#[gtk4::test]
fn a_waiting_drop_leaves_the_database_open_until_save() {
    let test = dropping_window("DropOtherDatabaseWaits", CloseBehaviour::Immediate, Vec::new());
    let sibling = confirm_dropping_analytics(&test, false);
    let handle = root(&test).handle().expect("the connection's handle");
    wait_until(WAIT, || !handle.catalog_titles().is_empty()).expect("the drop to wait");
    drain_main_context();

    assert!(
        test.window.held_session(&sibling).is_some(),
        "the database closed before Save"
    );
    let connection = test.connector.connections()[0].clone();
    test.window.send(SessionWindowInput::DisconnectSession(test.key()));
    wait_for_alert(&test, "Save Changes?");
    assert!(answer(&test.window, "discard"));
    test.wait_for_page("picker");
    assert!(!sent_drop(&connection), "a discarded drop ran");
}

/// The close prompt's Save drops the database through its session's
/// close, without a second prompt that would wait for the first.
#[gtk4::test]
fn save_in_the_close_prompt_drops_a_database_that_is_open() {
    let test = dropping_window("DropOtherDatabaseOnClose", CloseBehaviour::Immediate, Vec::new());
    confirm_dropping_analytics(&test, false);
    let handle = root(&test).handle().expect("the connection's handle");
    wait_until(WAIT, || !handle.catalog_titles().is_empty()).expect("the drop to wait");
    let connection = test.connector.connections()[0].clone();

    test.window.send(SessionWindowInput::DisconnectSession(test.key()));
    wait_for_alert(&test, "Save Changes?");
    assert!(answer(&test.window, "save"));

    test.wait_for_page("picker");
    assert!(sent_drop(&connection), "the connection closed without the drop");
}

#[gtk4::test]
fn a_cancelled_prompt_drops_nothing() {
    let test = dropping_window("DropOtherDatabaseCancelled", CloseBehaviour::Immediate, Vec::new());
    let sibling = save_dropping_analytics(&test, true);
    wait_for_alert(&test, "Save Changes?");

    assert!(answer(&test.window, "cancel"));
    wait_until(WAIT, || visible_alert(&test.window).is_none()).expect("the prompt to close");
    drain_main_context();

    let connection = test.connector.connections()[0].clone();
    assert_eq!(CallCounters::get(&connection.counters().write_batch), 0);
    assert!(
        test.window.held_session(&sibling).is_some(),
        "a cancelled prompt closed the database"
    );
    let handle = root(&test).handle().expect("the connection's handle");
    wait_until(WAIT, || handle.ledger().in_flight() == 0).expect("the save to end");
    assert_eq!(
        handle.catalog_titles(),
        ["Drop database analytics"],
        "a cancelled prompt lost the drop"
    );
}

/// The connection disconnected and connected again while the database
/// was closing: Stop Saving ends the drop's save, and the new session,
/// perhaps to another server by now, was never asked to drop anything.
#[gtk4::test]
fn a_drop_never_runs_on_a_session_opened_again_under_the_same_key() {
    let test = dropping_window(
        "DropAfterReconnect",
        CloseBehaviour::Delay(Duration::from_secs(6)),
        vec![FakeEstablish::Connect(writing_postgres())],
    );
    save_dropping_analytics(&test, false);
    let database = test.connector.connections()[1].clone();
    wait_until(WAIT, || database.is_closed()).expect("the database to start closing");

    test.window.send(SessionWindowInput::DisconnectSession(test.key()));
    wait_for_alert(&test, "Saving Changes");
    assert!(answer(&test.window, "stop"));
    wait_for_alert(&test, "Save Changes?");
    assert!(answer(&test.window, "discard"));
    test.wait_for_page("picker");
    connect(&test);
    assert!(
        !database.close_finished(),
        "the database closed before the connection came back, so nothing was tested"
    );

    wait_until(WAIT, || database.close_finished()).expect("the database to close");
    let dropped = wait_until(Duration::from_millis(500), || {
        test.connector
            .connections()
            .iter()
            .any(|connection| sent_drop(connection))
    });
    assert!(dropped.is_err(), "a drop confirmed on the old session ran");
}

/// Neither Open Database… nor a tab moving there opens a database on its
/// way to a drop; once the drop has run, it opens again.
#[gtk4::test]
fn a_database_on_its_way_to_a_drop_does_not_open_again() {
    let mut reopened = answering_script();
    reopened.dialect = postgres();
    let test = dropping_window(
        "DropReservesTheDatabase",
        CloseBehaviour::Delay(Duration::from_secs(2)),
        vec![FakeEstablish::Connect(reopened)],
    );
    let sibling = save_dropping_analytics(&test, false);
    wait_until(WAIT, || test.window.held_session(&sibling).is_none()).expect("the database to close");
    let connection = test.connector.connections()[0].clone();
    let connects = test.connector.calls().len();
    let refused = || {
        test.window
            .toast_titles()
            .iter()
            .any(|title| title == "“analytics” is being dropped, so it cannot open.")
    };
    assert!(!refused());

    test.window.open_database(test.saved.id, ANALYTICS.to_owned());
    drain_main_context();

    assert_eq!(
        test.connector.calls().len(),
        connects,
        "the database opened while it was being dropped"
    );
    assert!(refused(), "nothing says why the database does not open");
    assert_eq!(test.services.sessions.window_for(&sibling), None);
    wait_until(WAIT, || sent_drop(&connection)).expect("the drop");
    wait_until(WAIT, || {
        test.window.open_database(test.saved.id, ANALYTICS.to_owned());
        test.window.held_session(&sibling).is_some()
    })
    .expect("the database to open once the drop ran");
}

#[test]
fn a_drop_offers_neither_the_connections_database_nor_the_servers_own() {
    let databases = [
        tablepro_core::meta::SchemaInfo {
            name: "postgres".to_owned(),
            is_default: true,
            is_system: false,
        },
        tablepro_core::meta::SchemaInfo {
            name: "template1".to_owned(),
            is_default: false,
            is_system: false,
        },
        tablepro_core::meta::SchemaInfo {
            name: "rdsadmin".to_owned(),
            is_default: false,
            is_system: true,
        },
        tablepro_core::meta::SchemaInfo {
            name: "shop".to_owned(),
            is_default: false,
            is_system: false,
        },
        tablepro_core::meta::SchemaInfo {
            name: "analytics".to_owned(),
            is_default: false,
            is_system: false,
        },
    ];

    let offered =
        super::super::other_databases::droppable(&databases, Some("analytics"), |name| name.starts_with("template"));

    assert_eq!(offered, ["shop"]);
}

fn selected_session(test: &TestWindow) -> Option<SessionKey> {
    test.window.shell()?.tree()?.selected_session()
}

fn database_state(test: &TestWindow, key: &SessionKey) -> Option<(bool, bool)> {
    test.window.shell()?.tree()?.database_state(key)
}

fn analytics_row(test: &TestWindow, state: Option<(bool, bool)>) -> bool {
    database_state(test, &analytics(test)) == state
}

/// The action a closed database's row fires, and what the row says until
/// the database is open.
#[gtk4::test]
fn a_databases_row_opens_it_beside_the_connection() {
    let mut script = answering_script();
    script.dialect = postgres();
    script.list_databases.always(FakeReply::ok(server_databases()));
    let test = network_window_with(
        "SidebarDatabaseRow",
        Script {
            establish: vec![
                FakeEstablish::Connect(script.clone()),
                FakeEstablish::Late {
                    after: Duration::from_millis(250),
                    script: script.clone(),
                },
            ],
            connection: script,
            ..Script::default()
        },
    );
    connect(&test);
    wait_until(WAIT, || analytics_row(&test, Some((false, false)))).expect("the closed database's row");
    let sibling = analytics(&test);
    assert_eq!(test.connector.calls().len(), 1, "listing a database opened it");

    WidgetExt::activate_action(
        &test.window,
        "win.open-database",
        Some(&crate::ui::session_target::to_variant(&sibling)),
    )
    .expect("win.open-database");

    wait_until(WAIT, || analytics_row(&test, Some((false, true)))).expect("the row to say it opens");
    wait_until(WAIT, || analytics_row(&test, Some((true, false)))).expect("the row to say it is open");
    assert!(test.window.held_session(&sibling).is_some());

    test.window.send(SessionWindowInput::DisconnectSession(sibling));
    wait_until(WAIT, || analytics_row(&test, Some((false, false)))).expect("the row to stay, closed");
}

/// Its row is the connection's, whose own session reads the list.
#[gtk4::test]
fn refreshing_another_database_lists_the_servers_databases_again() {
    let mut script = answering_script();
    script.dialect = postgres();
    script.list_databases.always(FakeReply::ok(server_databases()));
    let test = network_window_with(
        "SidebarRefreshSibling",
        Script {
            connection: script,
            ..Script::default()
        },
    );
    connect(&test);
    let sibling = analytics(&test);
    test.window.open_database(test.saved.id, ANALYTICS.to_owned());
    wait_until(WAIT, || test.window.held_session(&sibling).is_some()).expect("the sibling");
    let listed = |at: usize| CallCounters::get(&test.connector.connections()[at].counters().list_databases);
    wait_until(WAIT, || listed(0) == 1).expect("the first list");

    test.window.send(SessionWindowInput::RefreshIn(sibling));

    wait_until(WAIT, || listed(0) == 2).expect("the connection to list them again");
    assert_eq!(listed(1), 0, "the other database's session listed them too");
}

/// Save drops a database that is still opening once its open has
/// stopped, and its row stops saying it opens.
#[gtk4::test]
fn a_database_dropped_while_it_opens_stops_saying_so() {
    let test = network_window_with(
        "SidebarDropOpening",
        Script {
            establish: vec![
                FakeEstablish::Connect(writing_postgres()),
                FakeEstablish::UntilCancelled,
            ],
            ..Script::default()
        },
    );
    connect(&test);
    test.window.open_database(test.saved.id, ANALYTICS.to_owned());
    wait_until(WAIT, || analytics_row(&test, Some((false, true)))).expect("the row to say it opens");
    let connection = test.connector.connections()[0].clone();

    test.window.send(SessionWindowInput::DropDatabaseIn(analytics(&test)));
    wait_for_alert(&test, "Drop Database “analytics”?");
    assert!(answer(&test.window, "drop"));
    save_waiting_drop(&test);

    wait_until(WAIT, || sent_drop(&connection)).expect("the drop");
    assert!(!analytics_row(&test, Some((false, true))), "the row still opens");
}

fn server_databases() -> Vec<tablepro_core::meta::SchemaInfo> {
    let mut databases = default_database();
    databases.push(tablepro_core::meta::SchemaInfo {
        name: ANALYTICS.to_owned(),
        is_default: false,
        is_system: false,
    });
    databases
}

fn query_in(test: &TestWindow, key: &SessionKey) -> (libadwaita::TabPage, crate::ui::editor::SqlEditor) {
    let shell = test.window.shell().expect("the shell");
    let count = shell.tab_view().n_pages();
    WidgetExt::activate_action(
        &test.window,
        "win.new-query-in",
        Some(&crate::ui::session_target::to_variant(key)),
    )
    .expect("new query");
    wait_until(WAIT, || shell.tab_view().n_pages() == count + 1).expect("the query tab");
    let page = shell.tab_view().selected_page().expect("the selected page");
    let editor = crate::test_support::descendants(&page.child())
        .into_iter()
        .chain([page.child()])
        .find_map(|widget| widget.downcast::<crate::ui::editor::SqlEditor>().ok())
        .expect("the editor");
    (page, editor)
}

#[gtk4::test]
fn the_sidebar_selects_a_moved_query_tabs_database_when_its_tab_is_selected() {
    let test = on_engine("SidebarMovedTab", postgres());
    connect(&test);
    let (moved_page, moved) = query_in(&test, &test.key());
    let (home_page, _) = query_in(&test, &test.key());
    moved.move_to_database(ANALYTICS);
    wait_until(WAIT, || moved.followed_catalog().as_deref() == Some(ANALYTICS)).expect("the sibling catalog");
    assert_eq!(
        selected_session(&test),
        Some(test.key()),
        "a background move stole selection"
    );
    let view = test.window.shell().expect("the shell").tab_view();
    view.set_selected_page(&moved_page);
    wait_until(WAIT, || selected_session(&test) == Some(analytics(&test))).expect("the database row");
    view.set_selected_page(&home_page);
    wait_until(WAIT, || selected_session(&test) == Some(test.key())).expect("the owner row");
    view.set_selected_page(&moved_page);
    wait_until(WAIT, || selected_session(&test) == Some(analytics(&test))).expect("the database row again");
    moved.move_to_database(&test.saved.database);
    wait_until(WAIT, || selected_session(&test) == Some(test.key())).expect("a return home without switching tabs");
}

#[gtk4::test]
fn the_sidebar_follows_a_sibling_owned_query_to_another_database_and_home() {
    let test = on_engine("SidebarSiblingTab", postgres());
    connect(&test);
    test.window.open_database(test.saved.id, ANALYTICS.to_owned());
    wait_until(WAIT, || test.window.held_session(&analytics(&test)).is_some()).expect("the sibling");
    let (_, editor) = query_in(&test, &analytics(&test));
    let reports = SessionKey::SavedIn {
        id: test.saved.id,
        database: "reports".to_owned(),
    };
    editor.move_to_database("reports");
    wait_until(WAIT, || selected_session(&test) == Some(reports.clone())).expect("another database's row");
    wait_until(WAIT, || editor.followed_catalog().as_deref() == Some("reports")).expect("its catalog");
    editor.move_to_database(&test.saved.database);
    wait_until(WAIT, || selected_session(&test) == Some(test.key())).expect("the root connection's row");
    wait_until(WAIT, || {
        editor.followed_catalog().as_deref() == Some(test.saved.database.as_str())
    })
    .expect("the root catalog");
    editor.move_to_database(ANALYTICS);
    wait_until(WAIT, || selected_session(&test) == Some(analytics(&test))).expect("the owner's row");
    assert_eq!(editor.followed_catalog(), None, "the owner's catalog needs no override");
}

#[gtk4::test]
fn the_sidebar_follows_a_moved_tab_after_its_database_opens_late() {
    let mut script = answering_script();
    script.dialect = postgres();
    let test = network_window_with(
        "SidebarLateDatabase",
        Script {
            establish: vec![
                FakeEstablish::Connect(script.clone()),
                FakeEstablish::Late {
                    after: Duration::from_millis(250),
                    script: script.clone(),
                },
            ],
            connection: script,
            ..Script::default()
        },
    );
    connect(&test);
    let (_, editor) = query_in(&test, &test.key());
    editor.move_to_database(ANALYTICS);
    wait_until(WAIT, || selected_session(&test) == Some(analytics(&test))).expect("the late database row");
}

#[gtk4::test]
fn a_failed_database_open_keeps_the_moved_tabs_owner_selected() {
    let mut script = answering_script();
    script.dialect = postgres();
    let test = network_window_with(
        "SidebarFailedDatabase",
        Script {
            establish: vec![
                FakeEstablish::Connect(script.clone()),
                FakeEstablish::Fail(tablepro_session::ConnectError::Driver(
                    tablepro_core::DriverError::Protocol("unavailable".to_owned()),
                )),
            ],
            connection: script,
            ..Script::default()
        },
    );
    connect(&test);
    let (_, editor) = query_in(&test, &test.key());
    editor.move_to_database(ANALYTICS);
    wait_until(WAIT, || {
        test.connector.calls().len() == 2 && test.services.sessions.window_for(&analytics(&test)).is_none()
    })
    .expect("the failed open to release its claim");
    assert_eq!(selected_session(&test), Some(test.key()));
    assert_ne!(
        database_state(&test, &analytics(&test)),
        Some((false, true)),
        "the row still says the database opens"
    );
}

#[gtk4::test]
fn closing_and_reopening_a_moved_tabs_database_refreshes_the_selected_row() {
    let test = on_engine("SidebarClosedDatabase", postgres());
    connect(&test);
    let (page, editor) = query_in(&test, &test.key());
    editor.move_to_database(ANALYTICS);
    wait_until(WAIT, || selected_session(&test) == Some(analytics(&test))).expect("the database row");
    test.window
        .send(SessionWindowInput::DisconnectSession(analytics(&test)));
    wait_until(WAIT, || test.window.held_session(&analytics(&test)).is_none()).expect("the sibling closed");
    assert_eq!(
        test.window.shell().expect("the shell").tab_view().selected_page(),
        Some(page)
    );
    assert_eq!(selected_session(&test), Some(test.key()));
    test.window.open_database(test.saved.id, ANALYTICS.to_owned());
    wait_until(WAIT, || selected_session(&test) == Some(analytics(&test))).expect("the reopened database row");
}

fn unnamed_root(name: &str, setup: impl FnOnce(&mut ConnectionScript)) -> TestWindow {
    let mut root = answering_script();
    root.dialect = postgres();
    setup(&mut root);
    let mut sibling = answering_script();
    sibling.dialect = postgres();
    sibling.list_databases.always(FakeReply::ok(Vec::new()));
    let mut test = network_window_with(
        name,
        Script {
            establish: vec![FakeEstablish::Connect(root)],
            connection: sibling,
            ..Script::default()
        },
    );
    test.saved.database.clear();
    test.services
        .storage
        .connections()
        .upsert_blocking(test.saved.clone())
        .expect("save the unnamed connection");
    connect(&test);
    test.window.open_database(test.saved.id, ANALYTICS.to_owned());
    wait_until(WAIT, || test.window.held_session(&analytics(&test)).is_some()).expect("the sibling");
    test
}

fn default_database() -> Vec<tablepro_core::meta::SchemaInfo> {
    vec![tablepro_core::meta::SchemaInfo {
        name: "app".to_owned(),
        is_default: true,
        is_system: false,
    }]
}

#[gtk4::test]
fn a_sibling_tab_returns_to_the_unnamed_roots_default_database_without_another_connection() {
    let test = unnamed_root("SidebarServerDefault", |root| {
        root.list_databases.always(FakeReply::ok(default_database()));
    });
    let root = test.window.held_session(&test.key()).expect("the root session");
    assert!(root.database().is_none_or(str::is_empty));
    let (_, editor) = query_in(&test, &analytics(&test));

    editor.move_to_database("app");

    wait_until(WAIT, || {
        selected_session(&test) == Some(test.key())
            && editor
                .catalog_session()
                .is_some_and(|catalog| std::sync::Arc::ptr_eq(&catalog, &root))
    })
    .expect("the root row and its catalog");
    assert_eq!(
        test.connector.calls().len(),
        2,
        "the server's default database opened twice"
    );
}

#[gtk4::test]
fn a_default_database_lookup_cannot_open_a_sibling_after_its_connection_closes() {
    let release = tokio_util::sync::CancellationToken::new();
    let gate = release.clone();
    let test = unnamed_root("SidebarDefaultAfterClose", move |root| {
        // The first is for the connection's row; the lookup under test waits.
        root.list_databases.once(FakeReply::ok(default_database()));
        root.list_databases.always(FakeReply::UntilReleased {
            release: gate,
            outcome: Ok(default_database()),
        });
    });
    let root = test.window.held_session(&test.key()).expect("the root session");
    let old = std::sync::Arc::downgrade(&root);
    let counters = test.connector.connections()[0].counters();
    wait_until(WAIT, || CallCounters::get(&counters.list_databases) == 1).expect("the initial sidebar database list");
    let (_, editor) = query_in(&test, &analytics(&test));
    editor.move_to_database("reports");
    wait_until(WAIT, || CallCounters::get(&counters.list_databases) == 2).expect("the root metadata lookup to start");
    drop(root);

    test.window.send(SessionWindowInput::DisconnectSession(test.key()));
    test.wait_for_page("picker");
    release.cancel();

    wait_until(WAIT, || old.upgrade().is_none()).expect("the old session and its lookup to be released");
    assert_eq!(test.connector.calls().len(), 2, "a late lookup opened another database");
    assert!(test.window.workspaces().is_empty());
    assert!(
        test.services
            .sessions
            .window_for(&SessionKey::SavedIn {
                id: test.saved.id,
                database: "reports".to_owned(),
            })
            .is_none()
    );
}
