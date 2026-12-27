use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gtk4 as gtk;
use gtk4::prelude::*;
use libadwaita as adw;
use tablepro_core::admin::ProcessActivity;
use tablepro_core::column::{ColumnType, ResultColumn};
use tablepro_core::{DriverError, EditorSession, QueryResult, ResultBatch, ResultEvent, ServerInfo, Value};
use tablepro_driver_mysql::{MySqlDialect, MySqlFlavour};
use tablepro_driver_postgres::PgDialect;
use tablepro_test_support::{CallCounters, ConnectionScript, FakeEditorSession, FakeReply, FakeRun, Replies};
use tokio_util::sync::CancellationToken;

use super::process_row::{LockRow, ProcessRow};
use super::view::{EMPTY, ERROR, LOCKS_EMPTY, LOCKS_ERROR, LOCKS_TABLE, TABLE};
use super::*;
use crate::test_support::{
    FakeSession, OwnedWindow, access_keys, assert_button_access_keys, descendants, drain_main_context, respond,
    test_runtime, wait_until,
};
use crate::ui::a11y::holds_focus;
use crate::workspace::visible_alert;

const WAIT: Duration = Duration::from_secs(10);
const LIST: &str = "pg_stat_activity";
const LOCKS: &str = "pg_locks";
const UPTIME: &str = "pg_postmaster_start_time";
const TERMINATE: &str = "pg_terminate_backend";

fn process(id: i64, session_key: Option<&str>, seconds: i64) -> ServerProcess {
    ServerProcess {
        session_key: session_key.map(str::to_owned),
        statement_key: session_key.map(|_| "first".to_owned()),
        seconds: Some(seconds),
        state: session_key.map(|_| "active".to_owned()),
        query: Some("SELECT 1".to_owned()),
        activity: ProcessActivity::Running,
        ..ServerProcess::new(id)
    }
}

fn list_of(processes: &[ServerProcess]) -> ProcessList {
    ProcessList {
        columns: vec![ProcessColumn::Id, ProcessColumn::Seconds, ProcessColumn::Query],
        processes: processes.to_vec(),
    }
}

#[test]
fn every_interval_is_found_again_by_its_place() {
    assert_eq!(RefreshInterval::default(), RefreshInterval::FiveSeconds);
    assert_eq!(RefreshInterval::Off.duration(), None);
    for interval in RefreshInterval::ALL {
        assert_eq!(RefreshInterval::from_index(interval.index()), interval);
    }
}

#[test]
fn a_duration_shows_hours_only_past_the_first() {
    assert_eq!(duration_text(-5), "0:00");
    assert_eq!(duration_text(9), "0:09");
    assert_eq!(duration_text(125), "2:05");
    assert_eq!(duration_text(3661), "1:01:01");
}

#[test]
fn equal_rows_sort_by_id_and_key() {
    let rows = [
        process(9, Some("b"), 5),
        process(3, Some("c"), 5),
        process(3, Some("a"), 5),
    ];

    let sorted = sort_processes(
        &rows,
        Some(ProcessOrder {
            column: ProcessColumn::Seconds,
            ascending: false,
        }),
    );

    let places: Vec<_> = sorted.iter().map(|row| (row.id, row.session_key.as_deref())).collect();
    assert_eq!(places, [(3, Some("a")), (3, Some("c")), (9, Some("b"))]);
}

#[test]
fn the_selection_follows_the_session_and_not_its_id() {
    let mut state = ProcessesState::new(RefreshInterval::Off);
    let (first, second) = (process(7, Some("a"), 12), process(8, Some("b"), 4));
    state.apply_list(list_of(&[first.clone(), second.clone()]));
    state.selected = Some(first.clone());

    state.apply_list(list_of(&[second.clone(), first]));
    assert_eq!(state.selected_index(), Some(1));

    state.apply_list(list_of(&[second, process(7, Some("c"), 1)]));
    assert_eq!(state.selected, None, "a later session took the selection with the id");
}

#[test]
fn a_read_asked_for_takes_over_one_on_the_timer() {
    let mut state = ProcessesState::new(RefreshInterval::Off);
    state.apply_list(list_of(&[]));

    let read = state.begin_read(ReadKind::Automatic).expect("a read");
    assert!(!state.is_reading_for_the_person());
    assert_eq!(state.begin_read(ReadKind::Automatic), None);
    assert_eq!(state.begin_read(ReadKind::Asked), None);

    assert!(state.is_reading_for_the_person());
    assert_eq!(state.finish_read(read), Some(ReadKind::Asked));
}

#[test]
fn a_read_from_before_an_action_never_lands() {
    let mut state = ProcessesState::new(RefreshInterval::Off);
    state.apply_list(list_of(&[]));
    let read = state.begin_read(ReadKind::Automatic).expect("a read");

    assert!(state.begin_action());

    assert_eq!(state.finish_read(read), None);
    assert_eq!(state.begin_read(ReadKind::Automatic), None, "a read raced the action");
    assert!(!state.begin_action(), "two actions at once");
    state.finish_action();
    assert!(state.begin_read(ReadKind::Automatic).is_some());
}

#[test]
fn an_action_is_over_once_a_list_shows_it() {
    let target = process(7, Some("a"), 30);
    let mut next = target.clone();
    next.statement_key = Some("second".to_owned());
    for (action, over) in [
        (ProcessAction::Terminate, vec![process(7, Some("b"), 1)]),
        (ProcessAction::Cancel, vec![next]),
    ] {
        let mut state = ProcessesState::new(RefreshInterval::Off);
        let awaited = Awaited {
            action,
            process: target.clone(),
        };
        state.awaited = Some(awaited.clone());

        assert_eq!(state.apply_list(list_of(std::slice::from_ref(&target))), None);
        assert_eq!(state.apply_list(list_of(&over)), Some(awaited));
        assert_eq!(state.awaited, None);
    }
}

#[test]
fn an_action_is_off_for_the_reason_that_holds() {
    let mut state = ProcessesState::new(RefreshInterval::Off);
    let refusal = |state: &ProcessesState, action| state.refusal(action, ProcessGate::Confirm);
    assert_eq!(refusal(&state, ProcessAction::Cancel), Some(Refusal::NothingSelected));

    let mut idle = process(7, Some("a"), 3);
    idle.activity = ProcessActivity::Idle;
    state.selected = Some(idle);
    assert_eq!(refusal(&state, ProcessAction::Cancel), Some(Refusal::NoStatement));
    assert_eq!(refusal(&state, ProcessAction::Terminate), None);
    assert_eq!(
        state.refusal(ProcessAction::Terminate, ProcessGate::Refuse),
        Some(Refusal::ReadOnly)
    );

    state.selected = Some(process(7, None, 3));
    assert_eq!(refusal(&state, ProcessAction::Terminate), Some(Refusal::Unidentified));
}

#[test]
fn a_replication_thread_is_not_a_session_whose_details_are_hidden() {
    let mut state = ProcessesState::new(RefreshInterval::Off);
    let mut replication = process(5, None, 3);
    replication.command = Some("Connect".to_owned());

    state.apply_list(list_of(&[replication]));
    assert!(!state.hides_details());

    state.apply_list(list_of(&[process(6, None, 3)]));
    assert!(state.hides_details());
}

#[test]
fn the_question_names_the_session_and_what_it_ran() {
    let mut idle = process(42, Some("a"), 3);
    idle.user = Some("app".to_owned());
    idle.application = Some("psql\u{202E}\nx".to_owned());
    idle.activity = ProcessActivity::Idle;
    idle.query = Some(format!("SELECT\n  '{}'", "a".repeat(300)));

    let question = wording::question("Prod", ProcessAction::Terminate, &idle, "SELECT end(42)");

    assert_eq!(question.heading, "Terminate Session 42?");
    assert!(question.destructive);
    assert_eq!(question.sql, "SELECT end(42)");
    let lines: Vec<&str> = question.body.lines().collect();
    assert!(lines[0].contains("“Prod”"), "{lines:?}");
    assert_eq!(lines[1..3], ["User: app", "Application: psql\\u{202E} x"]);
    assert!(lines[3].starts_with("Last query: SELECT 'aaa"), "{lines:?}");
    assert!(lines[3].ends_with('…'), "{lines:?}");
    assert_eq!(lines.len(), 4);
}

fn row(id: i64, key: &str, query: &str) -> Vec<Value> {
    let text = |value: &str| Value::Text(value.to_owned());
    vec![
        Value::Int(id),
        text(key),
        text("first"),
        text("app"),
        text("active"),
        Value::Int(7),
        text(query),
    ]
}

/// What PostgreSQL answers about another account's session to a login
/// without pg_read_all_stats.
fn hidden_row(id: i64) -> Vec<Value> {
    let text = |value: &str| Value::Text(value.to_owned());
    vec![
        Value::Int(id),
        Value::Null,
        Value::Null,
        text("other"),
        Value::Null,
        Value::Null,
        text("<insufficient privilege>"),
    ]
}

fn columns() -> Vec<ResultColumn> {
    [
        "process_id",
        "session_key",
        "statement_key",
        "user_name",
        "state",
        "seconds",
        "query_text",
    ]
    .into_iter()
    .map(|name| ResultColumn::new(name, ColumnType::untyped_text("text")))
    .collect()
}

fn listing(rows: &[Vec<Value>]) -> QueryResult {
    QueryResult::new(columns(), rows.to_vec())
}

fn script() -> ConnectionScript {
    let server = ServerInfo::new("PostgreSQL", "16.2", 16, 2, 0);
    let mut script = ConnectionScript {
        dialect: Arc::new(PgDialect::new(&server)),
        server_info: server,
        ..ConnectionScript::default()
    };
    script
        .query_bound
        .when_sql_contains(UPTIME, FakeReply::err(DriverError::server("no uptime")));
    script
}

fn script_with_uptime(seconds: i64) -> ConnectionScript {
    let server = ServerInfo::new("PostgreSQL", "16.2", 16, 2, 0);
    let mut script = ConnectionScript {
        dialect: Arc::new(PgDialect::new(&server)),
        server_info: server,
        ..ConnectionScript::default()
    };
    script
        .query_bound
        .when_sql_contains(UPTIME, FakeReply::ok(uptime_listing(seconds)));
    script
}

fn mysql_script() -> ConnectionScript {
    let server = ServerInfo::new("MySQL", "8.4.0", 8, 4, 0);
    ConnectionScript {
        dialect: Arc::new(MySqlDialect::new(MySqlFlavour::MySql, &server)),
        server_info: server,
        ..ConnectionScript::default()
    }
}

fn uptime_listing(seconds: i64) -> QueryResult {
    QueryResult::new(
        vec![ResultColumn::new("uptime", ColumnType::untyped_text("int8"))],
        vec![vec![Value::Int(seconds)]],
    )
}

fn lock_columns() -> Vec<ResultColumn> {
    [
        "pid",
        "blocked_by",
        "relation",
        "locktype",
        "mode",
        "seconds",
        "usename",
        "datname",
        "query",
    ]
    .into_iter()
    .map(|name| ResultColumn::new(name, ColumnType::untyped_text("text")))
    .collect()
}

fn lock_row(id: i64, blocked_by: &str, relation: Option<&str>, seconds: Option<i64>, query: &str) -> Vec<Value> {
    let opt = |value: Option<&str>| value.map_or(Value::Null, |text| Value::Text(text.to_owned()));
    vec![
        Value::Int(id),
        Value::Text(blocked_by.to_owned()),
        opt(relation),
        Value::Text("relation".to_owned()),
        Value::Text("AccessExclusiveLock".to_owned()),
        seconds.map_or(Value::Null, Value::Int),
        Value::Text("app".to_owned()),
        Value::Text("shop".to_owned()),
        Value::Text(query.to_owned()),
    ]
}

fn lock_listing(rows: &[Vec<Value>]) -> QueryResult {
    QueryResult::new(lock_columns(), rows.to_vec())
}

fn lock_wait(id: i64, blocked_by: Vec<i64>, relation: Option<&str>, seconds: Option<i64>, query: &str) -> LockWait {
    LockWait {
        id,
        blocked_by,
        relation: relation.map(str::to_owned),
        lock_type: Some("relation".to_owned()),
        mode: Some("AccessExclusiveLock".to_owned()),
        seconds,
        user: Some("app".to_owned()),
        database: Some("shop".to_owned()),
        query: Some(query.to_owned()),
    }
}

fn script_listing(rows: &[Vec<Value>]) -> ConnectionScript {
    let mut script = script();
    script.query_bound.always(FakeReply::ok(listing(rows)));
    script
}

/// An editor connection that lists `now` and answers a terminate with
/// `end`.
fn editor(script: &mut ConnectionScript, now: &[Vec<Value>], end: FakeRun) -> Arc<FakeEditorSession> {
    let mut runs = Replies::default();
    runs.when_sql_contains(LIST, answering(columns(), now.to_vec()))
        .when_sql_contains(TERMINATE, end);
    let editor = Arc::new(FakeEditorSession::new(runs));
    let opened: Arc<dyn EditorSession> = editor.clone();
    script.open_editor_session.always(FakeReply::ok(opened));
    editor
}

fn answering(columns: Vec<ResultColumn>, rows: Vec<Vec<Value>>) -> FakeRun {
    FakeRun::completed(vec![
        ResultEvent::ResultSetStarted {
            columns: columns.into(),
        },
        ResultEvent::Rows(ResultBatch::from_rows(rows)),
    ])
}

fn signalled() -> FakeRun {
    answering(
        vec![ResultColumn::new("reached", ColumnType::untyped_text("bool"))],
        vec![vec![Value::Text("t".to_owned())]],
    )
}

/// A tab in a window of its own, off the timer until a test selects it.
struct Shown {
    tab: ProcessesTab,
    window: OwnedWindow<adw::Window>,
    events: Rc<RefCell<Vec<ProcessesTabEvent>>>,
    fake: FakeSession,
    _runtime: crate::runtime::AppRuntime,
}

impl Drop for Shown {
    fn drop(&mut self) {
        self.tab.shutdown();
    }
}

impl Shown {
    fn open(script: ConnectionScript) -> Self {
        adw::init().expect("libadwaita initialises under the test backend");
        crate::register_test_resources();
        let runtime = test_runtime();
        let fake = FakeSession::start(script, [], runtime.tasks());
        let tab = ProcessesTab::new(ProcessesTabInit {
            session: fake.session.clone(),
            connection_name: "Prod".to_owned(),
            tasks: runtime.tasks(),
        });
        let events = Rc::new(RefCell::new(Vec::new()));
        let sink = events.clone();
        tab.connect_events(move |event| sink.borrow_mut().push(event));
        let window = adw::Window::builder()
            .default_width(900)
            .default_height(600)
            .content(tab.widget())
            .build();
        Self {
            tab,
            window: OwnedWindow::presented(window),
            events,
            fake,
            _runtime: runtime,
        }
    }

    /// Opened with its first list on screen.
    fn listed(script: ConnectionScript) -> Self {
        let shown = Self::open(script);
        shown.wait_for_page(TABLE);
        shown
    }

    fn inner(&self) -> &view::Inner {
        &self.tab.inner
    }

    fn page(&self) -> Option<String> {
        self.inner().stack.visible_child_name().map(Into::into)
    }

    fn wait_for_page(&self, page: &str) {
        wait_until(WAIT, || self.page().as_deref() == Some(page)).expect(page);
        drain_main_context();
    }

    fn reads(&self) -> usize {
        self.fake
            .connection
            .observed_sql("query_bound")
            .into_iter()
            .flatten()
            .filter(|sql| sql.contains(LIST) && !sql.contains(LOCKS))
            .count()
    }

    fn lock_reads(&self) -> usize {
        self.fake
            .connection
            .observed_sql("query_bound")
            .into_iter()
            .flatten()
            .filter(|sql| sql.contains(LOCKS))
            .count()
    }

    fn uptime_reads(&self) -> usize {
        self.fake
            .connection
            .observed_sql("query_bound")
            .into_iter()
            .flatten()
            .filter(|sql| sql.contains(UPTIME))
            .count()
    }

    /// Run the timer's read to its end.
    fn read_on_the_timer(&self) {
        self.tab.inner.read(ReadKind::Automatic);
        self.wait_for_the_read();
    }

    fn wait_for_the_read(&self) {
        wait_until(WAIT, || self.inner().state.borrow().reading.is_none()).expect("the read");
    }

    fn read_locks_on_the_timer(&self) {
        self.tab.inner.read(ReadKind::Automatic);
        self.wait_for_locks_read();
    }

    fn wait_for_locks_read(&self) {
        wait_until(WAIT, || self.inner().state.borrow().locks_reading.is_none()).expect("the locks read");
    }

    /// The banner over a list that could not be read again.
    fn stale_banner(&self) -> adw::Banner {
        descendants(&self.inner().root)
            .into_iter()
            .filter_map(|widget| widget.downcast::<adw::Banner>().ok())
            .find(|banner| banner.title() == "The sessions could not be read again.")
            .expect("the banner")
    }

    fn locks_stale_banner(&self) -> adw::Banner {
        descendants(&self.inner().root)
            .into_iter()
            .filter_map(|widget| widget.downcast::<adw::Banner>().ok())
            .find(|banner| banner.title() == "The lock waits could not be read again.")
            .expect("the locks banner")
    }

    fn row_at(&self, at: u32) -> ProcessRow {
        self.inner()
            .list
            .store
            .item(at)
            .and_downcast::<ProcessRow>()
            .expect("a row")
    }

    fn lock_row_at(&self, at: u32) -> LockRow {
        self.inner()
            .locks_list
            .store
            .item(at)
            .and_downcast::<LockRow>()
            .expect("a lock row")
    }

    fn select(&self, at: u32) {
        self.inner().list.selection.set_selected(at);
    }

    fn select_lock(&self, at: u32) {
        self.inner().locks_list.selection.set_selected(at);
    }

    fn show_locks(&self) {
        self.inner()
            .toolbar
            .view_toggle
            .set_active_name(Some(ActiveView::Locks.name()));
    }

    /// Press Terminate Session and wait for its question.
    fn ask_to_terminate(&self) -> adw::AlertDialog {
        self.select(0);
        self.inner().toolbar.terminate.emit_clicked();
        wait_until(WAIT, || visible_alert(&*self.window).is_some()).expect("the question");
        visible_alert(&*self.window).expect("the question")
    }

    fn wait_for_event(&self) -> ProcessesTabEvent {
        wait_until(WAIT, || !self.events.borrow().is_empty()).expect("an event");
        self.events.borrow_mut().remove(0)
    }

    fn wait_for_the_action(&self) {
        wait_until(WAIT, || !self.inner().state.borrow().acting).expect("the action to end");
    }
}

#[gtk4::test]
fn a_session_picked_shows_its_query_and_takes_both_actions() {
    let shown = Shown::listed(script_listing(&[row(101, "a", "SELECT pg_sleep(60)")]));
    let inner = shown.inner();
    assert_eq!(inner.toolbar.server.label(), "PostgreSQL 16.2");
    assert_eq!(inner.toolbar.status.label(), "1 session");
    assert!(!inner.toolbar.cancel.is_sensitive());
    assert_eq!(
        inner.toolbar.terminate.tooltip_text().as_deref(),
        Some("Select a session first.")
    );
    assert_eq!(shown.row_at(0).label(), "Session 101, app, active");

    shown.select(0);

    assert!(inner.query.pane.is_visible());
    let buffer = inner.query.view.buffer();
    assert_eq!(
        buffer.text(&buffer.start_iter(), &buffer.end_iter(), false),
        "SELECT pg_sleep(60)"
    );
    assert!(inner.toolbar.cancel.is_sensitive());
    assert!(inner.toolbar.terminate.is_sensitive());
    assert_eq!(inner.toolbar.terminate.tooltip_text(), None);
    assert_button_access_keys(&inner.root);
}

#[gtk4::test]
fn a_read_only_connection_says_why_the_actions_are_off() {
    let mut script = script_listing(&[row(101, "a", "SELECT 1")]);
    script.read_only = true;
    let shown = Shown::listed(script);

    shown.select(0);

    let toolbar = &shown.inner().toolbar;
    assert_eq!(toolbar.status.label(), "1 session, read-only connection");
    for button in [&toolbar.cancel, &toolbar.terminate] {
        assert!(!button.is_sensitive());
        assert_eq!(button.tooltip_text().as_deref(), Some("This connection is read-only."));
    }
}

#[gtk4::test]
fn a_read_on_the_timer_leaves_the_buttons_and_the_focus_alone() {
    let release = CancellationToken::new();
    let list = listing(&[row(101, "a", "SELECT 1")]);
    let mut script = script();
    script.query_bound.once(FakeReply::ok(list.clone()));
    script.query_bound.always(FakeReply::UntilReleased {
        release: release.clone(),
        outcome: Ok(list),
    });
    let shown = Shown::listed(script);
    shown.select(0);
    let toolbar = &shown.inner().toolbar;
    toolbar.terminate.grab_focus();
    assert!(holds_focus(&toolbar.terminate));

    shown.tab.inner.read(ReadKind::Automatic);
    wait_until(WAIT, || shown.reads() == 2).expect("the read on the timer");

    assert!(toolbar.cancel.is_sensitive() && toolbar.terminate.is_sensitive());
    assert_eq!(toolbar.status.label(), "1 session");
    release.cancel();
    shown.wait_for_the_read();
    assert!(holds_focus(&toolbar.terminate));
}

#[gtk4::test]
fn a_session_that_moves_keeps_its_row_its_selection_and_the_focus() {
    let (seven, eight) = (row(7, "a", "SELECT 7"), row(8, "b", "SELECT 8"));
    let mut later = seven.clone();
    later[5] = Value::Int(65);
    let mut script = script();
    script
        .query_bound
        .once(FakeReply::ok(listing(&[seven, eight.clone(), row(9, "c", "SELECT 9")])));
    script.query_bound.always(FakeReply::ok(listing(&[eight, later])));
    let shown = Shown::listed(script);
    let list = &shown.inner().list;
    let picked = shown.row_at(0);
    list.view.scroll_to(
        0,
        None,
        gtk::ListScrollFlags::FOCUS | gtk::ListScrollFlags::SELECT,
        None,
    );
    // The scroll marks the row the list focuses next; the grab carries
    // the focus there from outside the list.
    list.view.grab_focus();
    drain_main_context();
    assert!(holds_focus(&list.view));
    let focused = GtkWindowExt::focus(&*shown.window);

    shown.read_on_the_timer();
    drain_main_context();

    assert_eq!(list.store.n_items(), 2);
    assert_eq!(shown.row_at(1), picked, "the session got another row");
    assert_eq!(list.selection.selected(), 1);
    assert_eq!(
        GtkWindowExt::focus(&*shown.window),
        focused,
        "the focus left the session"
    );
    assert_eq!(
        picked.process().map(|process| process.seconds),
        Some(Some(65)),
        "the row kept the old list's time"
    );
}

#[gtk4::test]
fn a_query_that_goes_hands_the_focus_to_the_list_or_to_refresh() {
    let mut script = script();
    let (seven, eight) = (row(7, "a", "SELECT 7"), row(8, "b", "SELECT 8"));
    let lists = [vec![seven, eight.clone()], vec![eight], Vec::new()];
    for list in &lists {
        script.query_bound.once(FakeReply::ok(listing(list)));
    }
    let shown = Shown::listed(script);
    let inner = shown.inner();
    let (list, refresh) = (&inner.list.view, &inner.toolbar.refresh);
    for next in [list.upcast_ref::<gtk::Widget>(), refresh.upcast_ref()] {
        shown.select(0);
        drain_main_context();
        inner.query.view.grab_focus();
        assert!(holds_focus(&inner.query.pane));

        shown.read_on_the_timer();
        drain_main_context();

        assert!(!inner.query.pane.is_visible());
        assert!(holds_focus(next), "the focus left the sessions");
    }
    assert_eq!(shown.page().as_deref(), Some(EMPTY));
}

/// The narrowest window, as the workspace's tests measure it; the
/// header bar above the tab takes the rest of its height.
const FLOOR_WIDTH: i32 = 360;
const FLOOR_TAB_HEIGHT: i32 = 240;

#[gtk4::test]
fn the_tab_fits_the_narrowest_window() {
    let mut script = script_with_uptime(3 * 86_400 + 4 * 3_600);
    script
        .query_bound
        .once(FakeReply::ok(listing(&[row(101, "a", "SELECT 1"), hidden_row(102)])));
    script
        .query_bound
        .always(FakeReply::err(DriverError::server("no list")));
    let shown = Shown::listed(script);
    let inner = shown.inner();
    wait_until(WAIT, || inner.toolbar.uptime.is_visible()).expect("uptime shown");
    assert!(inner.toolbar.view_toggle.is_visible());
    shown.select(0);
    shown.read_on_the_timer();
    assert!(inner.hidden_details.is_revealed() && shown.stale_banner().is_revealed());
    assert!(inner.query.pane.is_visible());

    let (width, ..) = inner.root.measure(gtk::Orientation::Horizontal, -1);
    let (height, ..) = inner.root.measure(gtk::Orientation::Vertical, FLOOR_WIDTH);

    assert!(width <= FLOOR_WIDTH, "the tab needs {width} px wide");
    assert!(height <= FLOOR_TAB_HEIGHT, "the tab needs {height} px high");
}

#[gtk4::test]
fn the_same_statement_again_keeps_the_text_selected_in_it() {
    let shown = Shown::listed(script_listing(&[row(101, "a", "SELECT pg_sleep(60)")]));
    shown.select(0);
    let buffer = shown.inner().query.view.buffer();
    buffer.select_range(&buffer.iter_at_offset(0), &buffer.iter_at_offset(6));

    shown.read_on_the_timer();

    let (start, end) = buffer.selection_bounds().expect("the text selected");
    assert_eq!(buffer.text(&start, &end, false), "SELECT");
}

#[gtk4::test]
fn a_first_read_that_fails_says_why_and_can_be_asked_again() {
    let mut script = script();
    script
        .query_bound
        .once(FakeReply::err(DriverError::server("no <view> & no list")));
    script
        .query_bound
        .always(FakeReply::ok(listing(&[row(101, "a", "SELECT 1")])));
    let shown = Shown::open(script);

    shown.wait_for_page(ERROR);
    let said = shown.inner().error.description().expect("a reason");
    assert!(said.contains("no &lt;view&gt; &amp; no list"), "{said}");
    assert!(!shown.stale_banner().is_revealed());

    shown.tab.refresh();
    shown.wait_for_page(TABLE);
}

#[gtk4::test]
fn a_later_read_that_fails_keeps_the_list_under_a_banner() {
    let mut script = script();
    script
        .query_bound
        .once(FakeReply::ok(listing(&[row(101, "a", "SELECT 1")])));
    script
        .query_bound
        .once(FakeReply::err(DriverError::server("no <view> & no list")));
    script
        .query_bound
        .always(FakeReply::ok(listing(&[row(101, "a", "SELECT 1")])));
    let shown = Shown::listed(script);
    let banner = shown.stale_banner();

    shown.read_on_the_timer();

    assert_eq!(shown.page().as_deref(), Some(TABLE));
    assert!(banner.is_revealed() && !banner.uses_markup());
    let said = banner.tooltip_text().expect("a reason");
    assert!(said.contains("no <view> & no list"), "{said}");

    shown.read_on_the_timer();
    assert!(!banner.is_revealed());
}

#[gtk4::test]
fn an_empty_list_blames_nothing() {
    let shown = Shown::open(script_listing(&[]));

    shown.wait_for_page(EMPTY);

    assert_eq!(shown.inner().toolbar.status.label(), "0 sessions");
    assert!(!shown.inner().hidden_details.is_revealed());
}

#[gtk4::test]
fn a_login_the_server_hides_sessions_from_is_told_so() {
    let shown = Shown::listed(script_listing(&[row(101, "a", "SELECT 1"), hidden_row(102)]));

    let banner = &shown.inner().hidden_details;
    assert!(banner.is_revealed());
    assert!(banner.title().contains("pg_read_all_stats"), "{}", banner.title());
    shown.select(1);
    assert!(!shown.inner().toolbar.terminate.is_sensitive());
}

#[gtk4::test]
fn a_question_declined_sends_nothing() {
    let mut script = script_listing(&[row(7, "a", "SELECT 1")]);
    let editor = editor(&mut script, &[row(7, "a", "SELECT 1")], signalled());
    let shown = Shown::listed(script);

    let question = shown.ask_to_terminate();
    respond(&question, "cancel");
    shown.wait_for_the_action();

    assert!(editor.texts().is_empty());
    assert_eq!(
        CallCounters::get(&shown.fake.connection.counters().open_editor_session),
        0
    );
    assert!(shown.events.borrow().is_empty());
    assert!(shown.inner().toolbar.terminate.is_sensitive());
}

#[gtk4::test]
fn a_session_terminated_is_said_to_have_ended_once_the_list_loses_it() {
    let listed = row(7, "a", "SELECT 1");
    let mut script = script();
    script
        .query_bound
        .once(FakeReply::ok(listing(std::slice::from_ref(&listed))));
    script
        .query_bound
        .once(FakeReply::ok(listing(std::slice::from_ref(&listed))));
    script.query_bound.always(FakeReply::ok(listing(&[])));
    let editor = editor(&mut script, &[listed], signalled());
    let shown = Shown::listed(script);
    wait_until(WAIT, || shown.uptime_reads() == 1).expect("initial uptime read");
    let uptime_before = shown.uptime_reads();

    let question = shown.ask_to_terminate();
    respond(&question, "proceed");

    assert_eq!(
        shown.wait_for_event(),
        ProcessesTabEvent::Toast("Session 7 has ended.".to_owned())
    );
    shown.wait_for_the_action();
    let sent = editor.texts();
    assert_eq!(sent.iter().filter(|text| text.as_str().contains(TERMINATE)).count(), 1);
    assert_eq!(editor.close_count(), 1);
    assert_eq!(shown.reads(), 3, "the list was not read until it lost the session");
    assert_eq!(
        shown.uptime_reads(),
        uptime_before,
        "uptime ran during read_after_action"
    );
    assert_eq!(shown.page().as_deref(), Some(EMPTY));
}

#[gtk4::test]
fn a_session_that_took_the_id_meanwhile_is_left_alone() {
    let mut script = script_listing(&[row(7, "a", "SELECT 1")]);
    let editor = editor(&mut script, &[row(7, "later", "SELECT 1")], signalled());
    let shown = Shown::listed(script);

    let question = shown.ask_to_terminate();
    respond(&question, "proceed");

    assert_eq!(
        shown.wait_for_event(),
        ProcessesTabEvent::Toast("Session 7 had already ended.".to_owned())
    );
    assert!(!editor.texts().iter().any(|text| text.as_str().contains(TERMINATE)));
}

#[gtk4::test]
fn a_refusal_names_the_session_and_the_reason() {
    let listed = row(7, "a", "SELECT 1");
    let mut script = script_listing(std::slice::from_ref(&listed));
    let refused = FakeRun::failed(DriverError::server("permission denied"));
    editor(&mut script, &[listed], refused);
    let shown = Shown::listed(script);

    let question = shown.ask_to_terminate();
    respond(&question, "proceed");

    let ProcessesTabEvent::Alert { title, body } = shown.wait_for_event() else {
        panic!("a refusal went by as a toast");
    };
    assert_eq!(title, "Could Not Terminate Session 7");
    assert!(body.contains("permission denied"), "{body}");
}

#[gtk4::test]
fn closing_the_tab_takes_its_question_down_and_sends_nothing() {
    let mut script = script_listing(&[row(7, "a", "SELECT 1")]);
    let editor = editor(&mut script, &[row(7, "a", "SELECT 1")], signalled());
    let shown = Shown::listed(script);
    shown.ask_to_terminate();

    shown.tab.shutdown();

    wait_until(WAIT, || visible_alert(&*shown.window).is_none()).expect("the question to close");
    shown.wait_for_the_action();
    assert!(editor.texts().is_empty());
    assert!(shown.inner().timer.borrow().is_none());
}

#[gtk4::test]
fn an_action_drops_the_read_under_way() {
    let mut script = script();
    script
        .query_bound
        .once(FakeReply::ok(listing(&[row(7, "a", "SELECT 1")])));
    script.query_bound.always(FakeReply::UntilStopped);
    let shown = Shown::listed(script);
    shown.tab.inner.read(ReadKind::Automatic);
    wait_until(WAIT, || shown.reads() == 2).expect("the read on the timer");

    let question = shown.ask_to_terminate();

    let tokens = shown.fake.connection.observed_cancels("query_bound");
    let sqls = shown.fake.connection.observed_sql("query_bound");
    let process_read = sqls
        .iter()
        .zip(&tokens)
        .rev()
        .find_map(|(sql, token)| {
            sql.as_deref()
                .filter(|sql| sql.contains(LIST) && !sql.contains(LOCKS))
                .map(|_| token)
        })
        .expect("the read");
    assert!(process_read.is_cancelled());
    respond(&question, "cancel");
    shown.wait_for_the_action();
    assert_eq!(shown.page().as_deref(), Some(TABLE));
    assert!(
        !shown.stale_banner().is_revealed(),
        "a dropped read showed as a failed one"
    );
}

#[gtk4::test]
fn the_timer_runs_only_in_view_and_a_focus_change_leaves_it_running() {
    let shown = Shown::listed(script_listing(&[row(7, "a", "SELECT 1")]));
    let inner = &shown.tab.inner;
    let source = || inner.timer.borrow().as_ref().map(gtk::glib::SourceId::as_raw);
    inner.change_showing(|state| (state.tab_selected, state.window_visible) = (false, true));
    assert_eq!(source(), None);
    let reads = shown.reads();

    inner.change_showing(|state| state.tab_selected = true);
    let running = source();
    assert!(running.is_some());
    wait_until(WAIT, || shown.reads() == reads + 1).expect("a list as new as the tab");

    inner.change_showing(|state| state.window_visible = true);
    assert_eq!(source(), running, "the timer started over");

    inner.change_showing(|state| state.window_visible = false);
    assert_eq!(source(), None);
    inner.toolbar.interval.set_selected(RefreshInterval::Off.index());
    inner.change_showing(|state| state.window_visible = true);
    assert_eq!(source(), None);
}

#[test]
fn the_question_s_buttons_have_their_own_access_keys() {
    let running = process(7, Some("a"), 3);
    for (action, key) in [(ProcessAction::Cancel, 'Q'), (ProcessAction::Terminate, 'S')] {
        let question = wording::question("Prod", action, &running, "SELECT 1");
        assert_eq!(access_keys(&question.proceed), [key]);
    }
}

#[test]
fn uptime_formats_days_hours_minutes_and_seconds() {
    assert_eq!(uptime_text(-5), "Up 0s");
    assert_eq!(uptime_text(42), "Up 42s");
    assert_eq!(uptime_text(5 * 60 + 9), "Up 5m");
    assert_eq!(uptime_text(2 * 3_600), "Up 2h");
    assert_eq!(uptime_text(2 * 3_600 + 15 * 60), "Up 2h 15m");
    assert_eq!(uptime_text(3 * 86_400), "Up 3d");
    assert_eq!(uptime_text(3 * 86_400 + 4 * 3_600), "Up 3d 4h");
}

#[test]
fn lock_cells_format_values_and_prepared_blockers() {
    let wait = lock_wait(10, vec![0, 42], Some("orders"), Some(125), "ALTER TABLE\n  orders");
    assert_eq!(lock_cell_text(&wait, LockColumn::Id), "10");
    assert_eq!(lock_cell_text(&wait, LockColumn::BlockedBy), "0 (prepared), 42");
    assert_eq!(lock_cell_text(&wait, LockColumn::Seconds), "2:05");
    assert_eq!(lock_cell_text(&wait, LockColumn::Relation), "orders");
    assert_eq!(lock_cell_text(&wait, LockColumn::LockType), "relation");
    assert_eq!(lock_cell_text(&wait, LockColumn::Mode), "AccessExclusiveLock");
    assert_eq!(lock_cell_text(&wait, LockColumn::User), "app");
    assert_eq!(lock_cell_text(&wait, LockColumn::Database), "shop");
    assert_eq!(lock_cell_text(&wait, LockColumn::Query), "ALTER TABLE orders");
    assert_eq!(wording::lock_count(1), "1 lock wait");
    assert_eq!(wording::lock_count(3), "3 lock waits");
    assert_eq!(
        wording::lock_row_name(&wait),
        "Session 10, blocked by 0 (prepared), 42, orders"
    );
}

#[test]
fn active_view_switching_tracks_state_and_selection() {
    let mut state = ProcessesState::new(RefreshInterval::Off);
    assert_eq!(state.active_view, ActiveView::Processes);
    assert!(!state.set_active_view(ActiveView::Processes));
    assert!(state.set_active_view(ActiveView::Locks));
    assert_eq!(state.active_view, ActiveView::Locks);

    let first = lock_wait(10, vec![42], Some("orders"), Some(12), "UPDATE orders");
    let second = lock_wait(11, vec![10], Some("items"), Some(5), "UPDATE items");
    state.apply_locks(vec![first.clone(), second.clone()]);
    state.selected_lock = Some(first.clone());
    assert_eq!(state.selected_lock_index(), Some(0));

    let mut updated = first;
    updated.seconds = Some(30);
    state.apply_locks(vec![second, updated]);
    assert_eq!(state.selected_lock_index(), Some(1));
    assert_eq!(state.selected_lock.as_ref().and_then(|wait| wait.seconds), Some(30));

    assert!(state.set_active_view(ActiveView::Processes));
    assert_eq!(state.active_view, ActiveView::Processes);
    assert_eq!(state.locks.len(), 2);
}

#[test]
fn view_toggle_and_buttons_have_distinct_access_keys() {
    let labels = [
        "_Processes",
        "_Locks",
        "Stop _Query",
        "Terminate _Session",
        "_Try Again",
        "_Copy",
    ];
    let keys: Vec<char> = labels.iter().flat_map(|label| access_keys(label)).collect();
    assert_eq!(keys, ['P', 'L', 'Q', 'S', 'T', 'C']);
}

#[gtk4::test]
fn uptime_shows_when_available_and_unsupported_engines_hide_uptime_and_locks() {
    let mut pg = script_with_uptime(3 * 86_400 + 4 * 3_600);
    pg.query_bound
        .always(FakeReply::ok(listing(&[row(101, "a", "SELECT 1")])));
    let shown = Shown::listed(pg);
    wait_until(WAIT, || shown.inner().toolbar.uptime.is_visible()).expect("uptime shown");
    assert_eq!(shown.inner().toolbar.uptime.label(), "Up 3d 4h");
    assert_eq!(shown.inner().toolbar.uptime.tooltip_text().as_deref(), Some("Uptime"));
    assert!(shown.inner().toolbar.view_toggle.is_visible());

    let mut mysql = mysql_script();
    mysql
        .query_bound
        .always(FakeReply::ok(listing(&[row(101, "a", "SELECT 1")])));
    let shown_mysql = Shown::listed(mysql);
    assert!(!shown_mysql.inner().toolbar.uptime.is_visible());
    assert!(!shown_mysql.inner().toolbar.view_toggle.is_visible());
    assert_eq!(shown_mysql.uptime_reads(), 0);
    assert_eq!(shown_mysql.lock_reads(), 0);
}

#[gtk4::test]
fn locks_view_is_queried_only_when_active_and_hides_process_actions() {
    let mut script = script();
    script
        .query_bound
        .when_sql_contains(
            LOCKS,
            FakeReply::ok(lock_listing(&[lock_row(
                10,
                "0,42",
                Some("orders"),
                Some(125),
                "ALTER TABLE orders ADD note text",
            )])),
        )
        .when_sql_contains(LIST, FakeReply::ok(listing(&[row(101, "a", "SELECT 1")])));
    let shown = Shown::listed(script);
    let inner = shown.inner();
    assert_eq!(shown.lock_reads(), 0, "locks must not be queried on Processes view");

    shown.select(0);
    inner.toolbar.terminate.grab_focus();
    assert!(holds_focus(&inner.toolbar.terminate));

    shown.show_locks();
    shown.wait_for_page(LOCKS_TABLE);
    assert_eq!(shown.lock_reads(), 1);
    assert!(!inner.toolbar.cancel.is_visible());
    assert!(!inner.toolbar.cancel.is_sensitive());
    assert!(!inner.toolbar.terminate.is_visible());
    assert!(!inner.toolbar.terminate.is_sensitive());
    assert!(!holds_focus(&inner.toolbar.terminate));
    assert_eq!(inner.toolbar.status.label(), "1 lock wait");
    assert_eq!(
        shown.lock_row_at(0).label(),
        "Session 10, blocked by 0 (prepared), 42, orders"
    );

    shown.select_lock(0);
    assert!(inner.query.pane.is_visible());
    let buffer = inner.query.view.buffer();
    assert_eq!(
        buffer.text(&buffer.start_iter(), &buffer.end_iter(), false),
        "ALTER TABLE orders ADD note text"
    );
    assert_button_access_keys(&inner.root);
    let mut keys = Vec::new();
    for name in [ActiveView::Processes.name(), ActiveView::Locks.name()] {
        let toggle = inner.toolbar.view_toggle.toggle_by_name(name).expect("toggle");
        assert!(toggle.uses_underline());
        let label = toggle.label().expect("toggle label");
        keys.extend(access_keys(&label));
    }
    assert_eq!(keys, ['P', 'L']);
}

#[gtk4::test]
fn locks_view_handles_empty_error_and_stale_banner() {
    let mut empty_script = script();
    empty_script
        .query_bound
        .when_sql_contains(LOCKS, FakeReply::ok(lock_listing(&[])));
    empty_script
        .query_bound
        .always(FakeReply::ok(listing(&[row(101, "a", "SELECT 1")])));
    let shown = Shown::listed(empty_script);

    shown.show_locks();
    shown.wait_for_page(LOCKS_EMPTY);
    assert_eq!(shown.inner().toolbar.status.label(), "0 lock waits");

    let mut error_script = script();
    error_script
        .query_bound
        .when_sql_contains(LOCKS, FakeReply::err(DriverError::server("no <locks> & wait")));
    error_script
        .query_bound
        .always(FakeReply::ok(listing(&[row(101, "a", "SELECT 1")])));
    let errored = Shown::listed(error_script);
    errored.show_locks();
    errored.wait_for_page(LOCKS_ERROR);
    let said = errored.inner().locks_error.description().expect("a reason");
    assert!(said.contains("no &lt;locks&gt; &amp; wait"), "{said}");
    assert!(!errored.locks_stale_banner().is_revealed());

    let mut stale_script = script();
    stale_script
        .query_bound
        .once(FakeReply::ok(listing(&[row(101, "a", "SELECT 1")])))
        .once(FakeReply::ok(lock_listing(&[lock_row(
            10,
            "42",
            Some("orders"),
            Some(9),
            "SELECT 1",
        )])))
        .once(FakeReply::err(DriverError::server("no <locks> & wait")))
        .always(FakeReply::ok(lock_listing(&[lock_row(
            10,
            "42",
            Some("orders"),
            Some(12),
            "SELECT 1",
        )])));
    let stale = Shown::listed(stale_script);
    stale.show_locks();
    stale.wait_for_page(LOCKS_TABLE);
    let banner = stale.locks_stale_banner();

    stale.read_locks_on_the_timer();
    assert_eq!(stale.page().as_deref(), Some(LOCKS_TABLE));
    assert!(banner.is_revealed() && !banner.uses_markup());
    assert!(banner.tooltip_text().expect("a reason").contains("no <locks> & wait"));

    stale.read_locks_on_the_timer();
    assert!(!banner.is_revealed());
}

#[gtk4::test]
fn a_lock_that_moves_keeps_its_row_and_selection() {
    let first = lock_row(10, "42", Some("orders"), Some(12), "UPDATE orders");
    let second = lock_row(11, "42", Some("items"), Some(5), "UPDATE items");
    let mut updated = first.clone();
    updated[5] = Value::Int(30);
    let mut script = script();
    script
        .query_bound
        .once(FakeReply::ok(listing(&[row(101, "a", "SELECT 1")])))
        .once(FakeReply::ok(lock_listing(&[first, second.clone()])))
        .always(FakeReply::ok(lock_listing(&[second, updated])));
    let shown = Shown::listed(script);
    shown.show_locks();
    shown.wait_for_page(LOCKS_TABLE);
    let picked = shown.lock_row_at(0);
    shown.select_lock(0);

    shown.read_locks_on_the_timer();
    drain_main_context();

    assert_eq!(shown.inner().locks_list.store.n_items(), 2);
    assert_eq!(shown.lock_row_at(1), picked);
    assert_eq!(shown.inner().locks_list.selection.selected(), 1);
    assert_eq!(picked.wait().and_then(|wait| wait.seconds), Some(30));
}
