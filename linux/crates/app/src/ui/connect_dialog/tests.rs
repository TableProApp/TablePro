use std::sync::Arc;
use std::time::Duration;

use gtk4::{AccessibleProperty, AccessibleState};
use tablepro_core::credentials::{CredentialInteraction, SecretKind, SecretVault};
use tablepro_core::{
    AiPolicy, DriverError, FileOpenMode, OracleEncryption, OracleLogin, OracleRole, TlsFailure, TlsMode,
};
use tablepro_session::RequestTarget;
use tablepro_session::fakes::{FakeConnector, FakeEstablish};
use tablepro_test_support::ConnectionScript;

use super::*;
use crate::test_support::{SignalLog, assert_labelled, descendants, wait_until};
use crate::ui::ssh_inputs::SshAuthChoice;

const WAIT: Duration = Duration::from_secs(10);

struct Harness {
    dialog: ConnectDialog,
    connector: FakeConnector,
    store: tablepro_storage::ConnectionStore,
    vault: Arc<tablepro_test_support::FakeSecretVault>,
    _runtime: crate::runtime::AppRuntime,
    _dir: tempfile::TempDir,
}

struct Options {
    connector: FakeConnector,
    interaction: CredentialInteraction,
    remembered: &'static str,
    environment: SshEnvironment,
    saved: Vec<SavedConnection>,
    prefill: Option<ConnectPrefill>,
    mode: ConnectDialogMode,
    tags: Vec<tablepro_storage::ConnectionTag>,
    groups: Vec<(uuid::Uuid, String)>,
    ai_assistant: bool,
    new_project: Option<uuid::Uuid>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            connector: FakeConnector::new([]),
            interaction: CredentialInteraction::Unattended,
            remembered: "postgres",
            environment: SshEnvironment::default(),
            saved: Vec::new(),
            prefill: None,
            mode: ConnectDialogMode::Create,
            tags: Vec::new(),
            groups: Vec::new(),
            ai_assistant: false,
            new_project: None,
        }
    }
}

fn registry() -> Arc<DriverRegistry> {
    let mut registry = DriverRegistry::new();
    registry.register(Arc::new(tablepro_driver_cassandra::CassandraDriver));
    registry.register(Arc::new(tablepro_driver_clickhouse::ClickhouseDriver));
    registry.register(Arc::new(tablepro_driver_duckdb::DuckDbDriver));
    registry.register(Arc::new(tablepro_driver_mongodb::MongoDriver));
    registry.register(Arc::new(tablepro_driver_mssql::MssqlDriver));
    registry.register(Arc::new(tablepro_driver_mysql::MysqlDriver));
    registry.register(Arc::new(tablepro_driver_oracle::OracleDriver));
    registry.register(Arc::new(tablepro_driver_postgres::PgDriver));
    registry.register(Arc::new(tablepro_driver_redis::RedisDriver));
    registry.register(Arc::new(tablepro_driver_sqlite::SqliteDriver));
    Arc::new(registry)
}

/// Every driver the app ships, so the combo has the shape a user sees.
fn open(options: Options) -> Harness {
    let _ = adw::init();
    crate::register_test_resources();
    let runtime = crate::test_support::test_runtime();
    let dir = tempfile::tempdir().expect("a temporary directory");
    let store = tablepro_storage::ConnectionStore::new(&tablepro_storage::StoragePaths::under(
        dir.path(),
        "tablepro",
        crate::config::APP_ID,
    ));
    // Written as a file so the entries keep the tags' and groups' ids.
    #[derive(serde::Serialize)]
    struct SeededGroup<'a> {
        id: uuid::Uuid,
        name: &'a str,
    }
    #[derive(serde::Serialize)]
    struct Seeded<'a> {
        version: u32,
        connections: &'a [SavedConnection],
        groups: Vec<SeededGroup<'a>>,
        tags: &'a [tablepro_storage::ConnectionTag],
    }
    let seeded = Seeded {
        version: 1,
        connections: &options.saved,
        // A save drops a group its list lacks.
        groups: options
            .groups
            .iter()
            .map(|(id, name)| SeededGroup { id: *id, name })
            .collect(),
        tags: &options.tags,
    };
    let file = store.path().to_owned();
    std::fs::create_dir_all(file.parent().expect("a folder")).expect("the folder");
    std::fs::write(&file, serde_json::to_vec(&seeded).expect("the list")).expect("the file");
    let vault = Arc::new(tablepro_test_support::FakeSecretVault::new());
    let dialog = ConnectDialog::new(ConnectDialogInit {
        drivers: registry(),
        connector: Arc::new(options.connector.clone()),
        interaction: options.interaction,
        tasks: runtime.tasks(),
        saved_connections: Arc::from(options.saved),
        new_project: options.new_project,
        tags: Arc::from(options.tags),
        groups: options.groups,
        remembered_driver: options.remembered.to_owned(),
        ai_assistant: options.ai_assistant,
        ssh_environment: options.environment,
        prefill: options.prefill,
        mode: options.mode,
        editor: crate::services::saved_connection_editor::SavedConnectionEditor::new(
            store.clone(),
            vault.clone(),
            runtime.tasks(),
        ),
        credentials: std::rc::Rc::new(crate::services::session_context::KeyringSources::new(vault.clone())),
        hold: std::rc::Rc::new(tablepro_session::runtime::CountingHold::new()),
    });
    Harness {
        dialog,
        connector: options.connector,
        store,
        vault,
        _runtime: runtime,
        _dir: dir,
    }
}

fn dialog() -> Harness {
    open(Options::default())
}

fn press_test(dialog: &ConnectDialog) {
    dialog.imp().test_row.emit_by_name::<()>("activated", &[]);
}

/// The message a failed Test left in the form, or `None` while the form
/// shows none.
fn test_problem(dialog: &ConnectDialog) -> Option<String> {
    let row = &dialog.imp().test_result_row;
    row.is_visible()
        .then(|| row.subtitle().map(|text| text.to_string()))
        .flatten()
}

/// Press the engine page's row for `driver_id`.
fn pick_engine(dialog: &ConnectDialog, driver_id: &str) {
    let engine = registry()
        .get(driver_id)
        .map(|driver| driver.display_name().to_owned())
        .unwrap_or_else(|| panic!("{driver_id} is registered"));
    descendants(&*dialog.imp().engine_group)
        .into_iter()
        .filter_map(|widget| widget.downcast::<adw::ActionRow>().ok())
        .find(|row| row.title() == engine)
        .unwrap_or_else(|| panic!("no row for {engine}"))
        .emit_by_name::<()>("activated", &[]);
}

fn select(dialog: &ConnectDialog, driver_id: &str) {
    let index = dialog
        .imp()
        .drivers
        .borrow()
        .iter()
        .position(|entry| entry.id == driver_id)
        .unwrap_or_else(|| panic!("{driver_id} is not in the combo"));
    dialog.imp().driver_row.set_selected(index as u32);
}

fn fill_network(dialog: &ConnectDialog) {
    let imp = dialog.imp();
    imp.host_row.set_text("db.example.com");
    imp.database_row.set_text("sales");
    imp.username_row.set_text("app");
    imp.password_row.set_text("s3cret");
}

/// Pick an encryption mode in the dialog, as the user does.
fn select_mode(dialog: &ConnectDialog, mode: TlsMode) {
    let section = dialog.imp().tls_section.get();
    let index = section
        .imp()
        .modes
        .borrow()
        .iter()
        .position(|offered| *offered == mode)
        .unwrap_or_else(|| panic!("{mode:?} is not offered"));
    section.imp().encryption_row.set_selected(index as u32);
}

fn caps_of(driver_id: &str) -> &'static DriverCapabilities {
    registry()
        .get(driver_id)
        .map(|driver| driver.capabilities())
        .unwrap_or_else(|| panic!("{driver_id} is registered"))
}

/// The dialog in a window, as the app shows it before anyone can press
/// Connect or Save. Without animations it closes before the next line.
fn present(dialog: &ConnectDialog) -> crate::test_support::OwnedWindow<adw::Window> {
    if let Some(settings) = gtk4::Settings::default() {
        settings.set_gtk_enable_animations(false);
    }
    let window = crate::test_support::OwnedWindow::presented(
        adw::Window::builder().default_width(1000).default_height(700).build(),
    );
    dialog.present(Some(&*window));
    window
}

/// Runs `step` with GLib criticals fatal, so a close of a dialog that
/// is not presented aborts the test.
fn without_criticals(step: impl FnOnce()) {
    let previous = glib::log_set_always_fatal(glib::LogLevels::LEVEL_CRITICAL);
    step();
    crate::test_support::drain_main_context();
    glib::log_set_always_fatal(previous);
}

#[gtk4::test]
fn dialog_opens_with_remembered_driver_and_its_port() {
    let harness = open(Options {
        remembered: "clickhouse",
        ..Options::default()
    });
    let imp = harness.dialog.imp();

    assert_eq!(harness.dialog.form().driver_id, "clickhouse");
    assert_eq!(imp.port_row.value() as u16, 8123);
    assert_eq!(imp.host_row.text(), "", "the host was prefilled instead of left empty");
    assert_eq!(imp.username_row.text(), "");
}

#[gtk4::test]
fn an_uninstalled_remembered_driver_falls_back_to_postgres() {
    let harness = open(Options {
        remembered: "retired-engine",
        ..Options::default()
    });

    assert_eq!(harness.dialog.form().driver_id, "postgres");
}

#[gtk4::test]
fn driver_switch_keeps_user_edited_port() {
    let harness = dialog();
    harness.dialog.imp().port_row.set_value(6543.0);

    select(&harness.dialog, "clickhouse");

    assert_eq!(
        harness.dialog.imp().port_row.value() as u16,
        6543,
        "a driver switch overwrote a port the user typed"
    );
}

#[gtk4::test]
fn a_driver_switch_moves_an_untouched_port() {
    let harness = dialog();
    assert_eq!(harness.dialog.imp().port_row.value() as u16, 5432);

    select(&harness.dialog, "clickhouse");

    assert_eq!(harness.dialog.imp().port_row.value() as u16, 8123);
}

#[gtk4::test]
fn driver_switch_keeps_typed_host_and_user() {
    let harness = dialog();
    fill_network(&harness.dialog);

    select(&harness.dialog, "sqlite");
    select(&harness.dialog, "clickhouse");

    let imp = harness.dialog.imp();
    assert_eq!(imp.host_row.text(), "db.example.com");
    assert_eq!(imp.database_row.text(), "sales");
    assert_eq!(imp.username_row.text(), "app");
}

#[gtk4::test]
fn enter_in_any_text_row_reaches_connect() {
    // Enter needs both halves: activates-default on the row, which is
    // what makes AdwEntryRow call gtk_widget_activate_default, and
    // Connect as the dialog's default widget for it to reach.
    let harness = dialog();
    let imp = harness.dialog.imp();

    assert!(imp.host_row.activates_default(), "host");
    assert!(imp.database_row.activates_default(), "database");
    assert!(imp.username_row.activates_default(), "username");
    assert!(imp.password_row.activates_default(), "password");
    assert!(
        imp.tls_section.imp().server_name_row.activates_default(),
        "TLS server name"
    );
    assert_eq!(
        harness.dialog.default_widget(),
        Some(imp.connect_button.get().upcast::<gtk4::Widget>()),
        "Connect is not the dialog's default widget"
    );
}

#[gtk4::test]
fn every_ssh_text_row_submits_on_enter() {
    let harness = dialog();

    for (name, activates) in harness.dialog.imp().ssh_section.rows_activating_default() {
        assert!(activates, "{name} does not submit on Enter");
    }
}

#[gtk4::test]
fn connect_stays_insensitive_until_the_form_is_valid() {
    // Enter on an invalid form does nothing because AdwDialog skips an
    // insensitive default widget.
    let harness = dialog();
    let imp = harness.dialog.imp();
    assert!(
        !imp.connect_button.is_sensitive(),
        "Connect was sensitive on an empty form"
    );
    assert!(
        imp.connect_button.tooltip_text().is_some(),
        "an insensitive Connect does not say why"
    );
    assert!(
        !imp.host_row.has_css_class("error"),
        "an untouched empty row is painted red"
    );

    fill_network(&harness.dialog);

    assert!(
        imp.connect_button.is_sensitive(),
        "Connect stayed insensitive on a valid form"
    );
    assert!(imp.test_row.is_sensitive());
}

#[gtk4::test]
fn a_bad_host_is_marked_for_sight_and_for_screen_readers() {
    let harness = dialog();
    fill_network(&harness.dialog);
    let host = harness.dialog.imp().host_row.get();

    // The focus is in the row's text field, which is what a reader reads.
    let field = host.delegate().expect("the row's text field");

    host.set_text("db example.com");

    assert!(host.has_css_class("error"));
    for widget in [host.upcast_ref::<gtk4::Widget>(), field.upcast_ref()] {
        assert!(gtk4::test_accessible_has_state(widget, AccessibleState::Invalid));
    }
    assert!(gtk4::test_accessible_has_property(
        &field,
        gtk4::AccessibleProperty::Description
    ));
    assert!(host.tooltip_text().is_some());

    host.set_text("db.example.com");

    assert!(!host.has_css_class("error"));
    for widget in [host.upcast_ref::<gtk4::Widget>(), field.upcast_ref()] {
        assert!(!gtk4::test_accessible_has_state(widget, AccessibleState::Invalid));
    }
}

#[gtk4::test]
fn encryption_combo_lists_only_capability_modes() {
    let harness = dialog();
    for driver_id in ["postgres", "mysql", "mssql", "clickhouse", "cassandra"] {
        select(&harness.dialog, driver_id);
        let section = harness.dialog.imp().tls_section.get();
        let tls = caps_of(driver_id).tls.expect("a network driver with TLS");

        assert!(section.is_visible(), "{driver_id}");
        assert_eq!(
            section.imp().encryption_modes.n_items() as usize,
            tls.modes.len(),
            "{driver_id}"
        );
        assert_eq!(harness.dialog.form().tls.mode, tls.default_mode, "{driver_id}");
    }
}

#[gtk4::test]
fn the_encryption_row_follows_the_default_until_a_mode_is_picked() {
    let harness = dialog();
    let imp = harness.dialog.imp();
    let mode = || harness.dialog.form().tls.mode;

    select(&harness.dialog, "mongodb");
    assert_eq!(mode(), TlsMode::Disable);
    imp.seed_list_row.set_active(true);
    assert_eq!(mode(), TlsMode::VerifyFull, "a seed list starts TLS on");
    imp.seed_list_row.set_active(false);
    assert_eq!(mode(), TlsMode::Disable);

    select(&harness.dialog, "clickhouse");
    imp.port_row.set_value(8443.0);
    assert_eq!(mode(), TlsMode::VerifyFull, "the HTTPS port starts TLS on");

    select_mode(&harness.dialog, TlsMode::Require);
    imp.port_row.set_value(8123.0);
    assert_eq!(mode(), TlsMode::Require, "a picked mode followed the port");

    select(&harness.dialog, "postgres");
    assert_eq!(mode(), TlsMode::Require, "a picked mode followed the driver");
}

/// Each encryption mode and SSH method beside the subtitle that
/// describes it, in the dialog at its own width.
#[gtk4::test]
fn a_described_choice_shows_its_whole_value() {
    let harness = dialog();
    let window = present(&harness.dialog);
    harness.dialog.show_page(Page::Network);
    let ssh = harness.dialog.imp().ssh_section.get();
    ssh.enable();
    let rows = [
        harness.dialog.imp().tls_section.imp().encryption_row.get(),
        ssh.imp().auth_row.get(),
    ];

    for row in rows {
        let choices = row.model().expect("the choices");
        for index in 0..choices.n_items() {
            row.set_selected(index);
            let choice = row
                .selected_item()
                .and_downcast::<gtk4::StringObject>()
                .expect("a choice")
                .string();
            let whole = wait_until(WAIT, || {
                crate::ui::combo_value::shown_value(&row).is_some_and(|value| {
                    value.label() == choice && value.width() > 0 && !value.layout().is_ellipsized()
                })
            });
            assert!(whole.is_ok(), "{choice} was cut beside {:?}", row.subtitle());
        }
    }
    window.close();
}

#[gtk4::test]
fn sqlite_shows_file_row_and_hides_security_and_ssh() {
    let harness = dialog();

    select(&harness.dialog, "sqlite");

    let imp = harness.dialog.imp();
    assert!(imp.file_row.is_visible());
    assert!(!imp.host_row.is_visible());
    assert!(!imp.port_row.is_visible());
    assert!(!imp.database_row.is_visible());
    assert!(!imp.username_row.is_visible());
    assert!(!imp.auth_mode_row.is_visible());
    assert!(!imp.tls_section.is_visible());
    assert!(!imp.ssh_section.is_visible());

    select(&harness.dialog, "postgres");
    assert!(!imp.file_row.is_visible());
    assert!(imp.tls_section.is_visible());
    assert!(imp.ssh_section.is_visible());
}

#[gtk4::test]
fn sqlite_asks_for_an_encryption_key_and_duckdb_for_none() {
    let harness = dialog();
    let imp = harness.dialog.imp();

    select(&harness.dialog, "sqlite");
    assert!(imp.auth_group.is_visible());
    assert!(imp.password_row.is_visible());
    assert_eq!(imp.auth_group.title(), "Encryption");
    assert_eq!(imp.password_row.title(), "Encryption key (optional)");
    assert_eq!(imp.remember_row.title(), "Remember Encryption Key");

    select(&harness.dialog, "duckdb");
    assert!(!imp.auth_group.is_visible());

    select(&harness.dialog, "postgres");
    assert!(imp.auth_group.is_visible());
    assert_eq!(imp.auth_group.title(), "Authentication");
    assert_eq!(imp.password_row.title(), "Password");
    assert_eq!(imp.remember_row.title(), "Remember Password");
}

#[gtk4::test]
fn a_password_never_becomes_a_files_key_nor_the_key_a_password() {
    let harness = dialog();
    let imp = harness.dialog.imp();
    fill_network(&harness.dialog);

    select(&harness.dialog, "sqlite");
    assert_eq!(
        imp.password_row.text(),
        "",
        "the server's password became the file's key"
    );
    imp.password_row.set_text("the key");

    select(&harness.dialog, "mysql");
    assert_eq!(imp.password_row.text(), "s3cret", "the server's password was lost");
    select(&harness.dialog, "duckdb");
    select(&harness.dialog, "sqlite");
    assert_eq!(imp.password_row.text(), "the key", "the file's key was lost");
    select(&harness.dialog, "duckdb");
    select(&harness.dialog, "postgres");
    assert_eq!(imp.password_row.text(), "s3cret");
}

fn select_auth(dialog: &ConnectDialog, mode: AuthMode) {
    let index = dialog
        .imp()
        .auth_modes
        .borrow()
        .iter()
        .position(|offered| *offered == mode)
        .unwrap_or_else(|| panic!("{mode:?} is not offered"));
    dialog.imp().auth_mode_row.set_selected(index as u32);
}

#[gtk4::test]
fn sql_server_takes_an_access_token_in_place_of_a_user_and_password() {
    let harness = dialog();
    let imp = harness.dialog.imp();
    select(&harness.dialog, "mssql");
    fill_network(&harness.dialog);

    select_auth(&harness.dialog, AuthMode::EntraToken);

    assert!(!imp.username_row.is_visible());
    assert!(imp.password_row.is_visible());
    assert!(imp.remember_row.is_visible());
    assert_eq!(imp.password_row.title(), "Access token");
    assert_eq!(imp.remember_row.title(), "Remember Access Token");
    assert_eq!(imp.password_row.text(), "", "the password was offered as the token");
    assert!(!imp.connect_button.is_sensitive(), "a connect without a token");

    imp.password_row.set_text("eyJ0.eyJh.c2ln");
    assert!(imp.connect_button.is_sensitive());
    imp.password_row.set_text("eyJ0 eyJh");
    assert!(!imp.connect_button.is_sensitive());
    imp.password_row.set_text("eyJ0.eyJh.c2ln");

    select(&harness.dialog, "sqlite");
    assert_eq!(imp.password_row.text(), "", "a login became the file's key");
    select(&harness.dialog, "mssql");
    assert_eq!(imp.password_row.title(), "Password");
    assert_eq!(imp.password_row.text(), "s3cret", "the password was lost");
    select_auth(&harness.dialog, AuthMode::EntraToken);
    assert_eq!(imp.password_row.text(), "eyJ0.eyJh.c2ln", "the token was lost");
}

#[gtk4::test]
fn an_edit_keeps_the_saved_token_and_drops_it_with_the_method() {
    let mut saved = shop();
    saved.driver_id = "mssql".to_owned();
    saved.port = 1433;
    saved.username = String::new();
    saved.tls = tablepro_core::TlsConfig::verify_full();
    saved.set_login_mode(AuthMode::EntraToken);
    let stored = |harness: &Harness| harness.vault.stored_secret(saved.id, SecretKind::DatabasePassword);

    let harness = editing(&saved, FakeConnector::new([]));
    let _window = present(&harness.dialog);
    let log = SignalLog::connect(&harness.dialog, "saved", |_| ());
    assert_eq!(harness.dialog.form().auth, AuthMode::EntraToken);
    harness.dialog.imp().connect_button.emit_clicked();
    wait_until(WAIT, || log.count() == 1).expect("the save");
    assert_eq!(stored(&harness).as_deref(), Some("s3cret"));

    let harness = editing(&saved, FakeConnector::new([]));
    let _window = present(&harness.dialog);
    let log = SignalLog::connect(&harness.dialog, "saved", |_| ());
    select_auth(&harness.dialog, AuthMode::Password);
    harness.dialog.imp().username_row.set_text("app");
    harness.dialog.imp().connect_button.emit_clicked();
    wait_until(WAIT, || log.count() == 1).expect("the save");
    assert_eq!(stored(&harness), None, "the token was kept as a password");
    let entry = harness.store.load_blocking().expect("the list").remove(0);
    assert_eq!(entry.login_mode(), AuthMode::Password);
}

#[gtk4::test]
fn the_key_goes_with_a_new_file_and_is_kept_as_the_password() {
    let harness = dialog();
    let _window = present(&harness.dialog);
    select(&harness.dialog, "sqlite");
    let imp = harness.dialog.imp();
    let root = tempfile::tempdir().expect("tempdir");
    imp.file_row
        .adopt_choice(root.path().join("new.db"), FileOpenMode::CreateNew);
    imp.password_row.set_text("the key");
    assert!(
        imp.auth_group
            .description()
            .is_some_and(|text| text.contains("encrypts the new file")),
        "the form does not say the key encrypts the new file"
    );
    let log = SignalLog::connect(&harness.dialog, "submitted", |values| {
        values[1].get::<ConnectSubmission>().expect("a submission")
    });

    imp.connect_button.emit_clicked();

    let submission = log.take().remove(0);
    assert_eq!(tested_key(&submission.request).as_deref(), Some("the key"));
    assert_eq!(submission.pending_save.secrets.len(), 1);
    assert_eq!(submission.pending_save.secrets[0].kind, SecretKind::DatabasePassword);
    assert!(!format!("{submission:?}").contains("the key"), "{submission:?}");
}

/// The key `request` gives its file.
fn tested_key(request: &ConnectRequest) -> Option<String> {
    let RequestTarget::File(file) = &request.target else {
        panic!("expected a file");
    };
    crate::services::file_key::given_key(file).map(|key| secrecy::ExposeSecret::expose_secret(key).to_owned())
}

fn file_key_failure(path: &std::path::Path, refused: bool) -> FakeEstablish {
    let path = path.to_path_buf();
    FakeEstablish::Fail(ConnectError::Driver(match refused {
        true => DriverError::FileKeyRefused { path },
        false => DriverError::FileKeyRequired { path },
    }))
}

fn typing(keys: &[&str]) -> Arc<tablepro_test_support::FakePrompter> {
    Arc::new(tablepro_test_support::FakePrompter::new(keys.iter().map(|key| {
        tablepro_core::credentials::PromptReply::Submitted {
            values: vec![SecretString::from(*key)],
            remember: false,
        }
    })))
}

#[gtk4::test]
fn a_test_asks_for_the_key_until_it_opens_and_leaves_it_in_the_form() {
    let root = tempfile::tempdir().expect("tempdir");
    let path = root.path().join("notes.db");
    let prompter = typing(&["wrong", "right"]);
    let harness = open(Options {
        connector: FakeConnector::new([
            file_key_failure(&path, false),
            file_key_failure(&path, true),
            FakeEstablish::Connect(ConnectionScript::default()),
        ]),
        interaction: CredentialInteraction::Attended(prompter.clone()),
        ..Options::default()
    });
    select(&harness.dialog, "sqlite");
    let imp = harness.dialog.imp();
    imp.file_row.adopt_choice(path, FileOpenMode::OpenExisting);

    press_test(&harness.dialog);
    wait_until(WAIT, || !imp.toasts.borrow().is_empty()).expect("the test result");

    assert_eq!(imp.toasts.borrow().as_slice(), ["Connection works"]);
    assert_eq!(prompter.requests().len(), 2);
    assert_eq!(imp.password_row.text(), "right", "Connect would ask for the key again");
    assert!(harness.vault.is_empty(), "a Test stored the key");
}

#[gtk4::test]
fn a_cancelled_question_ends_the_test_without_an_error() {
    let root = tempfile::tempdir().expect("tempdir");
    let path = root.path().join("notes.db");
    let harness = open(Options {
        connector: FakeConnector::new([file_key_failure(&path, false)]),
        interaction: CredentialInteraction::Attended(typing(&[])),
        ..Options::default()
    });
    select(&harness.dialog, "sqlite");
    let imp = harness.dialog.imp();
    imp.file_row.adopt_choice(path, FileOpenMode::OpenExisting);

    press_test(&harness.dialog);
    wait_until(WAIT, || !imp.testing.get()).expect("the test to end");

    assert_eq!(test_problem(&harness.dialog), None);
    assert!(imp.toasts.borrow().is_empty());
}

#[gtk4::test]
fn a_test_says_when_the_file_did_not_need_the_key() {
    let root = tempfile::tempdir().expect("tempdir");
    let harness = open(Options {
        connector: FakeConnector::new([FakeEstablish::Connect(ConnectionScript {
            warnings: vec![tablepro_core::ConnectionWarning::EncryptionKeyNotUsed],
            ..ConnectionScript::default()
        })]),
        ..Options::default()
    });
    select(&harness.dialog, "sqlite");
    let imp = harness.dialog.imp();
    imp.file_row
        .adopt_choice(root.path().join("plain.db"), FileOpenMode::OpenExisting);
    imp.password_row.set_text("needless");

    press_test(&harness.dialog);
    wait_until(WAIT, || imp.toasts.borrow().len() == 2).expect("the test result");

    assert!(imp.toasts.borrow()[1].contains("not encrypted"));
}

/// A server's connection changed to a file keeps the server's password in
/// the keyring until Save, which a Test must not open the file with.
#[gtk4::test]
fn an_edit_to_a_file_neither_tests_nor_keeps_the_servers_password() {
    let saved = shop();
    let harness = editing(
        &saved,
        FakeConnector::new([FakeEstablish::Connect(ConnectionScript::default())]),
    );
    let _window = present(&harness.dialog);
    let imp = harness.dialog.imp();
    let root = tempfile::tempdir().expect("tempdir");
    select(&harness.dialog, "sqlite");
    imp.file_row
        .adopt_choice(root.path().join("notes.db"), FileOpenMode::OpenExisting);

    press_test(&harness.dialog);
    wait_until(WAIT, || !imp.toasts.borrow().is_empty()).expect("the test result");

    let request = harness.connector.calls().remove(0).request;
    let RequestTarget::File(file) = &request.target else {
        panic!("expected a file");
    };
    assert_eq!(
        format!("{:?}", file.key()),
        "Some(FileKey(given))",
        "the Test would read the server's password as the key"
    );
    assert_eq!(tested_key(&request), None);

    let log = SignalLog::connect(&harness.dialog, "saved", |_| ());
    imp.connect_button.emit_clicked();
    wait_until(WAIT, || log.count() == 1).expect("the save");
    assert_eq!(
        harness.vault.stored_secret(saved.id, SecretKind::DatabasePassword),
        None,
        "the server's password is the file's key now"
    );
}

#[gtk4::test]
fn an_edit_changed_back_before_saving_keeps_the_stored_password() {
    let saved = shop();
    let harness = editing(&saved, FakeConnector::new([]));
    let _window = present(&harness.dialog);
    let imp = harness.dialog.imp();
    select(&harness.dialog, "sqlite");
    select(&harness.dialog, "postgres");
    let log = SignalLog::connect(&harness.dialog, "saved", |_| ());

    imp.connect_button.emit_clicked();
    wait_until(WAIT, || log.count() == 1).expect("the save");

    assert_eq!(
        harness
            .vault
            .stored_secret(saved.id, SecretKind::DatabasePassword)
            .as_deref(),
        Some("s3cret")
    );
}

#[gtk4::test]
fn mongodb_offers_a_seed_list_that_hides_the_port_and_a_login_database() {
    let harness = dialog();
    let imp = harness.dialog.imp();

    select(&harness.dialog, "postgres");
    assert!(!imp.seed_list_row.is_visible());
    assert!(!imp.auth_database_row.is_visible());

    select(&harness.dialog, "mongodb");
    assert!(imp.seed_list_row.is_visible());
    assert!(imp.auth_database_row.is_visible());
    assert!(imp.port_row.is_visible());
    imp.seed_list_row.set_active(true);
    assert!(!imp.port_row.is_visible(), "the SRV records give the ports");

    select(&harness.dialog, "postgres");
    assert!(imp.port_row.is_visible());
    assert!(!imp.seed_list_row.is_visible());
}

#[gtk4::test]
fn oracle_takes_a_service_or_a_sid_a_role_and_an_encryption() {
    let harness = dialog();
    let imp = harness.dialog.imp();

    select(&harness.dialog, "postgres");
    assert!(!imp.oracle_type_row.is_visible());
    assert!(!imp.oracle_role_row.is_visible());
    assert!(!imp.oracle_encryption_row.is_visible());

    select(&harness.dialog, "oracle");
    fill_network(&harness.dialog);
    assert!(imp.oracle_type_row.is_visible());
    assert!(imp.oracle_role_row.is_visible());
    assert!(imp.oracle_encryption_row.is_visible());
    assert_eq!(imp.port_row.value() as u16, 1521);
    assert_eq!(imp.database_row.title(), "Service name");
    assert_eq!(harness.dialog.form().options.oracle, OracleLogin::default());

    imp.oracle_type_toggle.set_active_name(Some("sid"));
    imp.oracle_role_row.set_selected(1);
    imp.oracle_encryption_row.set_selected(2);
    assert_eq!(imp.database_row.title(), "SID");
    assert_eq!(imp.database_row.text(), "sales");
    let login = OracleLogin {
        names_sid: true,
        role: OracleRole::SysDba,
        encryption: OracleEncryption::Required,
    };
    assert_eq!(harness.dialog.form().options.oracle, login);
    assert!(imp.connect_button.is_sensitive());
    imp.database_row.set_text("");
    assert!(!imp.connect_button.is_sensitive());

    select(&harness.dialog, "postgres");
    assert_eq!(imp.database_row.title(), "Database (optional)");
}

#[gtk4::test]
fn an_edit_of_an_oracle_connection_saves_the_login_it_changed() {
    let mut saved = shop();
    saved.driver_id = "oracle".to_owned();
    saved.port = 1521;
    saved.database = "ORCL".to_owned();
    saved.set_oracle_login(OracleLogin {
        names_sid: true,
        role: OracleRole::SysOper,
        encryption: OracleEncryption::Rejected,
    });
    let harness = editing(&saved, FakeConnector::new([]));
    let _window = present(&harness.dialog);
    let imp = harness.dialog.imp();
    crate::test_support::assert_button_access_keys(&harness.dialog);
    assert_eq!(imp.oracle_type_toggle.active_name().as_deref(), Some("sid"));
    assert_eq!(imp.oracle_role_row.selected(), 2);
    assert_eq!(imp.oracle_encryption_row.selected(), 3);
    assert_eq!(imp.database_row.text(), "ORCL");
    let log = SignalLog::connect(&harness.dialog, "saved", |_| ());

    imp.oracle_type_toggle.set_active_name(Some("service"));
    imp.database_row.set_text("orders.example.com");
    imp.oracle_role_row.set_selected(0);
    imp.oracle_encryption_row.set_selected(0);
    imp.connect_button.emit_clicked();
    wait_until(WAIT, || log.count() == 1).expect("the save");

    let stored = harness.store.load_blocking().expect("the list");
    assert_eq!(stored[0].oracle_login(), OracleLogin::default());
    assert_eq!(stored[0].database_to_open(), "orders.example.com");
}

#[gtk4::test]
fn file_paths_with_markup_characters_show_as_written() {
    let harness = dialog();
    let imp = harness.dialog.imp();
    let path = std::path::PathBuf::from("/data/R&D <team>/ca.pem");

    imp.tls_section.set_file_path(FormField::CaFile, Some(path.clone()));

    let tls = imp.tls_section.imp();
    for row in [tls.ca_row.get(), tls.certificate_row.get(), tls.key_row.get()] {
        assert!(!row.uses_markup(), "{}", row.title());
    }
    assert!(!imp.file_row.uses_markup());
    assert_eq!(
        tls.ca_row.subtitle().as_deref(),
        Some(path.display().to_string().as_str())
    );
}

#[gtk4::test]
fn new_database_sets_create_new_endpoint() {
    let harness = dialog();
    select(&harness.dialog, "sqlite");
    let root = tempfile::tempdir().expect("tempdir");
    let path = root.path().join("Untitled.sqlite3");

    harness
        .dialog
        .imp()
        .file_row
        .adopt_choice(path.clone(), FileOpenMode::CreateNew);

    let file = harness.dialog.form().file.expect("a file");
    assert_eq!(file.path(), path);
    assert_eq!(file.mode(), FileOpenMode::CreateNew);
    assert!(harness.dialog.imp().connect_button.is_sensitive());
}

#[gtk4::test]
fn file_access_is_for_the_file_it_was_given_to() {
    let harness = dialog();
    select(&harness.dialog, "duckdb");
    let imp = harness.dialog.imp();
    let root = tempfile::tempdir().expect("tempdir");
    let choose = |name: &str| {
        imp.file_row
            .adopt_choice(root.path().join(name), FileOpenMode::OpenExisting);
    };
    assert!(!imp.file_access_row.is_sensitive(), "there is no file yet");

    choose("sales.duckdb");
    assert!(imp.file_access_row.is_sensitive());
    imp.file_access_row.set_active(true);
    choose("sales.duckdb");
    assert!(harness.dialog.form().allows_file_access, "the same file");

    choose("other.duckdb");
    assert!(!harness.dialog.form().allows_file_access, "another file");

    choose("sales.duckdb");
    imp.file_access_row.set_active(true);
    choose("./sales.duckdb");
    assert!(
        !harness.dialog.form().allows_file_access,
        "another path, which the save reads as another file"
    );
}

#[gtk4::test]
fn an_edit_keeps_the_saved_file_access_until_the_file_changes() {
    let mut saved = SavedConnection {
        driver_id: "duckdb".to_owned(),
        database: "/srv/sales.duckdb".to_owned(),
        ..shop()
    };
    saved.set_allows_file_access(true);
    let harness = open(Options {
        saved: vec![saved.clone()],
        mode: ConnectDialogMode::Edit(Box::new(saved)),
        ..Options::default()
    });
    let imp = harness.dialog.imp();

    assert!(harness.dialog.form().allows_file_access);
    imp.file_row
        .adopt_choice("/srv/other.duckdb".into(), FileOpenMode::OpenExisting);
    assert!(!harness.dialog.form().allows_file_access);
}

#[gtk4::test]
fn duckdb_in_motherduck_is_never_tested_as_its_old_file() {
    let mut saved = SavedConnection {
        driver_id: "duckdb".to_owned(),
        database: "/srv/sales.duckdb".to_owned(),
        ..shop()
    };
    saved
        .details
        .additional_fields
        .insert("duckdbMode".to_owned(), "motherduck".to_owned());
    let harness = open(Options {
        saved: vec![saved.clone()],
        mode: ConnectDialogMode::Edit(Box::new(saved)),
        ..Options::default()
    });
    let imp = harness.dialog.imp();

    press_test(&harness.dialog);

    assert_eq!(
        test_problem(&harness.dialog),
        Some(crate::ui::error_text::config_message(&ConfigError::DuckDbNotAFile))
    );
    assert!(!imp.testing.get());
}

// The path names a file on the SSH host, and the local file of the same name is another database. The tunnel came by
// sync after the form was filled, so only the list knows it.
#[gtk4::test]
fn duckdb_on_the_ssh_host_is_never_tested_as_a_local_file() {
    let mut saved = SavedConnection {
        driver_id: "duckdb".to_owned(),
        database: "/srv/sales.duckdb".to_owned(),
        ..shop()
    };
    saved.set_allows_file_access(true);
    let harness = open(Options {
        saved: vec![saved.clone()],
        mode: ConnectDialogMode::Edit(Box::new(saved.clone())),
        ..Options::default()
    });
    let imp = harness.dialog.imp();
    harness
        .store
        .update_blocking(saved.id, |stored| {
            let mut ssh =
                tablepro_storage::SavedSshConfig::new("db.example.com", tablepro_storage::SavedSshAuth::Agent);
            ssh.remote_file.path = Some(stored.database.clone());
            stored.ssh = Some(ssh);
        })
        .expect("a sync");

    press_test(&harness.dialog);

    assert_eq!(
        test_problem(&harness.dialog),
        Some(crate::ui::error_text::config_message(&ConfigError::RemoteFileOverSsh))
    );
    assert!(!imp.testing.get());
}

const FILE_MOVED: &str = "This connection no longer opens that file, so nothing was changed.";

// A save keeps the file a sync moved the entry to, so a test of the file the form shows would answer for another one.
#[gtk4::test]
fn a_form_left_on_a_file_a_sync_moved_the_entry_off_is_not_tested() {
    let saved = SavedConnection {
        driver_id: "sqlite".to_owned(),
        database: "/srv/sales.sqlite3".to_owned(),
        ..shop()
    };
    let harness = open(Options {
        saved: vec![saved.clone()],
        mode: ConnectDialogMode::Edit(Box::new(saved.clone())),
        ..Options::default()
    });
    let imp = harness.dialog.imp();
    harness
        .store
        .update_blocking(saved.id, |stored| {
            stored.set_database_file("/srv/moved.sqlite3".to_owned())
        })
        .expect("a sync");

    press_test(&harness.dialog);

    assert_eq!(test_problem(&harness.dialog).as_deref(), Some(FILE_MOVED));
    assert!(!imp.testing.get());
}

// The form names its file under the engine it was filled with; a sync that gave the entry another engine and file since
// leaves nothing the form describes, so neither a test nor a save goes on, in either direction.
#[gtk4::test]
fn a_form_left_on_a_file_a_sync_gave_another_engine_is_neither_tested_nor_saved() {
    for (shown, now) in [
        (("duckdb", "/srv/sales.duckdb"), ("sqlite", "/srv/moved.sqlite3")),
        (("sqlite", "/srv/sales.sqlite3"), ("duckdb", "/srv/moved.duckdb")),
    ] {
        let saved = SavedConnection {
            driver_id: shown.0.to_owned(),
            database: shown.1.to_owned(),
            ..shop()
        };
        let harness = open(Options {
            saved: vec![saved.clone()],
            mode: ConnectDialogMode::Edit(Box::new(saved.clone())),
            ..Options::default()
        });
        let imp = harness.dialog.imp();
        harness
            .store
            .update_blocking(saved.id, |stored| {
                now.0.clone_into(&mut stored.driver_id);
                stored.set_database_file(now.1.to_owned());
            })
            .expect("a sync");
        let synced = harness.store.load_blocking().expect("the list")[0].clone();
        let log = SignalLog::connect(&harness.dialog, "saved", |_| ());

        press_test(&harness.dialog);
        let tested = test_problem(&harness.dialog);
        imp.connect_button.emit_clicked();
        wait_until(WAIT, || !imp.toasts.borrow().is_empty()).expect("the reason");

        assert_eq!(tested.as_deref(), Some(FILE_MOVED), "{shown:?}");
        assert!(!imp.testing.get(), "{shown:?}");
        assert_eq!(imp.toasts.borrow().as_slice(), [FILE_MOVED], "{shown:?}");
        assert_eq!(log.count(), 0, "{shown:?}");
        assert_eq!(harness.store.load_blocking().expect("the list")[0], synced, "{shown:?}");
    }
}

// A save keeps the tunnel the list holds for a file's form, so once a sync took away or switched off the tunnel to the
// file on the SSH host, a local file the person chose is tested as the save would keep it.
#[gtk4::test]
fn a_local_file_is_tested_once_a_sync_took_away_the_tunnel_to_the_file_on_the_ssh_host() {
    let root = tempfile::tempdir().expect("tempdir");
    let local = root.path().join("local.duckdb");
    std::fs::write(&local, b"").expect("a file");
    let synced: [fn(&mut SavedConnection); 2] = [
        |stored| stored.ssh = None,
        |stored| {
            if let Some(ssh) = stored.ssh.as_mut() {
                ssh.enabled = false;
            }
        },
    ];
    for sync in synced {
        let mut saved = SavedConnection {
            driver_id: "duckdb".to_owned(),
            database: "/srv/sales.duckdb".to_owned(),
            ..shop()
        };
        let mut ssh = tablepro_storage::SavedSshConfig::new("db.example.com", tablepro_storage::SavedSshAuth::Agent);
        ssh.remote_file.path = Some(saved.database.clone());
        saved.ssh = Some(ssh);
        let harness = open(Options {
            connector: FakeConnector::new([FakeEstablish::Connect(ConnectionScript::default())]),
            saved: vec![saved.clone()],
            mode: ConnectDialogMode::Edit(Box::new(saved.clone())),
            ..Options::default()
        });
        let imp = harness.dialog.imp();
        harness.store.update_blocking(saved.id, sync).expect("a sync");
        imp.file_row.adopt_choice(local.clone(), FileOpenMode::OpenExisting);

        press_test(&harness.dialog);
        wait_until(WAIT, || !imp.toasts.borrow().is_empty()).expect("the test result");

        assert_eq!(imp.toasts.borrow().as_slice(), ["Connection works"]);
    }
}

#[gtk4::test]
fn a_test_keeps_file_access_off_once_a_sync_took_it_away() {
    let root = tempfile::tempdir().expect("tempdir");
    let file = root.path().join("sales.duckdb");
    std::fs::write(&file, b"").expect("a file");
    let mut saved = SavedConnection {
        driver_id: "duckdb".to_owned(),
        database: file.to_str().expect("a text path").to_owned(),
        ..shop()
    };
    saved.set_allows_file_access(true);
    let harness = open(Options {
        connector: FakeConnector::new([FakeEstablish::Connect(ConnectionScript::default())]),
        saved: vec![saved.clone()],
        mode: ConnectDialogMode::Edit(Box::new(saved.clone())),
        ..Options::default()
    });
    assert!(harness.dialog.form().allows_file_access);
    harness
        .store
        .update_blocking(saved.id, |stored| stored.set_allows_file_access(false))
        .expect("a sync");

    press_test(&harness.dialog);
    wait_until(WAIT, || harness.connector.calls().len() == 1).expect("the test connect");

    match &harness.connector.calls()[0].request.target {
        RequestTarget::File(endpoint) => assert!(!endpoint.allows_file_access(), "the sync turned it off"),
        RequestTarget::Network { .. } => panic!("a network target"),
    }
}

// The save chooser asked only about a file there when it closed; a free name must not replace one made later.
#[gtk4::test]
fn a_new_name_replaces_only_a_file_the_chooser_asked_about() {
    let harness = dialog();
    select(&harness.dialog, "sqlite");
    let root = tempfile::tempdir().expect("tempdir");
    let there = root.path().join("there.sqlite3");
    std::fs::write(&there, b"").expect("a file");
    let free = root.path().join("free.sqlite3");
    let modes = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));

    let found = modes.clone();
    let asked = harness.dialog.imp().file_row.get();
    glib::spawn_future_local(async move {
        for path in [there, free] {
            let mode = asked.new_file_mode(&path).await;
            found.borrow_mut().push(mode);
        }
    });
    wait_until(WAIT, || modes.borrow().len() == 2).expect("both answers");

    assert_eq!(*modes.borrow(), [FileOpenMode::Replace, FileOpenMode::CreateNew]);
}

#[gtk4::test]
fn a_tested_new_file_is_opened_by_connect() {
    let harness = open(Options {
        connector: FakeConnector::new([FakeEstablish::Connect(ConnectionScript::default())]),
        ..Options::default()
    });
    select(&harness.dialog, "duckdb");
    let root = tempfile::tempdir().expect("tempdir");
    let path = root.path().join("tested.duckdb");
    let imp = harness.dialog.imp();
    imp.file_row.adopt_choice(path.clone(), FileOpenMode::CreateNew);
    imp.file_access_row.set_active(true);

    press_test(&harness.dialog);
    wait_until(WAIT, || !imp.toasts.borrow().is_empty()).expect("the test result");

    assert_eq!(imp.toasts.borrow().as_slice(), ["Connection works"]);
    let file = imp.file_row.endpoint().expect("a file");
    assert_eq!(file.path(), path);
    assert_eq!(file.mode(), FileOpenMode::OpenExisting);
    assert!(imp.file_access_row.is_active());
}

#[gtk4::test]
fn mysql_requires_database() {
    let harness = dialog();
    select(&harness.dialog, "mysql");
    fill_network(&harness.dialog);
    let imp = harness.dialog.imp();
    assert!(imp.connect_button.is_sensitive());

    imp.database_row.set_text("");

    assert!(!imp.connect_button.is_sensitive(), "MySQL connected with no database");
    select(&harness.dialog, "postgres");
    assert!(imp.connect_button.is_sensitive(), "PostgreSQL needs no database name");
}

#[gtk4::test]
fn safe_mode_subtitle_follows_the_level_and_the_enforcement() {
    let harness = dialog();
    let imp = harness.dialog.imp();
    let shown = || imp.safe_mode_row.subtitle().map(|text| text.to_string());
    for driver_id in ["postgres", "mysql", "mssql", "clickhouse", "sqlite", "cassandra"] {
        select(&harness.dialog, driver_id);
        let engine = registry()
            .get(driver_id)
            .map(|driver| driver.display_name().to_owned())
            .unwrap_or_default();
        for (index, level) in SafeModeLevel::ENFORCED.into_iter().enumerate() {
            imp.safe_mode_row.set_selected(index as u32);

            assert_eq!(harness.dialog.form().safe_mode, level, "{driver_id}");
            assert_eq!(
                shown(),
                Some(crate::ui::safe_mode::subtitle(level, caps_of(driver_id), &engine)),
                "{driver_id} {level:?}"
            );
        }
    }
}

#[gtk4::test]
fn an_edit_opens_on_the_saved_level_and_keeps_it() {
    let saved = SavedConnection {
        safe_mode: SafeModeLevel::Alert,
        ..shop()
    };
    let harness = open(Options {
        saved: vec![saved.clone()],
        mode: ConnectDialogMode::Edit(Box::new(saved)),
        ..Options::default()
    });

    let imp = harness.dialog.imp();

    assert_eq!(imp.safe_mode_row.selected(), 1);
    assert_eq!(harness.dialog.form().safe_mode, SafeModeLevel::Alert);
}

#[gtk4::test]
fn the_external_clients_row_reads_back_each_level_and_says_what_it_allows() {
    let harness = dialog();
    let imp = harness.dialog.imp();

    assert_eq!(harness.dialog.form().external_access, ExternalAccess::ReadOnly);
    for (index, access) in ExternalAccess::ALL.into_iter().enumerate() {
        imp.external_access_row.set_selected(index as u32);

        assert_eq!(harness.dialog.form().external_access, access);
        assert_eq!(
            imp.external_access_row.subtitle().map(|text| text.to_string()),
            Some(crate::ui::external_access::subtitle(access)),
            "{access:?}"
        );
    }
}

#[gtk4::test]
fn an_edit_opens_on_the_saved_external_clients_level_and_saves_it() {
    let saved = SavedConnection {
        external_access: ExternalAccess::Blocked,
        ..shop()
    };
    let harness = open(Options {
        saved: vec![saved.clone()],
        mode: ConnectDialogMode::Edit(Box::new(saved)),
        ..Options::default()
    });
    let imp = harness.dialog.imp();

    assert_eq!(imp.external_access_row.selected(), 0);
    imp.external_access_row.set_selected(2);
    select(&harness.dialog, "mysql");

    assert_eq!(harness.dialog.form().external_access, ExternalAccess::ReadWrite);
}

#[gtk4::test]
fn the_ai_policy_row_shows_only_while_a_provider_answers() {
    let off = dialog();
    let on = open(Options {
        ai_assistant: true,
        ..Options::default()
    });

    assert!(!off.dialog.imp().ai_policy_row.is_visible());
    assert!(on.dialog.imp().ai_policy_row.is_visible());
}

#[gtk4::test]
fn each_ai_policy_says_what_it_sends() {
    let harness = open(Options {
        ai_assistant: true,
        ..Options::default()
    });
    let imp = harness.dialog.imp();

    assert_eq!(harness.dialog.form().ai_policy, AiPolicy::Ask);
    for (index, policy) in crate::ui::ai_policy::OFFERED.into_iter().enumerate() {
        imp.ai_policy_row.set_selected(index as u32);

        assert_eq!(harness.dialog.form().ai_policy, policy);
        assert_eq!(
            imp.ai_policy_row.subtitle().map(|text| text.to_string()),
            Some(crate::ui::ai_policy::subtitle(policy)),
            "{policy:?}"
        );
    }
}

#[gtk4::test]
fn an_edit_opens_on_the_saved_ai_policy_and_keeps_it_across_a_driver_change() {
    let saved = SavedConnection {
        ai_policy: AiPolicy::Never,
        ..shop()
    };
    let harness = open(Options {
        saved: vec![saved.clone()],
        mode: ConnectDialogMode::Edit(Box::new(saved)),
        ai_assistant: true,
        ..Options::default()
    });
    let imp = harness.dialog.imp();

    assert_eq!(imp.ai_policy_row.selected(), 2);
    imp.ai_policy_row.set_selected(1);
    select(&harness.dialog, "mysql");

    assert_eq!(harness.dialog.form().ai_policy, AiPolicy::Allow);
}

#[gtk4::test]
fn a_new_connection_follows_the_preference_query_timeout() {
    let harness = dialog();
    let imp = harness.dialog.imp();

    assert!(!imp.query_timeout_row.enables_expansion());
    assert_eq!(harness.dialog.form().query_timeout_secs, None);

    imp.query_timeout_row.set_enable_expansion(true);
    imp.query_timeout_seconds_row.set_value(0.0);

    assert_eq!(harness.dialog.form().query_timeout_secs, Some(0));
}

#[gtk4::test]
fn an_edit_opens_on_the_saved_query_timeout_and_keeps_it_across_a_driver_change() {
    let saved = SavedConnection {
        query_timeout_secs: Some(300),
        ..shop()
    };
    let harness = open(Options {
        saved: vec![saved.clone()],
        mode: ConnectDialogMode::Edit(Box::new(saved)),
        ..Options::default()
    });
    let imp = harness.dialog.imp();

    assert!(imp.query_timeout_row.enables_expansion());
    assert_eq!(imp.query_timeout_seconds_row.value() as u32, 300);
    select(&harness.dialog, "mysql");
    assert_eq!(harness.dialog.form().query_timeout_secs, Some(300));

    imp.query_timeout_row.set_enable_expansion(false);

    assert_eq!(harness.dialog.form().query_timeout_secs, None);
}

#[gtk4::test]
fn a_test_connect_runs_under_the_connection_query_timeout() {
    let harness = open(Options {
        connector: FakeConnector::new([FakeEstablish::Connect(ConnectionScript::default())]),
        ..Options::default()
    });
    fill_network(&harness.dialog);
    let imp = harness.dialog.imp();
    imp.query_timeout_row.set_enable_expansion(true);
    imp.query_timeout_seconds_row.set_value(90.0);

    press_test(&harness.dialog);
    wait_until(WAIT, || harness.connector.calls().len() == 1).expect("the test connect");

    assert_eq!(
        harness.connector.calls()[0].request.workspace_settings.editor_timeout,
        tablepro_core::QueryTimeout::After(Duration::from_secs(90))
    );
}

#[gtk4::test]
fn connect_insensitive_while_pem_check_pending() {
    let harness = dialog();
    fill_network(&harness.dialog);
    select_mode(&harness.dialog, TlsMode::VerifyFull);
    let root = tempfile::tempdir().expect("tempdir");
    let ca = root.path().join("ca.pem");
    std::fs::write(&ca, b"-----BEGIN CERTIFICATE-----\nnot base64\n").expect("write");

    harness
        .dialog
        .imp()
        .tls_section
        .set_file_path(FormField::CaFile, Some(ca));

    assert_eq!(harness.dialog.imp().pem.state(), PemState::Pending);
    assert!(
        !harness.dialog.imp().connect_button.is_sensitive(),
        "Connect was sensitive before the file was read"
    );
}

#[gtk4::test]
fn invalid_ca_marks_row_error_and_disables_connect() {
    let harness = dialog();
    fill_network(&harness.dialog);
    let root = tempfile::tempdir().expect("tempdir");
    let ca = root.path().join("ca.pem");
    std::fs::write(&ca, b"this is not a certificate").expect("write");
    let imp = harness.dialog.imp();
    select_mode(&harness.dialog, TlsMode::VerifyFull);

    imp.tls_section.set_file_path(FormField::CaFile, Some(ca));
    wait_until(WAIT, || matches!(imp.pem.state(), PemState::Invalid(_))).expect("the file check");

    let ca_row = imp.tls_section.imp().ca_row.get();
    assert!(ca_row.has_css_class("error"));
    assert!(gtk4::test_accessible_has_state(
        ca_row.upcast_ref::<gtk4::Widget>(),
        AccessibleState::Invalid
    ));
    assert!(
        ca_row
            .subtitle()
            .is_some_and(|subtitle| subtitle.contains("no certificates")),
        "{:?}",
        ca_row.subtitle()
    );
    assert!(!imp.connect_button.is_sensitive());

    imp.tls_section.set_file_path(FormField::CaFile, None);
    assert_eq!(imp.pem.state(), PemState::Valid);
    assert!(
        imp.connect_button.is_sensitive(),
        "clearing the bad file did not re-enable Connect"
    );
}

#[gtk4::test]
fn connect_emits_submission_without_establishing() {
    let harness = dialog();
    let _window = present(&harness.dialog);
    fill_network(&harness.dialog);
    let submissions = SignalLog::connect(&harness.dialog, "submitted", |values| {
        values[1].get::<ConnectSubmission>().expect("a submission")
    });
    let closed = SignalLog::connect(&harness.dialog, "closed", |_| ());

    without_criticals(|| harness.dialog.imp().connect_button.emit_clicked());

    assert_eq!(closed.count(), 1, "Connect left the dialog open");
    let mut sent = submissions.take();
    assert_eq!(sent.len(), 1);
    assert!(harness.connector.calls().is_empty(), "the dialog connected by itself");
    let submission = sent.remove(0);
    assert_eq!(submission.request.metadata.driver_id, "postgres");
    assert_eq!(submission.request.metadata.id, submission.pending_save.connection.id);
    assert!(submission.pending_save.is_new);
    assert_eq!(submission.pending_save.connection.host, "db.example.com");
    let kinds: Vec<SecretKind> = submission
        .pending_save
        .secrets
        .iter()
        .map(|secret| secret.kind)
        .collect();
    assert_eq!(kinds, vec![SecretKind::DatabasePassword]);
    let RequestTarget::Network { tls, .. } = &submission.request.target else {
        panic!("expected a network target");
    };
    assert_eq!(tls.mode, TlsMode::Prefer);
}

#[gtk4::test]
fn a_reopened_entry_keeps_its_id_after_the_host_changes() {
    let first = dialog();
    let _first_window = present(&first.dialog);
    fill_network(&first.dialog);
    let log = SignalLog::connect(&first.dialog, "submitted", |values| {
        values[1].get::<ConnectSubmission>().expect("a submission")
    });
    without_criticals(|| first.dialog.imp().connect_button.emit_clicked());
    let saved = log.take().remove(0).pending_save.connection;
    drop(log);

    let reopened = open(Options {
        saved: vec![saved.clone()],
        prefill: Some(ConnectPrefill {
            connection: saved.clone(),
            password: Some(SecretString::from("s3cret")),
        }),
        ..Options::default()
    });
    let _reopened_window = present(&reopened.dialog);
    assert_eq!(reopened.dialog.imp().host_row.text(), "db.example.com");
    assert_eq!(reopened.dialog.imp().password_row.text(), "s3cret");
    reopened.dialog.imp().host_row.set_text("db2.example.com");
    let log = SignalLog::connect(&reopened.dialog, "submitted", |values| {
        values[1].get::<ConnectSubmission>().expect("a submission")
    });
    without_criticals(|| reopened.dialog.imp().connect_button.emit_clicked());

    let edited = log.take().remove(0).pending_save;
    assert_eq!(edited.connection.id, saved.id);
    assert!(!edited.is_new);
    assert_eq!(edited.connection.host, "db2.example.com");
    assert_eq!(edited.connection.name, "app@db2.example.com");
}

#[gtk4::test]
fn a_new_connection_lands_in_the_active_project_and_a_reopened_one_keeps_its_own() {
    let (active, other) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
    let first = open(Options {
        new_project: Some(active),
        ..Options::default()
    });
    let _first_window = present(&first.dialog);
    fill_network(&first.dialog);
    let log = SignalLog::connect(&first.dialog, "submitted", |values| {
        values[1].get::<ConnectSubmission>().expect("a submission")
    });
    without_criticals(|| first.dialog.imp().connect_button.emit_clicked());
    let saved = log.take().remove(0).pending_save.connection;
    drop(log);
    assert_eq!(saved.project_id, Some(active));

    // Reopened after a failed connect while another project is active.
    let reopened = open(Options {
        saved: vec![saved.clone()],
        prefill: Some(ConnectPrefill {
            connection: saved.clone(),
            password: None,
        }),
        new_project: Some(other),
        ..Options::default()
    });
    let _reopened_window = present(&reopened.dialog);
    let log = SignalLog::connect(&reopened.dialog, "submitted", |values| {
        values[1].get::<ConnectSubmission>().expect("a submission")
    });
    without_criticals(|| reopened.dialog.imp().connect_button.emit_clicked());

    let edited = log.take().remove(0).pending_save;
    assert!(!edited.is_new);
    assert_eq!(
        edited.connection.project_id,
        Some(active),
        "an edit moved the connection"
    );
}

#[gtk4::test]
fn a_connect_from_new_connection_never_writes_over_a_saved_entry() {
    let saved = SavedConnection {
        safe_mode: tablepro_core::SafeModeLevel::ReadOnly,
        ..shop()
    };
    let harness = open(Options {
        saved: vec![saved.clone()],
        ..Options::default()
    });
    let _window = present(&harness.dialog);
    fill_network(&harness.dialog);
    harness.dialog.imp().name_row.set_text("Shop RW");
    let log = SignalLog::connect(&harness.dialog, "submitted", |values| {
        values[1].get::<ConnectSubmission>().expect("a submission")
    });

    without_criticals(|| harness.dialog.imp().connect_button.emit_clicked());

    let submitted = log.take().remove(0).pending_save;
    assert!(submitted.is_new, "the connect replaced the saved entry");
    assert_ne!(submitted.connection.id, saved.id);
    assert_eq!(submitted.connection.name, "Shop RW");
    assert_eq!(submitted.connection.safe_mode, SafeModeLevel::Silent);
}

#[gtk4::test]
fn stopping_a_test_cancels_establish() {
    let harness = open(Options {
        connector: FakeConnector::new([]).always(FakeEstablish::UntilCancelled),
        ..Options::default()
    });
    fill_network(&harness.dialog);
    let imp = harness.dialog.imp();

    press_test(&harness.dialog);
    assert_eq!(imp.test_row.title(), "Sto_p Test");
    crate::test_support::assert_button_access_keys(&harness.dialog);
    wait_until(WAIT, || harness.connector.calls().len() == 1).expect("the test connect");

    press_test(&harness.dialog);

    assert_eq!(imp.test_row.title(), "_Test Connection");
    crate::test_support::drain_main_context();
    assert!(imp.toasts.borrow().is_empty(), "a stopped test reported something");
    assert_eq!(test_problem(&harness.dialog), None, "a stopped test reported something");
}

#[gtk4::test]
fn cancel_closes_the_dialog_and_submits_nothing() {
    let harness = dialog();
    let window = present(&harness.dialog);
    pick_engine(&harness.dialog, "postgres");
    fill_network(&harness.dialog);
    let shown = || window.visible_dialog().is_some();
    wait_until(WAIT, shown).expect("the dialog");

    harness.dialog.imp().cancel_button.emit_clicked();

    wait_until(WAIT, || !shown()).expect("the dialog to close");
    assert!(harness.connector.calls().is_empty(), "Cancel connected");
}

#[gtk4::test]
fn cancel_on_the_first_page_closes_the_dialog() {
    let harness = dialog();
    let window = present(&harness.dialog);
    let cancel = harness.dialog.imp().engine_cancel_button.get();
    wait_until(WAIT, || cancel.is_mapped()).expect("the page of database types");

    cancel.emit_clicked();

    wait_until(WAIT, || window.visible_dialog().is_none()).expect("the dialog to close");
}

#[gtk4::test]
fn a_failed_test_scrolls_its_reason_into_view() {
    let harness = open(Options {
        connector: FakeConnector::new([failing_tls(TlsFailure::UnknownIssuer)]),
        ..Options::default()
    });
    let window = present(&harness.dialog);
    window.set_default_size(700, 500);
    pick_engine(&harness.dialog, "postgres");
    fill_network(&harness.dialog);
    let imp = harness.dialog.imp();
    wait_until(WAIT, || imp.test_row.is_mapped()).expect("the form");

    press_test(&harness.dialog);

    let in_view = |row: &gtk4::Widget| {
        let viewport = row.ancestor(gtk4::Viewport::static_type()).expect("the form scrolls");
        row.compute_bounds(&viewport)
            .is_some_and(|at| at.height() > 0.0 && at.y() >= 0.0 && at.y() + at.height() <= viewport.height() as f32)
    };
    wait_until(WAIT, || {
        in_view(imp.test_result_row.upcast_ref()) && in_view(imp.test_row.upcast_ref())
    })
    .expect("the reason and the Test button in view");
}

#[gtk4::test]
fn test_success_toast_has_no_count() {
    let harness = open(Options {
        connector: FakeConnector::new([FakeEstablish::Connect(ConnectionScript::default())]),
        ..Options::default()
    });
    fill_network(&harness.dialog);
    let imp = harness.dialog.imp();

    press_test(&harness.dialog);
    wait_until(WAIT, || !imp.toasts.borrow().is_empty()).expect("the test result");

    assert_eq!(imp.toasts.borrow().as_slice(), ["Connection works"]);
    assert_eq!(imp.test_row.title(), "_Test Connection");
    let connections = harness.connector.connections();
    assert_eq!(connections.len(), 1);
    assert_eq!(harness.connector.calls()[0].request.metadata.driver_id, "postgres");
}

fn failing_tls(failure: TlsFailure) -> FakeEstablish {
    FakeEstablish::Fail(ConnectError::Driver(DriverError::Tls {
        failure,
        detail: "the server's words".to_owned(),
    }))
}

#[gtk4::test]
fn a_failed_test_stays_in_the_form_with_the_button_that_fixes_it() {
    let harness = open(Options {
        connector: FakeConnector::new([failing_tls(TlsFailure::UnknownIssuer)]),
        ..Options::default()
    });
    let imp = harness.dialog.imp();
    let _window = present(&harness.dialog);
    pick_engine(&harness.dialog, "postgres");
    fill_network(&harness.dialog);
    assert_eq!(test_problem(&harness.dialog), None);

    press_test(&harness.dialog);
    wait_until(WAIT, || test_problem(&harness.dialog).is_some()).expect("the test result");

    let problem = test_problem(&harness.dialog).expect("the problem");
    assert!(problem.contains("CA certificate"), "{problem}");
    assert_eq!(imp.test_result_row.title(), "Could Not Connect");
    assert_eq!(imp.test_result_row.subtitle_lines(), 0, "a long message is cut");
    assert!(imp.test_result_row.is_subtitle_selectable());
    assert!(imp.toasts.borrow().is_empty(), "the failure shows twice");
    let said = crate::ui::a11y::announced_in(&harness.dialog);
    assert!(said.iter().any(|(message, _)| message.contains(&problem)), "{said:?}");

    imp.host_row.set_text("db2.example.com");
    assert_eq!(
        test_problem(&harness.dialog),
        Some(problem),
        "typing took the message away"
    );

    assert!(imp.test_fix_row.is_visible());
    assert_eq!(imp.test_fix_row.title(), TlsRemedy::ChooseCaCertificate.label());
    imp.test_fix_row.emit_by_name::<()>("activated", &[]);

    assert!(harness.dialog.is_showing(Page::Network));
    assert!(imp.tls_section.imp().certificates_row.is_expanded());
}

#[gtk4::test]
fn a_test_with_no_setting_to_change_offers_no_fix_and_the_next_one_clears_it() {
    let harness = open(Options {
        connector: FakeConnector::new([
            failing_tls(TlsFailure::Expired),
            FakeEstablish::Connect(ConnectionScript::default()),
        ]),
        ..Options::default()
    });
    fill_network(&harness.dialog);
    let imp = harness.dialog.imp();
    press_test(&harness.dialog);
    wait_until(WAIT, || test_problem(&harness.dialog).is_some()).expect("the test result");
    assert!(!imp.test_fix_row.is_visible());

    press_test(&harness.dialog);

    assert_eq!(
        test_problem(&harness.dialog),
        None,
        "the old result stands beside a new test"
    );
    wait_until(WAIT, || !imp.toasts.borrow().is_empty()).expect("the test result");
    assert_eq!(imp.toasts.borrow().as_slice(), ["Connection works"]);
    assert_eq!(test_problem(&harness.dialog), None);
}

#[gtk4::test]
fn another_engine_or_url_drops_the_failed_test_of_the_one_before() {
    let harness = open(Options {
        connector: FakeConnector::new([failing_tls(TlsFailure::Expired), failing_tls(TlsFailure::Expired)]),
        ..Options::default()
    });
    let fail = || {
        fill_network(&harness.dialog);
        press_test(&harness.dialog);
        wait_until(WAIT, || test_problem(&harness.dialog).is_some()).expect("the test result");
    };

    fail();
    select(&harness.dialog, "mysql");
    assert_eq!(test_problem(&harness.dialog), None, "the engine changed");

    fail();
    paste_url(&harness.dialog, "mysql://ada@db2.example.com/shop");
    assert_eq!(test_problem(&harness.dialog), None, "the URL names another server");
}

#[gtk4::test]
fn another_engine_or_url_stops_a_running_test() {
    let changes: [fn(&ConnectDialog); 2] = [
        |dialog| {
            assert!(dialog.imp().navigation.pop());
            pick_engine(dialog, "mysql");
        },
        |dialog| paste_url(dialog, "mysql://ada@db2.example.com/shop"),
    ];
    for change in changes {
        let release = tokio_util::sync::CancellationToken::new();
        let harness = open(Options {
            connector: FakeConnector::new([FakeEstablish::FailAfterRelease {
                release: release.clone(),
                error: ConnectError::Driver(DriverError::Tls {
                    failure: TlsFailure::UnknownIssuer,
                    detail: "unknown issuer".to_owned(),
                }),
            }]),
            ..Options::default()
        });
        pick_engine(&harness.dialog, "postgres");
        fill_network(&harness.dialog);
        let imp = harness.dialog.imp();
        press_test(&harness.dialog);
        wait_until(WAIT, || harness.connector.calls().len() == 1).expect("the test connect");

        change(&harness.dialog);

        assert!(!imp.testing.get(), "the test of PostgreSQL went on under MySQL");
        assert_eq!(imp.test_row.title(), "_Test Connection");
        release.cancel();
        crate::test_support::drain_main_context();
        assert_eq!(harness.dialog.form().driver_id, "mysql");
        assert_eq!(
            test_problem(&harness.dialog),
            None,
            "PostgreSQL's failure shows under MySQL"
        );
    }
}

#[gtk4::test]
fn a_new_connection_picks_its_engine_first_and_can_go_back_to_it() {
    let harness = open(Options {
        remembered: "clickhouse",
        ..Options::default()
    });
    let dialog = &harness.dialog;
    let imp = dialog.imp();
    let _window = present(dialog);
    assert!(dialog.is_showing(Page::Engine));
    wait_until(WAIT, || {
        dialog
            .focus()
            .and_downcast::<adw::ActionRow>()
            .is_some_and(|row| row.title() == "ClickHouse")
    })
    .expect("the focus on the engine used last");
    let engines = descendants(&*imp.engine_group)
        .into_iter()
        .filter(|widget| widget.is::<adw::ActionRow>())
        .count();
    assert_eq!(engines, registry().iter().count());

    pick_engine(dialog, "mysql");

    assert!(dialog.is_showing(Page::Form));
    assert!(
        dialog.focus().is_some_and(|focus| focus.is_ancestor(&*imp.name_row)),
        "the focus stayed on the page behind"
    );
    assert_eq!(dialog.form().driver_id, "mysql");
    assert_eq!(imp.form_page.title(), "Connect to MySQL");
    assert!(!imp.driver_row.is_visible(), "the engine is asked for twice");
    fill_network(dialog);

    assert!(imp.navigation.pop());
    pick_engine(dialog, "postgres");

    assert!(dialog.is_showing(Page::Form));
    assert_eq!(dialog.form().driver_id, "postgres");
    assert_eq!(dialog.form().host, "db.example.com", "going back lost what was typed");
    // A second press on a row while its page slides in.
    pick_engine(dialog, "postgres");
    assert_eq!(imp.navigation.navigation_stack().n_items(), 2);
}

#[gtk4::test]
fn an_edit_a_reopened_connect_and_a_url_open_on_the_form() {
    let saved = shop();
    let editing = open(Options {
        saved: vec![saved.clone()],
        mode: ConnectDialogMode::Edit(Box::new(saved.clone())),
        ..Options::default()
    });
    assert!(editing.dialog.is_showing(Page::Form));
    assert_eq!(editing.dialog.imp().form_page.title(), "Edit Connection");
    assert!(
        editing.dialog.imp().driver_row.is_visible(),
        "an edit cannot change the engine"
    );
    assert_eq!(
        editing.dialog.imp().navigation.navigation_stack().n_items(),
        1,
        "an edit goes back to a page it skipped"
    );

    let reopened = open(Options {
        saved: vec![saved.clone()],
        prefill: Some(ConnectPrefill {
            connection: saved,
            password: None,
        }),
        ..Options::default()
    });
    assert!(reopened.dialog.is_showing(Page::Form));
    assert_eq!(reopened.dialog.imp().navigation.navigation_stack().n_items(), 2);

    let pasted = dialog();
    paste_url(&pasted.dialog, "ftp://ada@example.com");
    assert!(
        pasted.dialog.is_showing(Page::Engine),
        "a refused URL left its row behind"
    );
    paste_url(&pasted.dialog, "mysql://ada@db.example.com/shop");
    assert!(pasted.dialog.is_showing(Page::Form));

    let linked = dialog();
    let url = tablepro_core::connection_url::parse("postgresql://ada@db.example.com/shop").expect("a URL");
    linked.dialog.fill_from_link(url);
    assert!(linked.dialog.is_showing(Page::Form));
}

#[gtk4::test]
fn the_form_opens_each_page_that_has_something_on_it() {
    let harness = dialog();
    let imp = harness.dialog.imp();
    for (row, page) in [
        (&imp.network_row, Page::Network),
        (&imp.safety_row, Page::Safety),
        (&imp.advanced_row, Page::Advanced),
    ] {
        harness.dialog.show_page(Page::Form);
        row.emit_by_name::<()>("activated", &[]);
        assert!(harness.dialog.is_showing(page), "{page:?}");
    }

    harness.dialog.show_page(Page::Network);
    select(&harness.dialog, "sqlite");
    assert!(!imp.network_row.is_visible(), "a file has no network");
    assert!(
        harness.dialog.is_showing(Page::Form),
        "a page with nothing on it stayed open"
    );
    select(&harness.dialog, "postgres");
    assert!(imp.network_row.is_visible());
}

#[gtk4::test]
fn a_field_is_revealed_on_the_page_that_holds_it() {
    let harness = open(Options {
        ai_assistant: true,
        ..Options::default()
    });
    let _window = present(&harness.dialog);

    harness.dialog.reveal_field(FormField::SshHost);
    assert!(harness.dialog.is_showing(Page::Network));

    harness.dialog.reveal_field(FormField::AiPolicy);
    assert!(harness.dialog.is_showing(Page::Safety));

    harness.dialog.reveal_field(FormField::Username);
    assert!(harness.dialog.is_showing(Page::Form));
    assert_eq!(harness.dialog.imp().navigation.navigation_stack().n_items(), 2);
}

#[gtk4::test]
fn a_problem_on_the_network_page_shows_on_the_row_that_opens_it() {
    let harness = open(Options {
        environment: SshEnvironment {
            agent: true,
            default_key: None,
        },
        ..Options::default()
    });
    fill_network(&harness.dialog);
    let imp = harness.dialog.imp();
    let shown = || imp.network_row.subtitle().map(|text| text.to_string());
    assert!(!imp.network_row.has_css_class("error"));

    imp.ssh_section.enable();

    assert!(!imp.connect_button.is_sensitive());
    assert!(
        imp.network_row.has_css_class("error"),
        "nothing on the form says why Connect is off"
    );
    assert_eq!(shown(), imp.connect_button.tooltip_text().map(|text| text.to_string()));

    imp.ssh_section.set_host("prod-bastion");

    assert!(!imp.network_row.has_css_class("error"));
    assert!(
        shown().is_some_and(|text| text.ends_with("SSH tunnel on")),
        "{:?}",
        shown()
    );
}

/// What the row that opens `page` says the page is set to.
fn summary(dialog: &ConnectDialog, page: Page) -> String {
    let imp = dialog.imp();
    let row = match page {
        Page::Network => imp.network_row.get(),
        Page::Safety => imp.safety_row.get(),
        Page::Advanced => imp.advanced_row.get(),
        Page::Engine | Page::Form => panic!("no row opens {page:?}"),
    };
    row.subtitle().map(|text| text.to_string()).unwrap_or_default()
}

#[gtk4::test]
fn the_network_row_names_each_setting_its_page_holds() {
    let harness = dialog();
    fill_network(&harness.dialog);
    let imp = harness.dialog.imp();
    let shown = || summary(&harness.dialog, Page::Network);
    assert_eq!(shown(), "Encryption: Prefer · Channel binding off · SSH tunnel off");

    select_mode(&harness.dialog, TlsMode::Require);
    imp.binding_row.set_active(true);
    assert_eq!(shown(), "Encryption: Require · Channel binding on · SSH tunnel off");

    imp.host_row.set_text("/var/run/postgresql");
    assert_eq!(shown(), "Channel binding on", "a socket takes no TLS and no tunnel");

    select(&harness.dialog, "mongodb");
    imp.host_row.set_text("mongo1.example.com");
    select_mode(&harness.dialog, TlsMode::VerifyFull);
    assert_eq!(shown(), "Replica set off · Encryption: Verify full · SSH tunnel off");
    imp.more_hosts_row.set_text("mongo2.example.com");
    assert!(shown().starts_with("Replica set on · "), "{}", shown());
    imp.replica_set_row.set_text("rs0 <eu>");
    assert!(shown().starts_with("Replica set: rs0 <eu> · "), "{}", shown());
    assert!(!imp.network_row.uses_markup());
}

#[gtk4::test]
fn the_safety_and_advanced_rows_follow_their_pages() {
    let harness = open(Options {
        ai_assistant: true,
        ..Options::default()
    });
    let imp = harness.dialog.imp();
    let safety = || summary(&harness.dialog, Page::Safety);
    let advanced = || summary(&harness.dialog, Page::Advanced);
    assert_eq!(
        safety(),
        "Safe Mode: Off · MCP clients: Read-Only · AI assistant: Ask Each Time"
    );
    assert_eq!(advanced(), "Query timeout from Preferences");

    imp.safe_mode_row.set_selected(1);
    imp.external_access_row.set_selected(0);
    imp.ai_policy_row.set_selected(2);
    assert_eq!(
        safety(),
        "Safe Mode: Ask First · MCP clients: Blocked · AI assistant: Never"
    );

    imp.query_timeout_row.set_enable_expansion(true);
    imp.query_timeout_seconds_row.set_value(90.0);
    assert_eq!(advanced(), "Query timeout: 90 seconds");
    imp.query_timeout_seconds_row.set_value(0.0);
    assert_eq!(advanced(), "No query timeout");
}

#[gtk4::test]
fn the_safety_row_says_whether_a_file_may_reach_others() {
    let harness = dialog();
    select(&harness.dialog, "duckdb");
    let imp = harness.dialog.imp();
    let root = tempfile::tempdir().expect("tempdir");
    imp.file_row
        .adopt_choice(root.path().join("sales.duckdb"), FileOpenMode::OpenExisting);
    assert_eq!(
        summary(&harness.dialog, Page::Safety),
        "Safe Mode: Off · File access off · MCP clients: Read-Only"
    );

    imp.file_access_row.set_active(true);

    assert_eq!(
        summary(&harness.dialog, Page::Safety),
        "Safe Mode: Off · File access on · MCP clients: Read-Only"
    );
}

#[gtk4::test]
fn the_tls_remedy_opens_the_certificate_rows() {
    let harness = dialog();
    let section = harness.dialog.imp().tls_section.get();
    assert!(!section.imp().certificates_row.is_expanded());

    harness
        .dialog
        .reveal_field(remedy_field(TlsRemedy::ChooseCaCertificate));

    assert!(section.imp().certificates_row.is_expanded());
}

#[gtk4::test]
fn a_ca_file_is_offered_and_sent_only_with_verify_full() {
    let harness = dialog();
    fill_network(&harness.dialog);
    let section = harness.dialog.imp().tls_section.get();
    let ca = std::path::PathBuf::from("/etc/tls/ca.pem");
    section.set_file_path(FormField::CaFile, Some(ca.clone()));
    let index_of = |wanted: TlsMode| {
        section
            .imp()
            .modes
            .borrow()
            .iter()
            .position(|mode| *mode == wanted)
            .expect("PostgreSQL offers the mode") as u32
    };
    let sent_ca = || {
        let valid = harness.dialog.form().validate(caps_of("postgres")).expect("valid");
        let RequestTarget::Network { tls, .. } = valid.target else {
            panic!("expected a network target");
        };
        tls.ca_file
    };

    section.imp().encryption_row.set_selected(index_of(TlsMode::Require));
    assert!(!section.imp().ca_row.is_visible(), "Require offered a CA file");
    assert_eq!(sent_ca(), None, "Require sent a CA file it would not read");

    section.imp().encryption_row.set_selected(index_of(TlsMode::VerifyFull));
    assert!(section.imp().ca_row.is_visible());
    assert_eq!(sent_ca(), Some(ca), "the CA file chosen before was lost");
}

#[gtk4::test]
fn sql_server_offers_strict_and_reads_a_ca_file_with_it() {
    let harness = dialog();
    select(&harness.dialog, "mssql");
    fill_network(&harness.dialog);
    let section = harness.dialog.imp().tls_section.get();
    let strict = section
        .imp()
        .modes
        .borrow()
        .iter()
        .position(|mode| *mode == TlsMode::Strict)
        .expect("SQL Server offers strict") as u32;
    assert_eq!(section.imp().encryption_modes.string(strict).as_deref(), Some("Strict"));
    let ca = std::path::PathBuf::from("/etc/tls/ca.pem");
    section.set_file_path(FormField::CaFile, Some(ca.clone()));

    section.imp().encryption_row.set_selected(strict);

    assert!(section.imp().ca_row.is_visible(), "Strict hid the CA row");
    let valid = harness.dialog.form().validate(caps_of("mssql")).expect("valid");
    let RequestTarget::Network { tls, .. } = valid.target else {
        panic!("expected a network target");
    };
    assert_eq!(tls.mode, TlsMode::Strict);
    assert_eq!(tls.ca_file, Some(ca));
}

#[gtk4::test]
fn the_encryption_remedy_focuses_the_mode_even_with_tls_off() {
    let harness = dialog();
    let _window = present(&harness.dialog);
    select(&harness.dialog, "mssql");
    let section = harness.dialog.imp().tls_section.get();
    let disable = section
        .imp()
        .modes
        .borrow()
        .iter()
        .position(|mode| *mode == TlsMode::Disable)
        .expect("SQL Server can turn TLS off") as u32;
    section.imp().encryption_row.set_selected(disable);
    let row = section.imp().encryption_row.get();
    wait_until(WAIT, || harness.dialog.imp().engine_group.is_mapped()).expect("the dialog never showed");

    harness.dialog.reveal_field(remedy_field(TlsRemedy::ChangeEncryption));

    wait_until(WAIT, || row.is_focus()).expect("the encryption row never took the focus");
    assert!(!section.imp().certificates_row.is_expanded());
}

#[gtk4::test]
fn agent_is_default_with_ssh_auth_sock() {
    let with_agent = open(Options {
        environment: SshEnvironment {
            agent: true,
            default_key: Some("/home/u/.ssh/id_ed25519".into()),
        },
        ..Options::default()
    });
    let section = with_agent.dialog.imp().ssh_section.get();
    section.enable();
    assert_eq!(section.form_state().map(|state| state.auth), Some(SshAuthChoice::Agent));

    let key_only = open(Options {
        environment: SshEnvironment {
            agent: false,
            default_key: Some("/home/u/.ssh/id_ed25519".into()),
        },
        ..Options::default()
    });
    let section = key_only.dialog.imp().ssh_section.get();
    section.enable();
    let state = section.form_state().expect("the tunnel is on");
    assert_eq!(state.auth, SshAuthChoice::PrivateKey);
    assert_eq!(state.key_path, "/home/u/.ssh/id_ed25519");
}

#[gtk4::test]
fn an_ssh_alias_alone_is_enough_to_connect() {
    let harness = open(Options {
        environment: SshEnvironment {
            agent: true,
            default_key: None,
        },
        ..Options::default()
    });
    fill_network(&harness.dialog);
    let section = harness.dialog.imp().ssh_section.get();

    section.enable();
    assert!(
        !harness.dialog.imp().connect_button.is_sensitive(),
        "an empty SSH host passed"
    );
    section.set_host("prod-bastion");

    assert!(harness.dialog.imp().connect_button.is_sensitive());
    let RequestTarget::Network { ssh, .. } = harness
        .dialog
        .form()
        .validate(caps_of("postgres"))
        .expect("valid")
        .target
    else {
        panic!("expected a network target");
    };
    let ssh = ssh.expect("the tunnel is on");
    assert_eq!(ssh.destination.host(), "prod-bastion");
    assert_eq!(ssh.destination.port(), None);
    assert_eq!(ssh.destination.user(), None);
}

#[gtk4::test]
fn every_row_has_an_accessible_name() {
    let harness = dialog();
    let imp = harness.dialog.imp();
    let tls = imp.tls_section.imp();
    let rows: Vec<gtk4::Widget> = vec![
        imp.name_row.get().upcast(),
        imp.driver_row.get().upcast(),
        imp.host_row.get().upcast(),
        imp.port_row.get().upcast(),
        imp.oracle_type_row.get().upcast(),
        imp.oracle_type_toggle.get().upcast(),
        imp.database_row.get().upcast(),
        imp.file_row.get().upcast(),
        imp.auth_mode_row.get().upcast(),
        imp.username_row.get().upcast(),
        imp.password_row.get().upcast(),
        imp.oracle_role_row.get().upcast(),
        imp.oracle_encryption_row.get().upcast(),
        imp.remember_row.get().upcast(),
        imp.safe_mode_row.get().upcast(),
        imp.external_access_row.get().upcast(),
        imp.ai_policy_row.get().upcast(),
        imp.query_timeout_row.get().upcast(),
        imp.query_timeout_seconds_row.get().upcast(),
        imp.color_row.get().upcast(),
        imp.group_row.get().upcast(),
        imp.icon_row.get().upcast(),
        imp.tags_row.get().upcast(),
        imp.network_row.get().upcast(),
        imp.safety_row.get().upcast(),
        imp.advanced_row.get().upcast(),
        imp.test_result_row.get().upcast(),
        imp.test_row.get().upcast(),
        tls.encryption_row.get().upcast(),
        tls.certificates_row.get().upcast(),
        tls.ca_row.get().upcast(),
        tls.certificate_row.get().upcast(),
        tls.key_row.get().upcast(),
        tls.server_name_row.get().upcast(),
    ];
    let rows = rows.into_iter().chain(imp.ssh_section.rows());
    for row in rows {
        assert_labelled(&row).unwrap_or_else(|problem| panic!("{problem:?}"));
    }

    for button in [
        tls.ca_clear_button.get(),
        tls.certificate_clear_button.get(),
        tls.key_clear_button.get(),
        tls.ca_choose_button.get(),
    ] {
        assert!(
            gtk4::test_accessible_has_property(&button, AccessibleProperty::Label),
            "{:?} has no accessible name",
            button.tooltip_text()
        );
    }
}

fn shop() -> SavedConnection {
    let form = ConnectForm {
        name: "Shop".to_owned(),
        host: "db.example.com".to_owned(),
        database: "sales".to_owned(),
        username: "app".to_owned(),
        ..ConnectForm::new("postgres", caps_of("postgres"))
    };
    let valid = form.validate(caps_of("postgres")).expect("valid");
    form.saved_connection(caps_of("postgres"), &valid, Uuid::new_v4(), None)
}

/// The connect dialog editing `saved`, which is in the list with its
/// password in the keyring.
fn editing(saved: &SavedConnection, connector: FakeConnector) -> Harness {
    let harness = open(Options {
        connector,
        saved: vec![saved.clone()],
        mode: ConnectDialogMode::Edit(Box::new(saved.clone())),
        ..Options::default()
    });
    let (vault, id) = (harness.vault.clone(), saved.id);
    crate::test_support::finish_on_main(WAIT, async move {
        vault
            .store(id, SecretKind::DatabasePassword, &SecretString::from("s3cret"), "label")
            .await
    })
    .expect("the store to end")
    .expect("the password");
    harness
}

#[gtk4::test]
fn edit_dialog_prefills_and_saves_same_id() {
    let saved = shop();
    let harness = editing(&saved, FakeConnector::new([]));
    let _window = present(&harness.dialog);
    let imp = harness.dialog.imp();
    assert_eq!(harness.dialog.title(), "Edit Connection");
    assert_eq!(imp.connect_button.label().as_deref(), Some("_Save"));
    crate::test_support::assert_button_access_keys(&harness.dialog);
    assert_eq!(imp.name_row.text(), "Shop");
    assert_eq!(imp.host_row.text(), "db.example.com");
    assert_eq!(imp.password_row.text(), "", "a secret reached the form");
    assert!(
        imp.auth_group
            .description()
            .is_some_and(|text| text.contains("empty to keep")),
        "the password rows do not say they may stay empty"
    );
    let log = SignalLog::connect(&harness.dialog, "saved", |values| {
        values[1].get::<String>().expect("an id")
    });
    let closed = SignalLog::connect(&harness.dialog, "closed", |_| ());
    imp.name_row.set_text("Shop (EU)");
    imp.host_row.set_text("db2.example.com");

    without_criticals(|| {
        imp.connect_button.emit_clicked();
        wait_until(WAIT, || log.count() == 1).expect("the save");
    });

    assert_eq!(closed.count(), 1, "the landed save left the dialog open");
    assert_eq!(log.take(), [saved.id.to_string()]);
    let stored = harness.store.load_blocking().expect("the list");
    assert_eq!(stored.len(), 1, "the edit added an entry");
    assert_eq!(stored[0].id, saved.id);
    assert_eq!(stored[0].name, "Shop (EU)");
    assert_eq!(stored[0].host, "db2.example.com");
    assert_eq!(
        harness
            .vault
            .stored_secret(saved.id, SecretKind::DatabasePassword)
            .as_deref(),
        Some("s3cret"),
        "the empty password row lost the saved password"
    );
    assert!(harness.connector.calls().is_empty(), "Save connected");
}

#[gtk4::test]
fn a_refused_save_keeps_the_dialog_open_with_the_reason() {
    let saved = shop();
    let harness = editing(&saved, FakeConnector::new([]));
    harness.vault.fail_store(
        SecretKind::DatabasePassword,
        tablepro_core::credentials::SecretError::Locked,
    );
    let imp = harness.dialog.imp();
    let log = SignalLog::connect(&harness.dialog, "saved", |_| ());
    imp.password_row.set_text("n3w");

    imp.connect_button.emit_clicked();
    wait_until(WAIT, || !imp.toasts.borrow().is_empty()).expect("the reason");

    assert_eq!(log.count(), 0);
    assert!(imp.toasts.borrow()[0].contains("locked"), "{:?}", imp.toasts.borrow());
    assert!(imp.connect_button.is_sensitive(), "Save stayed off after the failure");
    assert_eq!(harness.store.load_blocking().expect("the list")[0], saved);
}

#[gtk4::test]
fn a_save_landing_after_the_user_closed_the_dialog_does_not_close_it_again() {
    let saved = shop();
    let harness = editing(&saved, FakeConnector::new([]));
    let _window = present(&harness.dialog);
    let imp = harness.dialog.imp();
    let log = SignalLog::connect(&harness.dialog, "saved", |_| ());
    let closed = SignalLog::connect(&harness.dialog, "closed", |_| ());
    imp.host_row.set_text("db2.example.com");

    without_criticals(|| {
        imp.connect_button.emit_clicked();
        harness.dialog.close();
        wait_until(WAIT, || log.count() == 1).expect("the save");
    });

    assert_eq!(closed.count(), 1);
    assert_eq!(
        harness.store.load_blocking().expect("the list")[0].host,
        "db2.example.com",
        "closing the dialog lost the save"
    );
}

#[gtk4::test]
fn an_edit_test_logs_in_with_the_kept_password() {
    let saved = shop();
    let harness = editing(
        &saved,
        FakeConnector::new([FakeEstablish::Connect(ConnectionScript::default())]),
    );
    let imp = harness.dialog.imp();

    press_test(&harness.dialog);
    wait_until(WAIT, || !imp.toasts.borrow().is_empty()).expect("the test result");

    assert_eq!(imp.toasts.borrow().as_slice(), ["Connection works"]);
    assert_eq!(tested_password(&harness), "s3cret");
}

#[gtk4::test]
fn an_edit_test_logs_in_with_a_typed_password_it_will_not_keep() {
    let saved = shop();
    let harness = editing(
        &saved,
        FakeConnector::new([FakeEstablish::Connect(ConnectionScript::default())]),
    );
    let imp = harness.dialog.imp();
    imp.password_row.set_text("n3w");
    imp.remember_row.set_active(false);

    press_test(&harness.dialog);
    wait_until(WAIT, || !imp.toasts.borrow().is_empty()).expect("the test result");

    assert_eq!(tested_password(&harness), "n3w", "Test used the stored password");
    assert_eq!(
        harness
            .vault
            .stored_secret(saved.id, SecretKind::DatabasePassword)
            .as_deref(),
        Some("s3cret"),
        "Test changed the keyring"
    );
}

/// The password the first connect logged in with.
fn tested_password(harness: &Harness) -> String {
    let calls = harness.connector.calls();
    let RequestTarget::Network {
        credentials: tablepro_core::Credentials::Password { password, .. },
        ..
    } = &calls[0].request.target
    else {
        panic!("expected a password login");
    };
    secrecy::ExposeSecret::expose_secret(password).to_owned()
}

fn tag_checks(dialog: &ConnectDialog) -> Vec<(String, bool)> {
    dialog
        .imp()
        .tag_checks
        .borrow()
        .iter()
        .map(|(tag, check)| (tag.name.as_str().to_owned(), check.is_active()))
        .collect()
}

fn tick(dialog: &ConnectDialog, name: &str, ticked: bool) {
    let checks = dialog.imp().tag_checks.borrow();
    let (_, check) = checks
        .iter()
        .find(|(tag, _)| tag.name.as_str() == name)
        .unwrap_or_else(|| panic!("no row for {name}"));
    check.set_active(ticked);
}

fn pick_icon(dialog: &ConnectDialog, icon: Option<tablepro_storage::ConnectionIcon>) {
    let position = icon
        .and_then(|icon| {
            tablepro_storage::ConnectionIcon::ALL
                .iter()
                .position(|candidate| *candidate == icon)
        })
        .map_or(0, |at| at + 1);
    dialog
        .imp()
        .icon_row
        .set_selected(u32::try_from(position).expect("a position"));
}

fn tag(name: &str) -> tablepro_storage::ConnectionTag {
    tablepro_storage::ConnectionTag::new(
        tablepro_storage::ConnectionTagName::new(name).expect("a tag name"),
        tablepro_storage::ConnectionColor::Red,
    )
}

#[gtk4::test]
fn the_tags_and_icon_picked_go_with_the_connection_a_connect_saves() {
    let (acme, production) = (tag("acme"), tag("production"));
    let harness = open(Options {
        tags: vec![acme, production.clone()],
        ..Options::default()
    });
    let _window = present(&harness.dialog);
    fill_network(&harness.dialog);
    assert_eq!(
        tag_checks(&harness.dialog),
        [("acme".to_owned(), false), ("production".to_owned(), false)]
    );
    assert_eq!(harness.dialog.imp().tags_row.subtitle().as_str(), "None");
    tick(&harness.dialog, "production", true);
    pick_icon(&harness.dialog, Some(tablepro_storage::ConnectionIcon::Shield));
    let submissions = SignalLog::connect(&harness.dialog, "submitted", |values| {
        values[1].get::<ConnectSubmission>().expect("a submission")
    });

    assert_eq!(harness.dialog.imp().tags_row.subtitle().as_str(), "production");
    without_criticals(|| harness.dialog.imp().connect_button.emit_clicked());

    let saved = submissions.take().remove(0).pending_save.connection;
    assert_eq!(saved.tags, [production.id]);
    assert_eq!(
        saved.icon,
        Some(tablepro_storage::LibraryIcon::Named(
            tablepro_storage::ConnectionIcon::Shield
        ))
    );
}

#[gtk4::test]
fn an_edit_opens_on_its_tags_and_icon_and_saves_what_changed() {
    let (acme, production) = (tag("acme"), tag("production"));
    let saved = SavedConnection {
        tags: vec![acme.id],
        icon: Some(tablepro_storage::LibraryIcon::Named(
            tablepro_storage::ConnectionIcon::Cloud,
        )),
        ..shop()
    };
    let harness = open(Options {
        tags: vec![acme, production.clone()],
        saved: vec![saved.clone()],
        mode: ConnectDialogMode::Edit(Box::new(saved.clone())),
        ..Options::default()
    });
    let _window = present(&harness.dialog);
    let imp = harness.dialog.imp();

    assert_eq!(
        tag_checks(&harness.dialog),
        [("acme".to_owned(), true), ("production".to_owned(), false)]
    );
    assert_eq!(
        harness.dialog.picked_icon(),
        Some(tablepro_storage::ConnectionIcon::Cloud)
    );
    let cloud = crate::ui::icons::connection_icon(tablepro_storage::ConnectionIcon::Cloud);
    assert!(
        crate::test_support::descendants(&*imp.icon_row)
            .into_iter()
            .filter_map(|widget| widget.downcast::<gtk4::Image>().ok())
            .any(|image| image.is_visible() && image.icon_name().is_some_and(|name| name.as_str() == cloud)),
        "the picked icon does not show in the row"
    );
    tick(&harness.dialog, "acme", false);
    tick(&harness.dialog, "production", true);
    pick_icon(&harness.dialog, None);
    let log = SignalLog::connect(&harness.dialog, "saved", |_| ());

    without_criticals(|| {
        imp.connect_button.emit_clicked();
        wait_until(WAIT, || log.count() == 1).expect("the save");
    });

    let stored = harness.store.load_blocking().expect("the list");
    assert_eq!(stored[0].tags, [production.id]);
    assert_eq!(stored[0].icon, None);
}

fn pick_color(dialog: &ConnectDialog, color: Option<tablepro_storage::ConnectionColor>) {
    let position = color
        .and_then(|color| {
            tablepro_storage::ConnectionColor::ALL
                .iter()
                .position(|candidate| *candidate == color)
        })
        .map_or(0, |at| at + 1);
    dialog
        .imp()
        .color_row
        .set_selected(u32::try_from(position).expect("a position"));
}

fn two_groups() -> [(Uuid, String); 2] {
    [
        (Uuid::new_v4(), "Work".to_owned()),
        (Uuid::new_v4(), "Work / EU".to_owned()),
    ]
}

#[gtk4::test]
fn a_new_connection_takes_the_color_and_group_picked_and_a_url_keeps_them() {
    let groups = two_groups();
    let harness = open(Options {
        groups: groups.to_vec(),
        ..Options::default()
    });
    let _window = present(&harness.dialog);
    let imp = harness.dialog.imp();
    assert!(imp.group_row.is_visible());
    assert_eq!((harness.dialog.form().color, harness.dialog.form().group), (None, None));

    pick_color(&harness.dialog, Some(tablepro_storage::ConnectionColor::Teal));
    imp.group_row.set_selected(2);
    paste_url(&harness.dialog, "postgresql://ada:pw@db.example.com/shop");
    let submissions = SignalLog::connect(&harness.dialog, "submitted", |values| {
        values[1].get::<ConnectSubmission>().expect("a submission")
    });
    without_criticals(|| imp.connect_button.emit_clicked());

    let saved = submissions.take().remove(0).pending_save.connection;
    assert_eq!(saved.color, Some(tablepro_storage::ConnectionColor::Teal));
    assert_eq!(saved.group_id, Some(groups[1].0));
}

#[gtk4::test]
fn an_edit_opens_on_its_color_and_group_and_saves_what_changed() {
    let work = crate::test_support::group_id("Work");
    let saved = SavedConnection {
        color: Some(tablepro_storage::ConnectionColor::Red),
        group_id: Some(work),
        ..shop()
    };
    let harness = open(Options {
        groups: vec![(work, "Work".to_owned())],
        saved: vec![saved.clone()],
        mode: ConnectDialogMode::Edit(Box::new(saved)),
        ..Options::default()
    });
    let _window = present(&harness.dialog);
    let imp = harness.dialog.imp();
    let form = harness.dialog.form();
    assert_eq!(form.color, Some(tablepro_storage::ConnectionColor::Red));
    assert_eq!((form.group, imp.group_row.selected()), (Some(work), 1));
    pick_color(&harness.dialog, Some(tablepro_storage::ConnectionColor::Slate));
    imp.group_row.set_selected(0);
    let log = SignalLog::connect(&harness.dialog, "saved", |_| ());

    without_criticals(|| {
        imp.connect_button.emit_clicked();
        wait_until(WAIT, || log.count() == 1).expect("the save");
    });

    let stored = harness.store.load_blocking().expect("the list");
    assert_eq!(stored[0].color, Some(tablepro_storage::ConnectionColor::Slate));
    assert_eq!(stored[0].group_id, None);
}

#[gtk4::test]
fn the_color_and_group_of_a_new_connection_come_back_in_its_edit() {
    let groups = [
        (crate::test_support::group_id("Work"), "Work".to_owned()),
        (crate::test_support::group_id("Archive"), "Archive".to_owned()),
    ];
    let create = open(Options {
        groups: groups.to_vec(),
        ..Options::default()
    });
    let _window = present(&create.dialog);
    pick_engine(&create.dialog, "postgres");
    fill_network(&create.dialog);
    pick_color(&create.dialog, Some(tablepro_storage::ConnectionColor::Blue));
    create.dialog.imp().group_row.set_selected(1);
    let submissions = SignalLog::connect(&create.dialog, "submitted", |values| {
        values[1].get::<ConnectSubmission>().expect("a submission")
    });
    without_criticals(|| create.dialog.imp().connect_button.emit_clicked());
    let created = submissions.take().remove(0).pending_save.connection;

    let edit = open(Options {
        groups: groups.to_vec(),
        saved: vec![created.clone()],
        mode: ConnectDialogMode::Edit(Box::new(created)),
        ..Options::default()
    });
    let _edit_window = present(&edit.dialog);
    let imp = edit.dialog.imp();
    let form = edit.dialog.form();
    assert_eq!(form.color, Some(tablepro_storage::ConnectionColor::Blue));
    assert_eq!(form.group, Some(groups[0].0));
    pick_color(&edit.dialog, Some(tablepro_storage::ConnectionColor::Teal));
    imp.group_row.set_selected(2);
    let log = SignalLog::connect(&edit.dialog, "saved", |_| ());

    without_criticals(|| {
        imp.connect_button.emit_clicked();
        wait_until(WAIT, || log.count() == 1).expect("the save");
    });

    let stored = edit.store.load_blocking().expect("the list");
    assert_eq!(stored[0].color, Some(tablepro_storage::ConnectionColor::Teal));
    assert_eq!(stored[0].group_id, Some(groups[1].0));
}

#[gtk4::test]
fn a_long_group_path_shows_whole_and_leaves_the_form_its_width() {
    let path = "Customers & partners / ".repeat(12);
    let harness = open(Options {
        groups: vec![(Uuid::new_v4(), path.clone())],
        ..Options::default()
    });
    let _window = present(&harness.dialog);
    harness.dialog.show_page(Page::Form);
    let imp = harness.dialog.imp();
    assert_eq!(imp.group_row.subtitle().as_deref(), Some("None"));

    imp.group_row.set_selected(1);

    assert_eq!(imp.group_row.subtitle().as_deref(), Some(path.as_str()));
    let (width, ..) = imp.form_page.measure(gtk4::Orientation::Horizontal, -1);
    assert!(width <= 360, "the path widened the form to {width}");
}

// A sync can bring a connection before its group.
#[gtk4::test]
fn a_group_the_list_does_not_have_yet_stays_until_another_is_picked() {
    let groups = two_groups();
    let missing = Uuid::new_v4();
    let saved = SavedConnection {
        group_id: Some(missing),
        ..shop()
    };
    let harness = open(Options {
        groups: groups.to_vec(),
        saved: vec![saved.clone()],
        mode: ConnectDialogMode::Edit(Box::new(saved)),
        ..Options::default()
    });
    let imp = harness.dialog.imp();

    assert_eq!(harness.dialog.form().group, Some(missing));
    imp.group_row.set_selected(1);
    assert_eq!(harness.dialog.form().group, Some(groups[0].0));
    imp.group_row.set_selected(0);
    assert_eq!(harness.dialog.form().group, None);
}

#[gtk4::test]
fn with_no_group_to_pick_the_group_row_is_gone() {
    assert!(!dialog().dialog.imp().group_row.is_visible());
}

#[gtk4::test]
fn a_tag_name_is_listed_as_text_not_markup() {
    let odd = tag("R&D <prod>");
    let harness = open(Options {
        tags: vec![odd],
        ..Options::default()
    });

    tick(&harness.dialog, "R&D <prod>", true);

    let row = &harness.dialog.imp().tags_row;
    assert!(!row.uses_markup());
    assert_eq!(row.subtitle().as_str(), "R&D <prod>");
}

#[gtk4::test]
fn connect_waits_while_a_tag_made_from_the_dialog_is_written() {
    let harness = dialog();
    let imp = harness.dialog.imp();
    fill_network(&harness.dialog);
    harness.dialog.refresh();
    assert!(imp.connect_button.is_sensitive());

    imp.creating_tag.set(true);
    harness.dialog.refresh();

    assert!(
        !imp.connect_button.is_sensitive(),
        "Connect could leave the new tag off"
    );
    assert_eq!(
        harness.dialog.build_submission().err().as_deref(),
        Some("Creating the tag…")
    );
    imp.creating_tag.set(false);
    harness.dialog.refresh();
    assert!(imp.connect_button.is_sensitive());
}

fn paste_url(dialog: &ConnectDialog, url: &str) {
    let row = &dialog.imp().url_row;
    row.set_text(url);
    row.emit_by_name::<()>("apply", &[]);
}

#[gtk4::test]
fn a_pasted_url_fills_the_form_and_leaves_no_password_in_its_row() {
    let harness = dialog();
    let imp = harness.dialog.imp();
    imp.name_row.set_text("Billing");

    paste_url(
        &harness.dialog,
        "mysql://ada:p%40ss@db.example.com:3307/shop?ssl-mode=REQUIRED",
    );

    let form = harness.dialog.form();
    assert_eq!(form.driver_id, "mysql");
    assert_eq!((form.host.as_str(), form.port), ("db.example.com", 3307));
    assert_eq!((form.database.as_str(), form.username.as_str()), ("shop", "ada"));
    assert_eq!(imp.password_row.text(), "p@ss");
    assert_eq!(form.tls.mode, TlsMode::Require);
    assert_eq!(form.name, "Billing", "the URL replaced a name it does not carry");
    assert_eq!(imp.url_row.text(), "", "the URL, password and all, stayed in its row");
    assert!(!imp.url_row.has_css_class("error"));
    assert!(imp.connect_button.is_sensitive());
}

#[gtk4::test]
fn a_url_the_parser_refuses_marks_its_row_and_says_why_without_echoing_it() {
    let harness = dialog();
    let imp = harness.dialog.imp();

    paste_url(&harness.dialog, "ftp://ada:hunter2@example.com");

    assert!(imp.url_row.has_css_class("error"));
    assert!(gtk4::test_accessible_has_state(
        imp.url_row.upcast_ref::<gtk4::Widget>(),
        AccessibleState::Invalid
    ));
    let toasts = imp.toasts.borrow().clone();
    assert_eq!(toasts, ["No driver opens ftp URLs."]);
    assert!(!toasts[0].contains("hunter2"));
    assert_eq!(
        harness.dialog.form().driver_id,
        "postgres",
        "a refused URL changed the driver"
    );

    imp.url_row.set_text("postgresql://db.example.com/shop");
    assert!(
        !imp.url_row.has_css_class("error"),
        "the mark outlived the text it was for"
    );
}

#[gtk4::test]
fn a_url_says_which_of_its_parameters_it_did_not_use() {
    let harness = dialog();

    paste_url(
        &harness.dialog,
        "postgresql://ada@db.example.com/shop?schema=reporting&connect_timeout=5",
    );

    assert_eq!(harness.dialog.form().host, "db.example.com");
    assert_eq!(
        harness.dialog.imp().toasts.borrow().as_slice(),
        ["Not used from the URL: schema"]
    );
}

#[gtk4::test]
fn the_url_row_is_offered_only_for_a_new_connection() {
    let harness = dialog();
    assert!(harness.dialog.imp().url_group.is_visible());
    assert!(
        !harness.dialog.imp().url_row.activates_default(),
        "Enter would connect instead of reading the URL"
    );

    let saved = shop();
    let editing = open(Options {
        saved: vec![saved.clone()],
        mode: ConnectDialogMode::Edit(Box::new(saved)),
        ..Options::default()
    });
    assert!(!editing.dialog.imp().url_group.is_visible());
}

#[gtk4::test]
fn a_mongodb_url_with_several_hosts_fills_the_replica_set_rows() {
    let harness = dialog();
    let imp = harness.dialog.imp();

    paste_url(
        &harness.dialog,
        "mongodb://ada:pw@mongo1.example.com:27017,mongo2.example.com:27018/shop?replicaSet=rs0&authSource=admin",
    );

    assert_eq!(harness.dialog.form().driver_id, "mongodb");
    assert_eq!(imp.host_row.text(), "mongo1.example.com");
    assert_eq!(imp.more_hosts_row.text(), "mongo2.example.com:27018");
    assert_eq!(imp.replica_set_row.text(), "rs0");
    assert_eq!(imp.auth_database_row.text(), "admin");
    assert!(imp.more_hosts_row.is_visible() && imp.replica_set_row.is_visible());
    let options = harness.dialog.form().offered_options(caps_of("mongodb"));
    assert_eq!(options.more_hosts, ["mongo2.example.com:27018"]);
    assert!(imp.connect_button.is_sensitive());

    imp.seed_list_row.set_active(true);
    assert!(!imp.more_hosts_row.is_visible(), "a seed list names the hosts itself");
}

#[gtk4::test]
fn the_socket_switch_trades_the_host_for_the_socket_and_back() {
    let harness = dialog();
    select(&harness.dialog, "mysql");
    fill_network(&harness.dialog);
    select_mode(&harness.dialog, TlsMode::Require);
    let imp = harness.dialog.imp();
    assert!(imp.socket_row.is_visible());
    assert!(imp.tls_section.is_visible() && imp.ssh_section.is_visible());

    imp.socket_row.set_active(true);

    assert!(imp.host_row.text().starts_with('/'), "{}", imp.host_row.text());
    assert_eq!(imp.host_row.title(), "Socket file");
    assert!(!imp.port_row.is_visible(), "a socket file takes no port");
    assert!(!imp.ssh_section.is_visible());
    assert!(imp.tls_section.is_visible(), "MySQL speaks TLS over its socket");
    assert_eq!(imp.tls_section.form_state().mode, TlsMode::Disable);
    assert!(imp.connect_button.is_sensitive());
    let form = harness.dialog.form();
    let valid = form.validate(caps_of("mysql")).expect("a socket connection");
    assert_eq!(valid.target.transport_class(), Some(TransportClass::LocalSocket));

    imp.socket_row.set_active(false);

    assert_eq!(imp.host_row.text(), "db.example.com");
    assert_eq!(imp.host_row.title(), "Host");
    assert!(imp.port_row.is_visible() && imp.tls_section.is_visible() && imp.ssh_section.is_visible());
    assert_eq!(
        imp.tls_section.form_state().mode,
        TlsMode::Require,
        "the network's TLS came back"
    );
}

#[gtk4::test]
fn a_path_typed_as_the_host_is_a_socket_folder() {
    let harness = dialog();
    fill_network(&harness.dialog);
    let imp = harness.dialog.imp();

    imp.host_row.set_text("/var/run/postgresql");

    assert!(imp.socket_row.is_active());
    assert_eq!(imp.host_row.title(), "Socket folder");
    assert!(imp.port_row.is_visible(), "the port names the socket in the folder");
    assert!(!imp.tls_section.is_visible(), "PostgreSQL takes no TLS on a socket");

    imp.host_row.set_text("db.example.com");
    assert_eq!(
        imp.tls_section.form_state().mode,
        TlsMode::Prefer,
        "a host typed over the socket kept the socket's TLS off"
    );
    select_mode(&harness.dialog, TlsMode::VerifyFull);
    imp.host_row.set_text("/var/run/postgresql");

    select(&harness.dialog, "mongodb");

    assert!(!imp.socket_row.is_visible());
    assert!(!imp.host_row.text().starts_with('/'), "MongoDB was left a socket path");
    assert_eq!(
        imp.tls_section.form_state().mode,
        TlsMode::VerifyFull,
        "MongoDB kept the socket's TLS off"
    );
}

#[gtk4::test]
fn a_socket_the_url_names_is_kept_and_no_user_is_the_desktop_user() {
    let harness = dialog();
    let imp = harness.dialog.imp();

    paste_url(
        &harness.dialog,
        "mysql://root@localhost/shop?socket=%2Fsrv%2Fmysql%2Fmy.sock",
    );
    crate::test_support::drain_main_context();

    assert_eq!(
        imp.host_row.text(),
        "/srv/mysql/my.sock",
        "a found default replaced the URL's socket"
    );
    assert_eq!(imp.username_row.text(), "root");
    assert!(imp.socket_row.is_active());

    paste_url(&harness.dialog, "postgresql:///shop");

    assert!(imp.host_row.text().starts_with('/'));
    let user = glib::user_name();
    assert_eq!(imp.username_row.text(), user.to_string_lossy().as_ref());
    assert!(imp.connect_button.is_sensitive());
}

#[test]
fn a_saved_form_keeps_what_the_form_does_not_show() {
    let mut saved = shop();
    saved.details.startup_sql = Some("SET search_path TO app".to_owned());
    saved.device.local_only = true;
    saved.unknown.insert(
        "project_id".to_owned(),
        serde_json::json!("CBCAF15E-97D4-4B75-8D5D-01D586CADC97"),
    );
    let form = ConnectForm::from_saved(&saved, caps_of("postgres"));
    let valid = form.validate(caps_of("postgres")).expect("valid");

    let edited = form.saved_connection(caps_of("postgres"), &valid, saved.id, Some(&saved));

    assert_eq!(
        (edited.details, edited.device, edited.unknown),
        (saved.details, saved.device, saved.unknown)
    );
}
