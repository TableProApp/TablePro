use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use tablepro_storage::saved_queries::{NewSavedQuery, SavedQuery};
use tablepro_storage::{SavedQueryDatabase, StoragePaths};
use uuid::Uuid;

use super::*;
use crate::runtime::AppRuntime;
use crate::services::saved_connection_list::SavedConnectionList;
use crate::test_support::{
    OwnedWindow, assert_access_keys, descendants, detached_list, drain_main_context, project_named, show_projects,
    test_runtime, wait_until,
};

// Long enough that a loaded machine cannot decide the outcome; a passing
// test returns as soon as its condition holds.
const WAIT: Duration = Duration::from_secs(30);

struct Harness {
    runtime: AppRuntime,
    hold: Rc<tablepro_session::runtime::CountingHold>,
    store: SavedQueries,
    folders: SavedQueryFolders,
    // The list whose scope the dialog follows; All Connections until a test shows a project.
    saved: Rc<SavedConnectionList>,
    root: tempfile::TempDir,
}

impl Harness {
    // Each query is its name, its SQL, and the id and name of its connection.
    fn with(queries: &[(&str, &str, Uuid, &str)]) -> Self {
        init();
        let root = tempfile::tempdir().expect("tempdir");
        let paths = StoragePaths::under(root.path(), "tablepro", "app.tablepro.TablePro");
        let (store, folders) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime")
            .block_on(async {
                let database = SavedQueryDatabase::open(&paths).await.expect("open");
                let store = database.saved_queries();
                for &(name, sql, connection_id, connection_name) in queries {
                    store
                        .save(NewSavedQuery {
                            name: name.to_owned(),
                            query: sql.to_owned(),
                            connection_id: Some(connection_id),
                            connection_name: connection_name.to_owned(),
                        })
                        .await
                        .expect("save");
                }
                (store, database.saved_query_folders())
            });
        Self {
            runtime: test_runtime(),
            hold: Rc::new(tablepro_session::runtime::CountingHold::new()),
            store,
            folders,
            saved: detached_list(root.path()),
            root,
        }
    }

    fn in_project(&self, name: &str, connections: &[Uuid]) {
        let project = project_named(name);
        show_projects(&self.saved, &[(&project, connections)]);
        self.saved.set_active_project(Some(project.id));
    }

    fn dialog(&self, active_connection: Option<Uuid>) -> SavedQueriesDialog {
        SavedQueriesDialog::new(SavedQueriesDialogInit {
            store: Some(self.store.clone()),
            folders: Some(self.folders.clone()),
            active_connection,
            saved: self.saved.clone(),
            tasks: self.runtime.tasks(),
            hold: self.hold.clone(),
        })
    }
}

fn init() {
    crate::register_test_resources();
    adw::init().expect("libadwaita initialises under the test backend");
}

// One query on each of two connections, `local` and `staging`.
fn seeded() -> (Harness, Uuid, Uuid) {
    let (local, staging) = (Uuid::new_v4(), Uuid::new_v4());
    let harness = Harness::with(&[
        ("daily orders", "SELECT * FROM orders", local, "local"),
        ("stale carts", "SELECT * FROM carts", staging, "staging"),
    ]);
    (harness, local, staging)
}

// A window large enough that the list view lays out its rows.
fn window() -> OwnedWindow<adw::Window> {
    let window = adw::Window::new();
    window.set_default_size(640, 640);
    OwnedWindow::presented(window)
}

// What the list view shows, in its order.
fn objects(dialog: &SavedQueriesDialog) -> Vec<SavedQueryObject> {
    let Some(model) = dialog.imp().list_view.model() else {
        return Vec::new();
    };
    (0..model.n_items())
        .filter_map(|position| model.item(position).and_downcast::<SavedQueryObject>())
        .collect()
}

fn row_titles(dialog: &SavedQueriesDialog) -> Vec<String> {
    objects(dialog)
        .iter()
        .filter_map(|object| object.name().map(str::to_owned))
        .collect()
}

// Everything the last read listed, whatever the search shows.
fn stored(dialog: &SavedQueriesDialog) -> Vec<SavedQueryObject> {
    dialog
        .imp()
        .parts
        .get()
        .map(|parts| parts.items.iter::<SavedQueryObject>().filter_map(Result::ok).collect())
        .unwrap_or_default()
}

fn named(dialog: &SavedQueriesDialog, name: &str) -> SavedQueryObject {
    stored(dialog)
        .into_iter()
        .find(|object| object.name() == Some(name))
        .expect("the saved query")
}

fn visible_page(dialog: &SavedQueriesDialog) -> Option<String> {
    dialog.imp().stack.visible_child_name().map(|name| name.to_string())
}

fn chosen(dialog: &SavedQueriesDialog) -> Rc<RefCell<Vec<(QueryDestination, String)>>> {
    let chosen: Rc<RefCell<Vec<(QueryDestination, String)>>> = Rc::default();
    let sink = chosen.clone();
    dialog.connect_query_chosen(move |_, destination, query| sink.borrow_mut().push((destination, query)));
    chosen
}

fn row_named(dialog: &SavedQueriesDialog, name: &str) -> Option<SavedQueryRow> {
    descendants(&dialog.imp().list_view.get())
        .into_iter()
        .filter_map(|widget| widget.downcast::<SavedQueryRow>().ok())
        .find(|row| row.id().is_some() && row.labels().0.label() == name)
}

#[gtk4::test]
fn the_saved_queries_reach_the_list() {
    let (harness, local, staging) = seeded();
    let dialog = harness.dialog(Some(local));

    wait_until(WAIT, || !row_titles(&dialog).is_empty()).expect("the saved queries never listed");

    // The active connection's query comes first, whatever order the
    // store returned them in.
    assert_eq!(row_titles(&dialog), ["daily orders", "stale carts"]);
    assert_eq!(visible_page(&dialog).as_deref(), Some("list"));
    let on_staging = harness.dialog(Some(staging));
    wait_until(WAIT, || !row_titles(&on_staging).is_empty()).expect("the saved queries never listed");
    assert_eq!(row_titles(&on_staging), ["stale carts", "daily orders"]);
}

#[gtk4::test]
fn searching_narrows_the_list_to_what_matches() {
    let (harness, local, _staging) = seeded();
    let dialog = harness.dialog(Some(local));
    wait_until(WAIT, || row_titles(&dialog).len() == 2).expect("the saved queries never listed");
    let imp = dialog.imp();

    imp.search_entry.set_text("carts");
    wait_until(WAIT, || row_titles(&dialog) == ["stale carts"]).expect("the search did not narrow the list");

    imp.search_entry.set_text("invoices");
    wait_until(WAIT, || visible_page(&dialog).as_deref() == Some("empty")).expect("the empty search page");
    assert_eq!(imp.status_page.title(), "No Matches");
    assert_eq!(
        imp.status_page.description().as_deref(),
        Some("Try a different search term.")
    );
}

#[gtk4::test]
fn a_search_filters_the_items_it_has_rather_than_building_new_ones() {
    let (harness, local, _staging) = seeded();
    let dialog = harness.dialog(Some(local));
    wait_until(WAIT, || row_titles(&dialog).len() == 2).expect("the saved queries never listed");
    let before = stored(&dialog);
    let carts = named(&dialog, "stale carts");
    let search = dialog.imp().search_entry.get();

    search.set_text("carts");
    wait_until(WAIT, || row_titles(&dialog) == ["stale carts"]).expect("the search did not narrow the list");
    assert_eq!(objects(&dialog), [carts], "the search built the item again");
    assert_eq!(stored(&dialog), before, "the search replaced the list");

    search.set_text("");
    wait_until(WAIT, || row_titles(&dialog).len() == 2).expect("the cleared search");
    assert_eq!(objects(&dialog), before, "clearing the search built the items again");
}

#[gtk4::test]
fn an_answer_to_a_replaced_search_is_dropped() {
    let (harness, local, _staging) = seeded();
    let dialog = harness.dialog(Some(local));
    wait_until(WAIT, || row_titles(&dialog).len() == 2).expect("the saved queries never listed");
    let carts = named(&dialog, "stale carts").id().expect("an id");
    let search = dialog.imp().search_entry.get();
    search.set_text("carts");
    wait_until(WAIT, || row_titles(&dialog) == ["stale carts"]).expect("the search for carts");
    let replaced = dialog.imp().search_generation.get();
    search.set_text("orders");
    wait_until(WAIT, || row_titles(&dialog) == ["daily orders"]).expect("the search for orders");

    dialog.search_finished(replaced, Ok(HashSet::from([carts])));

    assert_eq!(
        row_titles(&dialog),
        ["daily orders"],
        "a replaced search's answer was applied"
    );
}

#[gtk4::test]
fn two_connections_sharing_a_name_are_two_sections() {
    let (first, second) = (Uuid::new_v4(), Uuid::new_v4());
    let harness = Harness::with(&[("a", "SELECT 1", first, "local"), ("b", "SELECT 2", second, "local")]);
    let dialog = harness.dialog(None);
    wait_until(WAIT, || row_titles(&dialog).len() == 2).expect("the saved queries never listed");

    let sorted = dialog.imp().parts.get().expect("parts").sorted.clone();

    assert_eq!(sorted.section(0), (0, 1));
    assert_eq!(sorted.section(1), (1, 2));
}

#[gtk4::test]
fn a_dialog_that_goes_before_its_list_lands_is_freed() {
    let (harness, local, _staging) = seeded();

    let dropped = harness.dialog(Some(local));
    let weak = dropped.downgrade();
    drop(dropped);
    // Nothing has run on the main loop yet, so its read has not landed.
    assert!(weak.upgrade().is_none(), "its read kept a dropped dialog alive");

    let window = window();
    let closed = harness.dialog(Some(local));
    closed.present(Some(&*window));
    let weak = closed.downgrade();
    closed.force_close();
    drop(closed);
    wait_until(WAIT, || weak.upgrade().is_none()).expect("the closed dialog to be freed");

    // One opened after them lists once their reads have had their turn.
    let open = harness.dialog(Some(local));
    wait_until(WAIT, || row_titles(&open).len() == 2).expect("a later dialog's list");
    drain_main_context();
}

#[gtk4::test]
fn activating_a_row_opens_its_query_in_a_new_tab() {
    let (harness, local, _staging) = seeded();
    let window = window();
    let dialog = harness.dialog(Some(local));
    dialog.present(Some(&*window));
    let chosen = chosen(&dialog);
    wait_until(WAIT, || row_titles(&dialog).len() == 2).expect("the saved queries never listed");

    dialog.imp().list_view.emit_by_name::<()>("activate", &[&1u32]);

    assert_eq!(
        *chosen.borrow(),
        [(QueryDestination::NewTab, "SELECT * FROM carts".to_owned())]
    );
}

#[gtk4::test]
fn a_rows_menu_acts_on_the_query_that_row_shows() {
    let (harness, local, _staging) = seeded();
    let window = window();
    let dialog = harness.dialog(Some(local));
    dialog.present(Some(&*window));
    let chosen = chosen(&dialog);
    wait_until(WAIT, || row_named(&dialog, "stale carts").is_some()).expect("the rows");

    row_named(&dialog, "stale carts")
        .expect("the row")
        .activate_action("saved.replace", None)
        .expect("the action");

    assert_eq!(
        *chosen.borrow(),
        [(QueryDestination::CurrentTab, "SELECT * FROM carts".to_owned())]
    );
}

#[gtk4::test]
fn a_row_shows_its_name_and_summary_as_written() {
    init();
    let row = SavedQueryRow::default();
    let saved = SavedQuery {
        id: Uuid::from_u128(7),
        name: "R&D <prod>".to_owned(),
        query: "\n  SELECT 1 & 2\nFROM t".to_owned(),
        connection_id: Some(Uuid::nil()),
        connection_name: "local".to_owned(),
        keyword: None,
        folder_id: None,
        order: 0,
        created_at: SystemTime::UNIX_EPOCH,
        updated_at: SystemTime::UNIX_EPOCH,
    };

    row.bind(&SavedQueryObject::new(saved, 0));

    let (name, summary, keyword) = row.labels();
    assert_eq!(name.label(), "R&D <prod>");
    assert!(!name.uses_markup(), "the name was read as markup");
    assert_eq!(summary.label(), "SELECT 1 & 2");
    assert!(!summary.uses_markup(), "the summary was read as markup");
    assert!(!keyword.is_visible(), "a query with no keyword shows one");
    assert_eq!(row.id(), Some(Uuid::from_u128(7)));
}

fn with_keyword(keyword: Option<&str>, connection_id: Option<Uuid>) -> SavedQuery {
    SavedQuery {
        id: Uuid::from_u128(8),
        name: "count".to_owned(),
        query: "SELECT COUNT(*) FROM t".to_owned(),
        connection_id,
        connection_name: String::new(),
        keyword: keyword.map(str::to_owned),
        folder_id: None,
        order: 0,
        created_at: SystemTime::UNIX_EPOCH,
        updated_at: SystemTime::UNIX_EPOCH,
    }
}

#[gtk4::test]
fn a_row_shows_its_keyword() {
    init();
    let row = SavedQueryRow::default();

    row.bind(&SavedQueryObject::new(with_keyword(Some("cnt"), None), 0));

    let (_, _, keyword) = row.labels();
    assert!(keyword.is_visible());
    assert_eq!(keyword.label(), "cnt");
}

#[gtk4::test]
fn the_queries_with_no_connection_are_the_all_connections_section() {
    let global = SavedQueryObject::new(with_keyword(None, None), 0);
    let mut own = with_keyword(None, Some(Uuid::new_v4()));
    own.connection_name = "local".to_owned();
    let own = SavedQueryObject::new(own, 1);

    assert_eq!(section_title(Some(&global)), "All Connections");
    assert_eq!(section_title(Some(&own)), "local");
    assert_eq!(section_title(None), "");
}

#[gtk4::test]
fn a_keyword_set_from_the_dialog_is_listed_with_its_query() {
    let (harness, local, _staging) = seeded();
    let dialog = harness.dialog(Some(local));
    wait_until(WAIT, || row_titles(&dialog).len() == 2).expect("the saved queries never listed");
    let id = named(&dialog, "daily orders").id().expect("an id");

    dialog.set_keyword(id, "daily".to_owned());
    assert_eq!(harness.hold.live(), 1, "the keyword holds the process");

    wait_until(WAIT, || named(&dialog, "daily orders").keyword() == Some("daily")).expect("the keyword listed");
    dialog.set_keyword(id, String::new());
    wait_until(WAIT, || named(&dialog, "daily orders").keyword().is_none()).expect("the keyword cleared");
}

fn message(prompt: &KeywordPrompt) -> Option<String> {
    prompt.message.is_visible().then(|| prompt.message.label().to_string())
}

#[gtk4::test]
fn the_keyword_prompt_checks_the_keyword_as_it_is_typed() {
    let (harness, local, _staging) = seeded();
    let window = window();
    let dialog = harness.dialog(Some(local));
    dialog.present(Some(&*window));
    wait_until(WAIT, || row_titles(&dialog).len() == 2).expect("the saved queries never listed");
    let orders = named(&dialog, "daily orders").id().expect("an id");
    let prompt = dialog.keyword_prompt(orders).expect("the prompt");
    prompt.alert.present(Some(&dialog));
    let allowed = || prompt.alert.is_response_enabled(keyword_prompt::SET);

    prompt.entry.set_text("two words");
    assert_eq!(message(&prompt).as_deref(), Some("Keyword cannot contain spaces"));
    assert!(!allowed());
    assert!(prompt.entry.has_css_class("error"));

    prompt.entry.set_text("select");
    wait_until(WAIT, || {
        message(&prompt).as_deref() == Some("Shadows the SQL keyword “SELECT”")
    })
    .expect("the SQL word warning");
    assert!(allowed(), "a warning blocks the keyword");

    prompt.entry.set_text("daily");
    wait_until(WAIT, || message(&prompt).is_none()).expect("a free keyword");
    assert!(allowed());

    prompt.entry.set_text("");
    assert_eq!(message(&prompt), None);
    assert!(allowed(), "a blank keyword cannot be cleared");

    prompt.entry.set_text("daily");
    wait_until(WAIT, || message(&prompt).is_none()).expect("a free keyword");
    crate::test_support::respond(&prompt.alert, keyword_prompt::SET);
    wait_until(WAIT, || named(&dialog, "daily orders").keyword() == Some("daily")).expect("the keyword set");
}

#[gtk4::test]
fn a_keyword_another_query_shows_with_is_in_use() {
    let (harness, local, _staging) = seeded();
    let dialog = harness.dialog(Some(local));
    wait_until(WAIT, || row_titles(&dialog).len() == 2).expect("the saved queries never listed");
    let store = harness.store.clone();
    let saving = harness.runtime.tasks().spawn_task(async move {
        let id = store
            .save(NewSavedQuery {
                name: "everywhere".to_owned(),
                query: "SELECT 0".to_owned(),
                connection_id: None,
                connection_name: String::new(),
            })
            .await?
            .id;
        store.set_keyword(id, Some("Cnt")).await
    });
    crate::test_support::finish_on_main(WAIT, saving)
        .expect("the save finished")
        .expect("the save ran")
        .expect("the save");
    let orders = named(&dialog, "daily orders").id().expect("an id");
    let prompt = dialog.keyword_prompt(orders).expect("the prompt");

    prompt.entry.set_text("cnt");

    wait_until(WAIT, || {
        message(&prompt).as_deref() == Some("This keyword is already in use")
    })
    .expect("the keyword in use");
    assert!(!prompt.alert.is_response_enabled(keyword_prompt::SET));
}

#[test]
fn a_keyword_check_says_what_the_macos_field_says() {
    assert_eq!(
        keyword_prompt::keyword_check("", false),
        keyword_prompt::KeywordCheck::Valid
    );
    assert_eq!(
        keyword_prompt::keyword_check("a b", true),
        keyword_prompt::KeywordCheck::Error("Keyword cannot contain spaces".to_owned())
    );
    assert_eq!(
        keyword_prompt::keyword_check("cnt", false),
        keyword_prompt::KeywordCheck::Error("This keyword is already in use".to_owned())
    );
    assert_eq!(
        keyword_prompt::keyword_check("From", true),
        keyword_prompt::KeywordCheck::Warning("Shadows the SQL keyword “FROM”".to_owned())
    );
    assert_eq!(
        keyword_prompt::keyword_check(&"k".repeat(65), true),
        keyword_prompt::KeywordCheck::Error("A keyword is one word of at most 64 visible characters".to_owned())
    );
    assert!(!keyword_prompt::asks_availability("a b"));
    assert!(keyword_prompt::asks_availability("cnt"));
}

#[test]
fn a_keyword_the_store_refuses_says_why() {
    assert_eq!(
        keyword_prompt::keyword_failure_text(&StorageError::KeywordTaken),
        "This keyword is already in use"
    );
    assert_eq!(
        keyword_prompt::keyword_failure_text(&StorageError::NotFound),
        "That saved query was deleted elsewhere."
    );
    assert_eq!(
        keyword_prompt::keyword_failure_text(&StorageError::NotInitialised),
        "The keyword could not be set."
    );
}

// No scenario opens the dialog, so its one field is checked here.
#[gtk4::test]
fn the_search_field_is_named() {
    let (harness, local, _staging) = seeded();
    let dialog = harness.dialog(Some(local));

    assert_eq!(
        crate::test_support::assert_labelled(&dialog.imp().search_entry.get()),
        Ok(())
    );
}

#[gtk4::test]
fn deleting_a_query_takes_it_out_of_the_list() {
    let (harness, local, _staging) = seeded();
    let dialog = harness.dialog(Some(local));
    wait_until(WAIT, || row_titles(&dialog).len() == 2).expect("the saved queries never listed");
    let id = named(&dialog, "daily orders").id().expect("an id");

    dialog.delete(id);
    assert_eq!(harness.hold.live(), 1, "deletion holds the process");

    wait_until(WAIT, || row_titles(&dialog) == ["stale carts"]).expect("the deleted query stayed in the list");
}

#[gtk4::test]
fn renaming_a_query_lists_it_under_its_new_name() {
    let (harness, local, _staging) = seeded();
    let dialog = harness.dialog(Some(local));
    wait_until(WAIT, || row_titles(&dialog).len() == 2).expect("the saved queries never listed");
    let id = named(&dialog, "daily orders").id().expect("an id");

    dialog.rename(id, "weekly orders".to_owned());
    assert_eq!(harness.hold.live(), 1, "rename holds the process");

    wait_until(WAIT, || row_titles(&dialog) == ["weekly orders", "stale carts"]).expect("the new name");
}

// Take away the table the store reads, as a damaged file does, through a
// connection of its own.
fn drop_the_table(root: &tempfile::TempDir) {
    use tablepro_core::statement::{GuardedStatement, StatementBuilder};
    use tablepro_core::{
        CallOptions, ConnectEnvironment, ConnectOptions, ConnectTarget, DatabaseDriver, FileEndpoint, ForeignKeyMode,
        TableRef, WorkspaceSettings, WriteBatch, WriteKind,
    };
    use tokio_util::sync::CancellationToken;

    let paths = StoragePaths::under(root.path(), "tablepro", "app.tablepro.TablePro");
    let endpoint = FileEndpoint::open_existing(paths.saved_query_database()).expect("the saved queries file");
    let options = ConnectOptions {
        target: ConnectTarget::File(endpoint),
        workspace_settings: WorkspaceSettings::workspace(false),
        liveness: tablepro_core::LivenessPolicy::DESKTOP,
        environment: ConnectEnvironment::new("test"),
    };
    let mut drop = StatementBuilder::new();
    drop.push_sql("DROP TABLE saved_queries");
    let batch = WriteBatch::new(
        WriteKind::SchemaChanges,
        TableRef::unqualified("saved_queries"),
        vec![GuardedStatement::unguarded(drop.finish())],
        ForeignKeyMode::Enforced,
    );
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(async {
            let connection = tablepro_driver_sqlite::SqliteDriver
                .connect(options, CancellationToken::new())
                .await
                .expect("connect");
            connection
                .write_batch(&batch, CallOptions::new(None, CancellationToken::new()))
                .await
                .expect("the table dropped");
            connection.close().await.expect("close");
        });
}

#[gtk4::test]
fn a_list_that_cannot_be_read_says_so_and_offers_try_again() {
    let (harness, local, _staging) = seeded();
    drop_the_table(&harness.root);
    let dialog = harness.dialog(Some(local));

    wait_until(WAIT, || visible_page(&dialog).as_deref() == Some("error")).expect("the error page");
    let imp = dialog.imp();
    assert_eq!(imp.error_page.title(), "Could Not Read Saved Queries");
    assert_eq!(
        imp.error_page.description().as_deref(),
        Some("The saved queries file could not be read. It may be damaged.")
    );
    let retry = imp
        .error_page
        .child()
        .and_downcast::<gtk::Button>()
        .expect("a Try Again button");
    assert_eq!(retry.label().as_deref(), Some("Try Again"));

    imp.search_entry.set_text("orders");
    dialog.apply_matches(Some(HashSet::new()));
    assert_eq!(
        visible_page(&dialog).as_deref(),
        Some("error"),
        "a search took the list off its error page"
    );

    retry.emit_clicked();
    drain_main_context();
    assert_eq!(
        visible_page(&dialog).as_deref(),
        Some("error"),
        "Try Again found the table back"
    );
}

#[gtk4::test]
fn copying_a_query_says_so_inside_the_dialog() {
    let (harness, local, _staging) = seeded();
    let dialog = harness.dialog(Some(local));
    wait_until(WAIT, || row_titles(&dialog).len() == 2).expect("the saved queries never listed");
    let id = named(&dialog, "daily orders").id().expect("an id");

    dialog.copy_query(id);
    drain_main_context();

    let toasts = dialog.imp().toast_overlay.get();
    assert!(
        descendants(&toasts)
            .iter()
            .filter_map(|widget| widget.downcast_ref::<gtk::Label>())
            .any(|label| label.label() == "Copied to clipboard"),
        "the toast went somewhere the dialog covers"
    );
}

#[gtk4::test]
fn a_project_lists_only_the_queries_of_its_connections() {
    let (harness, local, _staging) = seeded();
    harness.in_project("Acme", &[local]);

    let dialog = harness.dialog(None);

    wait_until(WAIT, || visible_page(&dialog).as_deref() == Some("list")).expect("the list");
    assert_eq!(row_titles(&dialog), ["daily orders"]);
}

#[gtk4::test]
fn a_window_on_a_connection_of_another_project_still_lists_its_own_queries() {
    let (harness, local, staging) = seeded();
    harness.in_project("Acme", &[local]);

    let dialog = harness.dialog(Some(staging));

    wait_until(WAIT, || stored(&dialog).len() == 2).expect("both connections' queries");
    assert_eq!(row_titles(&dialog), ["stale carts", "daily orders"]);
}

#[gtk4::test]
fn a_project_with_no_saved_query_shows_the_empty_page_and_all_connections_lists_every_one() {
    let (harness, _local, _staging) = seeded();
    harness.in_project("Empty", &[]);

    let empty = harness.dialog(None);
    wait_until(WAIT, || visible_page(&empty).as_deref() == Some("empty")).expect("the empty page");
    assert!(stored(&empty).is_empty(), "an empty project listed another's queries");

    harness.saved.set_active_project(None);
    let all = harness.dialog(None);
    wait_until(WAIT, || stored(&all).len() == 2).expect("every query");
}

#[gtk4::test]
fn a_switch_made_elsewhere_lists_the_new_projects_queries_and_searches_them() {
    let (harness, local, staging) = seeded();
    let (acme, side) = (project_named("Acme"), project_named("Side"));
    show_projects(&harness.saved, &[(&acme, &[local]), (&side, &[staging])]);
    harness.saved.set_active_project(Some(acme.id));
    let dialog = harness.dialog(None);
    wait_until(WAIT, || row_titles(&dialog) == ["daily orders"]).expect("Acme's queries");
    dialog.imp().search_entry.set_text("carts");
    wait_until(WAIT, || visible_page(&dialog).as_deref() == Some("empty")).expect("no match in Acme");

    harness.saved.set_active_project(Some(side.id));

    wait_until(WAIT, || row_titles(&dialog) == ["stale carts"]).expect("the search over Side's queries");
    assert_eq!(stored(&dialog).len(), 1, "the old project's queries stayed");
    harness.saved.set_active_project(None);
    dialog.imp().search_entry.set_text("");
    wait_until(WAIT, || stored(&dialog).len() == 2).expect("every query");
}

#[gtk4::test]
fn a_connection_moved_between_projects_takes_its_queries_along() {
    let (harness, local, staging) = seeded();
    let (acme, side) = (project_named("Acme"), project_named("Side"));
    show_projects(&harness.saved, &[(&acme, &[local]), (&side, &[staging])]);
    harness.saved.set_active_project(Some(acme.id));
    let dialog = harness.dialog(None);
    wait_until(WAIT, || row_titles(&dialog) == ["daily orders"]).expect("Acme's queries");

    show_projects(&harness.saved, &[(&acme, &[local, staging]), (&side, &[])]);
    wait_until(WAIT, || stored(&dialog).len() == 2).expect("the moved connection's queries");

    show_projects(&harness.saved, &[(&acme, &[]), (&side, &[local, staging])]);
    wait_until(WAIT, || visible_page(&dialog).as_deref() == Some("empty")).expect("a project left with nothing");
    assert!(stored(&dialog).is_empty());
}

#[gtk4::test]
fn a_list_read_before_a_switch_cannot_replace_the_new_projects() {
    let (harness, local, staging) = seeded();
    let (acme, side) = (project_named("Acme"), project_named("Side"));
    show_projects(&harness.saved, &[(&acme, &[local]), (&side, &[staging])]);
    harness.saved.set_active_project(Some(acme.id));
    let dialog = harness.dialog(None);
    wait_until(WAIT, || row_titles(&dialog) == ["daily orders"]).expect("Acme's queries");
    let old = dialog.imp().load_generation.get();

    harness.saved.set_active_project(Some(side.id));
    assert_ne!(dialog.imp().load_generation.get(), old, "the switch started no read");
    dialog.list_arrived(old, Ok(Ok(Listing::new(Vec::new(), None))));

    assert_eq!(row_titles(&dialog), ["daily orders"], "a late read was applied");
    wait_until(WAIT, || row_titles(&dialog) == ["stale carts"]).expect("Side's queries");
}

#[gtk4::test]
fn a_closed_dialog_stops_following_the_scope() {
    let (harness, local, staging) = seeded();
    let (acme, side) = (project_named("Acme"), project_named("Side"));
    show_projects(&harness.saved, &[(&acme, &[local]), (&side, &[staging])]);
    let dialog = harness.dialog(None);
    wait_until(WAIT, || stored(&dialog).len() == 2).expect("every query");
    let window = window();
    dialog.present(Some(&*window));
    dialog.force_close();
    let imp = dialog.imp();
    wait_until(WAIT, || {
        let observer = imp.scope_observer.take();
        imp.scope_observer.set(observer);
        observer.is_none()
    })
    .expect("the dialog to close");
    let before = imp.load_generation.get();

    harness.saved.set_active_project(Some(acme.id));

    assert_eq!(dialog.imp().load_generation.get(), before, "a closed dialog read again");
}

#[gtk4::test]
fn a_dialog_with_no_database_shows_an_error() {
    init();
    let runtime = test_runtime();
    let root = tempfile::tempdir().expect("tempdir");
    let dialog = SavedQueriesDialog::new(SavedQueriesDialogInit {
        store: None,
        folders: None,
        active_connection: None,
        saved: detached_list(root.path()),
        tasks: runtime.tasks(),
        hold: Rc::new(tablepro_session::runtime::CountingHold::new()),
    });

    drain_main_context();

    assert_eq!(visible_page(&dialog).as_deref(), Some("error"));
    assert!(row_titles(&dialog).is_empty());
}

#[test]
fn a_rename_failure_says_what_went_wrong() {
    assert_eq!(
        rename_failure_text(&StorageError::NameTaken),
        "That name is already used by another saved query."
    );
    assert_eq!(
        rename_failure_text(&StorageError::EmptyName),
        "Enter a name for the saved query."
    );
    assert_eq!(
        rename_failure_text(&StorageError::TooLarge { got: 300, limit: 200 }),
        "That name is too long."
    );
    assert_eq!(
        rename_failure_text(&StorageError::NotFound),
        "That saved query was deleted elsewhere."
    );
    assert_eq!(
        rename_failure_text(&StorageError::NotInitialised),
        "Saved queries are unavailable. Restart TablePro to try again."
    );
    assert_eq!(
        rename_failure_text(&StorageError::Schema("broken".to_owned())),
        "The saved query could not be renamed."
    );
}

#[test]
fn every_row_menu_item_has_an_access_key_of_its_own() {
    fn collect_actions(menu: &impl IsA<gio::MenuModel>, actions: &mut Vec<String>) {
        let menu = menu.as_ref();
        for position in 0..menu.n_items() {
            if let Some(section) = menu.item_link(position, gio::MENU_LINK_SECTION) {
                collect_actions(&section, actions);
                continue;
            }
            if let Some(action) = menu
                .item_attribute_value(position, "action", None)
                .and_then(|value| value.get::<String>())
            {
                actions.push(action);
            }
        }
    }
    let menu = query_menu("saved", None);
    assert_access_keys(&menu);
    let mut actions = Vec::new();
    collect_actions(&menu, &mut actions);
    assert_eq!(
        actions,
        [
            "saved.open",
            "saved.replace",
            "saved.copy",
            "saved.rename",
            "saved.keyword",
            "saved.move",
            "saved.share",
            "saved.delete",
        ]
    );
}

#[gtk4::test]
fn sharing_a_row_emits_its_query_subject() {
    let (harness, local, _staging) = seeded();
    let window = window();
    let dialog = harness.dialog(Some(local));
    dialog.present(Some(&*window));
    let shared: Rc<RefCell<Vec<ShareSubject>>> = Rc::default();
    let sink = shared.clone();
    dialog.connect_share_requested(move |_, subject| sink.borrow_mut().push(subject));
    wait_until(WAIT, || row_named(&dialog, "stale carts").is_some()).expect("the rows");

    row_named(&dialog, "stale carts")
        .expect("the row")
        .activate_action("saved.share", None)
        .expect("the action");

    let subjects = shared.borrow();
    assert_eq!(subjects.len(), 1);
    assert_eq!(subjects[0].title, "stale carts");
    assert_eq!(subjects[0].sql, "SELECT * FROM carts");
    assert_eq!(subjects[0].dialect, None);
}

#[gtk4::test]
fn moving_a_query_updates_its_folder() {
    let (harness, local, _staging) = seeded();
    let folders = harness.folders.clone();
    let create = harness
        .runtime
        .tasks()
        .spawn_task(async move { folders.create(Some(local), "Reports", None).await });
    let folder = crate::test_support::finish_on_main(WAIT, create)
        .expect("create finished")
        .expect("task")
        .expect("folder");
    let dialog = harness.dialog(Some(local));
    wait_until(WAIT, || row_titles(&dialog).len() == 2).expect("the saved queries never listed");
    let id = named(&dialog, "daily orders").id().expect("an id");

    dialog.move_query(id, Some(folder));
    assert_eq!(harness.hold.live(), 1, "move holds the process");

    wait_until(WAIT, || {
        named(&dialog, "daily orders")
            .saved_query()
            .and_then(|query| query.folder_id)
            == Some(folder)
    })
    .expect("the moved query keeps its new folder");
}

#[test]
fn folder_destinations_build_sorted_escaped_paths() {
    let folder = |number: u128, name: &str, parent: Option<u128>| SavedQueryFolder {
        id: Uuid::from_u128(number),
        connection_id: Some(Uuid::nil()),
        name: name.to_owned(),
        parent_id: parent.map(Uuid::from_u128),
        order: 0,
        created_at: SystemTime::UNIX_EPOCH,
        updated_at: SystemTime::UNIX_EPOCH,
    };
    let destinations = folder_destinations(&[
        folder(1, "Reports", None),
        folder(2, "Monthly", Some(1)),
        folder(3, "a\\/b", None),
        folder(4, "Orphan", Some(99)),
    ]);
    assert_eq!(
        destinations,
        [
            (Uuid::from_u128(3), "/a\\\\\\/b".to_owned()),
            (Uuid::from_u128(4), "/Orphan".to_owned()),
            (Uuid::from_u128(1), "/Reports".to_owned()),
            (Uuid::from_u128(2), "/Reports/Monthly".to_owned()),
        ]
    );
}

#[gtk4::test]
fn a_change_keeps_the_process_until_it_lands_after_the_dialog_is_gone() {
    let (harness, local, _) = seeded();
    let dialog = harness.dialog(Some(local));
    wait_until(WAIT, || row_titles(&dialog).len() == 2).expect("queries listed");
    let id = named(&dialog, "daily orders").id().expect("id");
    let (finish, finished) = tokio::sync::oneshot::channel();
    dialog.change(StoreChange::Rename, move |store| async move {
        let _ = finished.await;
        store.rename(id, "weekly orders").await
    });
    assert_eq!(harness.hold.live(), 1);
    drop(dialog);
    drain_main_context();
    assert_eq!(harness.hold.live(), 1);
    finish.send(()).expect("release write");
    wait_until(WAIT, || harness.hold.live() == 0).expect("write finished");
    let store = harness.store.clone();
    let read = harness.runtime.tasks().spawn_task(async move { store.get(id).await });
    let query = crate::test_support::finish_on_main(WAIT, read)
        .expect("read finished")
        .expect("task")
        .expect("read")
        .expect("query");
    assert_eq!(query.name, "weekly orders");
}

#[gtk4::test]
fn external_changes_reach_the_dialog_and_keep_selection_by_id() {
    let (harness, local, _) = seeded();
    let dialog = harness.dialog(Some(local));
    wait_until(WAIT, || row_titles(&dialog).len() == 2).expect("queries listed");
    let id = named(&dialog, "daily orders").id().expect("id");
    dialog.imp().parts.get().expect("parts").selection.set_selected(0);
    let store = harness.store.clone();
    let change = harness
        .runtime
        .tasks()
        .spawn_task(async move { store.rename(id, "weekly orders").await });
    crate::test_support::finish_on_main(WAIT, change)
        .expect("rename finished")
        .expect("task")
        .expect("rename");
    wait_until(WAIT, || row_titles(&dialog) == ["weekly orders", "stale carts"]).expect("external rename listed");
    let selected = dialog
        .imp()
        .parts
        .get()
        .expect("parts")
        .selection
        .selected_item()
        .and_downcast::<SavedQueryObject>()
        .and_then(|object| object.id());
    assert_eq!(selected, Some(id));
    let store = harness.store.clone();
    let change = harness
        .runtime
        .tasks()
        .spawn_task(async move { store.delete(id).await });
    crate::test_support::finish_on_main(WAIT, change)
        .expect("delete finished")
        .expect("task")
        .expect("delete");
    wait_until(WAIT, || row_titles(&dialog) == ["stale carts"]).expect("external deletion listed");
    assert!(
        dialog
            .imp()
            .parts
            .get()
            .expect("parts")
            .selection
            .selected_item()
            .is_none()
    );
}

#[gtk4::test]
fn a_replaced_read_cannot_replace_the_current_list() {
    let (harness, local, _) = seeded();
    let dialog = harness.dialog(Some(local));
    wait_until(WAIT, || row_titles(&dialog).len() == 2).expect("queries listed");
    let old = dialog.imp().load_generation.get();
    dialog.load();
    dialog.list_arrived(old, Ok(Ok(Listing::new(Vec::new(), Some(local)))));
    assert_eq!(row_titles(&dialog).len(), 2);
}

#[gtk4::test]
fn an_initial_read_never_claims_the_list_is_empty() {
    let (harness, local, _) = seeded();
    let dialog = harness.dialog(Some(local));
    assert_eq!(visible_page(&dialog).as_deref(), Some("loading"));
    dialog.apply_matches(Some(HashSet::new()));
    assert_eq!(visible_page(&dialog).as_deref(), Some("loading"));
    wait_until(WAIT, || row_titles(&dialog).len() == 2).expect("queries listed");
    assert_eq!(visible_page(&dialog).as_deref(), Some("list"));
}
