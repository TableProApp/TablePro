#![expect(
    clippy::expect_used,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]

use std::collections::HashMap;
use std::ffi::CString;
use std::fs;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::{Arc, Mutex};

use secrecy::{ExposeSecret, SecretString};
use tablepro_foreign_import::{
    CollectedConnection, CollectedImport, DataProtection, ForeignApp, ForeignAppDirs, ForeignConnection, ForeignHost,
    ForeignImportError, ForeignImporter, ForeignKeychain, ForeignPlatform, ForeignSshAuth, ForeignSslMode,
    ImportRequest, Inventory, KeychainRead, PasswordOffer, PasswordOutcome, PlainHost, TLS_SETTINGS_UNREAD,
};
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

const CONNECTIONS: &str = include_str!("fixtures/mysql_workbench/connections.xml");
const SHELL_STORE: &str = include_str!("fixtures/mysql_workbench/shell.sql");

const CONNECTIONS_ONLY: ImportRequest = ImportRequest {
    include_passwords: false,
    include_saved_queries: false,
    saved_query_byte_limit: 900_000,
};
const WITH_PASSWORDS: ImportRequest = ImportRequest {
    include_passwords: true,
    ..CONNECTIONS_ONLY
};

struct Home {
    dir: TempDir,
    dirs: ForeignAppDirs,
    importer: ForeignImporter,
}

impl Home {
    fn new(platform: ForeignPlatform, host: Arc<dyn ForeignHost>) -> Self {
        let dir = tempfile::tempdir().expect("a home");
        let dirs = ForeignAppDirs::conventional(platform, dir.path());
        Self {
            importer: ForeignImporter::new(ForeignApp::MySqlWorkbench, dirs.clone(), host),
            dirs,
            dir,
        }
    }

    fn linux() -> Self {
        Self::new(ForeignPlatform::Linux, Arc::new(PlainHost))
    }

    fn classic_folder(&self) -> PathBuf {
        match self.dirs.platform {
            ForeignPlatform::Linux => self.dirs.home.join(".mysql").join("workbench"),
            ForeignPlatform::MacOs | ForeignPlatform::Windows => self.dirs.config.join("MySQL").join("Workbench"),
        }
    }

    fn with_classic(self, contents: &str) -> Self {
        fs::create_dir_all(self.classic_folder()).expect("a folder");
        fs::write(self.classic_folder().join("connections.xml"), contents).expect("a file");
        self
    }

    fn with_shell(self, sql: &str) -> Self {
        let folder = self
            .dirs
            .config
            .join("MySQL Workbench")
            .join("mysqlsh")
            .join("plugin_data")
            .join("gui_plugin");
        fs::create_dir_all(&folder).expect("a folder");
        execute(&folder.join("mysqlsh_gui_backend.sqlite3"), sql);
        self
    }

    fn collect(&self, request: &ImportRequest) -> CollectedImport {
        self.try_collect(request).expect("an import")
    }

    fn try_collect(&self, request: &ImportRequest) -> Result<CollectedImport, ForeignImportError> {
        self.importer.collect_blocking(request, &CancellationToken::new())
    }
}

fn execute(path: &Path, sql: &str) {
    let path = CString::new(path.to_str().expect("a UTF-8 path")).expect("a path");
    let sql = CString::new(sql).expect("SQL");
    let flags = libsqlite3_sys::SQLITE_OPEN_READWRITE | libsqlite3_sys::SQLITE_OPEN_CREATE;
    let mut db = ptr::null_mut();
    // SAFETY: both strings are NUL-terminated and outlive the calls, the handle is closed once, and the exec
    // passes no callback.
    let codes = unsafe {
        let opened = libsqlite3_sys::sqlite3_open_v2(path.as_ptr(), &mut db, flags, ptr::null());
        let executed = libsqlite3_sys::sqlite3_exec(db, sql.as_ptr(), None, ptr::null_mut(), ptr::null_mut());
        libsqlite3_sys::sqlite3_close(db);
        (opened, executed)
    };
    assert_eq!(codes, (libsqlite3_sys::SQLITE_OK, libsqlite3_sys::SQLITE_OK));
}

fn named<'a>(collected: &'a CollectedImport, name: &str) -> &'a CollectedConnection {
    collected
        .connections
        .iter()
        .find(|connection| connection.settings.name == name)
        .expect("the connection")
}

fn settings<'a>(collected: &'a CollectedImport, name: &str) -> &'a ForeignConnection {
    &named(collected, name).settings
}

fn names(collected: &CollectedImport) -> Vec<&str> {
    collected
        .connections
        .iter()
        .map(|connection| connection.settings.name.as_str())
        .collect()
}

fn ssl_mode(settings: &ForeignConnection) -> Option<ForeignSslMode> {
    settings.ssl.as_ref().map(|ssl| ssl.mode)
}

// The passwords read for a connection: the database's, the tunnel's and the key's.
fn passwords<'a>(collected: &'a CollectedImport, name: &str) -> [Option<&'a str>; 3] {
    let credentials = named(collected, name).credentials.as_ref();
    let shown = |secret: Option<&'a SecretString>| secret.map(ExposeSecret::expose_secret);
    [
        shown(credentials.and_then(|credentials| credentials.password.as_ref())),
        shown(credentials.and_then(|credentials| credentials.ssh_password.as_ref())),
        shown(credentials.and_then(|credentials| credentials.key_passphrase.as_ref())),
    ]
}

#[test]
fn a_tcp_connection_keeps_its_server_group_and_certificates() {
    let collected = Home::linux().with_classic(CONNECTIONS).collect(&CONNECTIONS_ONLY);

    let orders = named(&collected, "Orders");
    assert_eq!(orders.group_path, ["Shop"]);
    assert!(orders.credentials.is_none());
    let settings = &orders.settings;
    assert_eq!(
        (
            settings.host.as_str(),
            settings.port,
            settings.database.as_str(),
            settings.username.as_str()
        ),
        ("db.example.com", 3307, "orders", "app")
    );
    assert_eq!(settings.engine, "MySQL");
    let ssl = settings.ssl.as_ref().expect("TLS");
    assert_eq!(ssl.mode, ForeignSslMode::VerifyIdentity);
    assert_eq!(ssl.ca_certificate_path.as_deref(), Some("/certs/ca.pem"));
    assert_eq!(ssl.client_certificate_path.as_deref(), Some("/certs/client.pem"));
    assert_eq!(ssl.client_key_path.as_deref(), Some("/certs/client.key"));
    assert_eq!(collected.passwords, PasswordOutcome::NotRequested);
}

#[test]
fn a_server_that_reported_a_mariadb_version_imports_as_mariadb() {
    let collected = Home::linux().with_classic(CONNECTIONS).collect(&CONNECTIONS_ONLY);

    let warehouse = settings(&collected, "Warehouse");
    assert_eq!((warehouse.engine.as_str(), warehouse.port), ("MariaDB", 3306));
    assert_eq!(ssl_mode(warehouse), Some(ForeignSslMode::Preferred));
}

#[test]
fn a_socket_becomes_the_host_and_a_windows_pipe_is_named_as_unsupported() {
    let linux = Home::linux().with_classic(CONNECTIONS).collect(&CONNECTIONS_ONLY);
    let socket = settings(&linux, "Local socket");
    assert_eq!(
        (socket.engine.as_str(), socket.host.as_str()),
        ("MySQL", "/run/mysqld/mysqld.sock")
    );
    assert_eq!(socket.ssl, None);

    let windows = Home::new(ForeignPlatform::Windows, Arc::new(PlainHost))
        .with_classic(CONNECTIONS)
        .collect(&CONNECTIONS_ONLY);
    assert_eq!(settings(&windows, "Local socket").engine, "MySQL named pipe");
}

#[test]
fn a_socket_with_no_path_is_the_default_one_in_either_version() {
    let host = |home: Home| {
        settings(&home.collect(&CONNECTIONS_ONLY), "Default socket")
            .host
            .clone()
    };
    let classic = host(Home::linux().with_classic(CONNECTIONS));
    assert!(classic.starts_with('/'), "{classic}");
    assert_eq!(host(Home::linux().with_shell(SHELL_STORE)), classic);
}

#[test]
fn a_windows_pipe_both_versions_have_is_listed_once_as_unsupported() {
    let collected = Home::new(ForeignPlatform::Windows, Arc::new(PlainHost))
        .with_classic(CONNECTIONS)
        .with_shell(SHELL_STORE)
        .collect(&CONNECTIONS_ONLY);
    for name in ["Default socket", "Local socket"] {
        assert_eq!(names(&collected).iter().filter(|other| **other == name).count(), 1);
        assert_eq!(settings(&collected, name).engine, "MySQL named pipe");
    }
}

#[test]
fn a_tunnel_signs_in_with_its_key_file_or_else_a_password() {
    let collected = Home::linux().with_classic(CONNECTIONS).collect(&CONNECTIONS_ONLY);

    let by_key = settings(&collected, "Tunnel by key").ssh.as_ref().expect("a tunnel");
    assert_eq!(
        (by_key.host.as_str(), by_key.port, by_key.username.as_str()),
        ("bastion.example.com", Some(2222), "jump")
    );
    assert_eq!(by_key.auth, ForeignSshAuth::PrivateKey);
    assert_eq!(by_key.private_key_path, "~/.ssh/id_ed25519");

    let by_password = settings(&collected, "Tunnel by password")
        .ssh
        .as_ref()
        .expect("a tunnel");
    assert_eq!(
        (by_password.host.as_str(), by_password.port),
        ("edge.example.com", None)
    );
    assert_eq!(by_password.auth, ForeignSshAuth::Password);
    assert_eq!(by_password.private_key_path, "");
}

#[test]
fn sign_ins_no_driver_has_and_an_unknown_tls_mode_are_named() {
    let collected = Home::linux().with_classic(CONNECTIONS).collect(&CONNECTIONS_ONLY);

    assert_eq!(settings(&collected, "Directory sign-in").engine, "MySQL LDAP");
    let kerberos = settings(&collected, "Kerberos sign-in");
    assert_eq!(kerberos.engine, "MySQL Kerberos");
    assert!(kerberos.additional_fields.is_empty());
    let newer = settings(&collected, "Newer TLS mode");
    assert_eq!(ssl_mode(newer), Some(ForeignSslMode::VerifyIdentity));
    assert!(newer.additional_fields.contains_key(TLS_SETTINGS_UNREAD));
}

#[test]
fn a_tls_mode_only_one_of_the_two_copies_cannot_name_stays_marked() {
    let newer_shell = SHELL_STORE.replace("REQUIRED", "REQUIRE_PQ");
    assert_ne!(newer_shell, SHELL_STORE);
    let collected = Home::linux()
        .with_classic(CONNECTIONS)
        .with_shell(&newer_shell)
        .collect(&CONNECTIONS_ONLY);

    let warehouse = settings(&collected, "Warehouse");
    assert_eq!(warehouse.engine, "MariaDB");
    assert_eq!(ssl_mode(warehouse), Some(ForeignSslMode::VerifyIdentity));
    assert!(warehouse.additional_fields.contains_key(TLS_SETTINGS_UNREAD));
}

#[test]
fn a_sign_in_workbench_26_saved_is_named_and_a_password_is_not() {
    let collected = Home::linux().with_shell(SHELL_STORE).collect(&CONNECTIONS_ONLY);

    assert_eq!(settings(&collected, "LDAP in 26").engine, "MySQL LDAP");
    assert_eq!(settings(&collected, "Kerberos in 26").engine, "MySQL Kerberos");
    assert_eq!(settings(&collected, "Staging").engine, "MySQL");
}

#[test]
fn a_sign_in_changed_in_workbench_26_is_listed_beside_the_older_copy() {
    let changed = SHELL_STORE.replacen(
        "'{}'",
        "'{\"authenticationHints\":{\"factors\":[\"authentication_ldap_sasl\"]}}'",
        1,
    );
    let collected = Home::linux()
        .with_classic(CONNECTIONS)
        .with_shell(&changed)
        .collect(&CONNECTIONS_ONLY);
    let engines: Vec<&str> = collected
        .connections
        .iter()
        .filter(|connection| connection.settings.name == "Orders")
        .map(|connection| connection.settings.engine.as_str())
        .collect();
    assert_eq!(engines, ["MySQL", "MySQL LDAP"]);
}

#[test]
fn a_driver_workbench_uses_for_another_engine_keeps_its_own_name() {
    let xml = CONNECTIONS.replacen(
        "com.mysql.rdbms.mysql.driver.native<",
        "com.mysql.rdbms.postgresql.driver.native<",
        1,
    );
    let collected = Home::linux().with_classic(&xml).collect(&CONNECTIONS_ONLY);
    assert_eq!(
        settings(&collected, "Orders").engine,
        "com.mysql.rdbms.postgresql.driver.native"
    );
}

#[test]
fn a_document_type_or_a_foreign_document_is_refused() {
    let entity = CONNECTIONS
        .replacen(
            "<data ",
            "<!DOCTYPE data [<!ENTITY e SYSTEM \"file:///etc/passwd\">]><data ",
            1,
        )
        .replacen("db.example.com", "&e;", 1);
    let home = Home::linux().with_classic(&entity);
    assert!(matches!(
        home.try_collect(&CONNECTIONS_ONLY),
        Err(ForeignImportError::Parse { .. })
    ));
    assert!(home.importer.inventory_blocking().is_err());

    assert!(matches!(
        Home::linux()
            .with_classic("<data grt_format=\"2.0\"/>")
            .try_collect(&CONNECTIONS_ONLY),
        Err(ForeignImportError::UnsupportedFormat { .. })
    ));
}

#[test]
fn a_file_nested_past_the_stack_is_refused() {
    let depth = 200_000;
    let nested = format!("<data>{}{}</data>", "<value>".repeat(depth), "</value>".repeat(depth));
    let home = Home::linux().with_classic(&nested);
    assert!(matches!(
        home.try_collect(&CONNECTIONS_ONLY),
        Err(ForeignImportError::Parse { .. })
    ));
}

#[test]
fn no_file_is_not_found_and_counts_as_empty() {
    let home = Home::linux();
    assert!(!home.importer.is_available_blocking());
    assert_eq!(home.importer.inventory_blocking().ok(), Some(Inventory::default()));
    assert!(matches!(
        home.try_collect(&CONNECTIONS_ONLY),
        Err(ForeignImportError::FileNotFound {
            app: ForeignApp::MySqlWorkbench
        })
    ));
    assert!(home.dir.path().exists());
}

#[test]
fn a_connection_only_workbench_26_has_imports_with_its_folder_and_no_password() {
    let collected = Home::linux().with_shell(SHELL_STORE).collect(&WITH_PASSWORDS);

    assert_eq!(collected.passwords, PasswordOutcome::LeftInKeychain);
    assert!(
        collected
            .connections
            .iter()
            .all(|connection| connection.credentials.is_none())
    );
    assert_eq!(
        names(&collected),
        [
            "Local",
            "X",
            "HeatWave",
            "Notes",
            "LDAP in 26",
            "Kerberos in 26",
            "Warehouse",
            "Default socket",
            "Local socket",
            "Moved to TCP",
            "Orders",
            "Staging",
            "Staging tunnel",
            "Main",
            "Main",
            "Main"
        ]
    );
    assert_eq!(
        named(&collected, "Orders").group_path,
        ["Imported from MySQL Workbench", "Shop"]
    );
    let staging = named(&collected, "Staging");
    assert_eq!(staging.group_path, ["Staging"]);
    assert_eq!(staging.settings.database, "shop");
    assert_eq!(ssl_mode(&staging.settings), Some(ForeignSslMode::VerifyCa));

    let tunnel = settings(&collected, "Staging tunnel");
    let ssh = tunnel.ssh.as_ref().expect("a tunnel");
    assert_eq!((ssh.host.as_str(), ssh.port), ("bastion.example.com", Some(2222)));
    assert_eq!(
        (ssh.auth, ssh.private_key_path.as_str()),
        (ForeignSshAuth::PrivateKey, "/keys/id")
    );
    assert_eq!(ssl_mode(tunnel), Some(ForeignSslMode::Preferred));
    assert!(tunnel.additional_fields.contains_key("sshConfigFile"));

    assert_eq!(settings(&collected, "Local").host, "/tmp/mysql.sock");
    assert_eq!(settings(&collected, "X").engine, "MySQL X Protocol");
    assert_eq!(settings(&collected, "HeatWave").engine, "MySQL OCI Bastion");
    let notes = settings(&collected, "Notes");
    assert_eq!(
        (notes.engine.as_str(), notes.database.as_str()),
        ("SQLite", "/data/notes.sqlite3")
    );
}

#[test]
fn a_connection_both_versions_have_imports_once_with_the_stricter_tls() {
    let home = Home::linux().with_classic(CONNECTIONS).with_shell(SHELL_STORE);
    let collected = home.collect(&CONNECTIONS_ONLY);

    for name in ["Orders", "Warehouse", "Default socket", "Local socket"] {
        assert_eq!(
            names(&collected).iter().filter(|other| **other == name).count(),
            1,
            "{name}"
        );
    }
    assert_eq!(named(&collected, "Orders").group_path, ["Shop"]);
    assert_eq!(settings(&collected, "Orders").database, "orders_2026");
    let warehouse = settings(&collected, "Warehouse");
    assert_eq!(warehouse.engine, "MariaDB");
    assert_eq!(ssl_mode(warehouse), Some(ForeignSslMode::Required));
    assert_eq!(collected.connections.len(), 23);
    let inventory = home.importer.inventory_blocking().expect("a count");
    assert_eq!(inventory.connections, 23);
}

// The folder and schema of each connection with this name, in the order they are listed.
fn places<'a>(collected: &'a CollectedImport, name: &str) -> Vec<(String, &'a str)> {
    collected
        .connections
        .iter()
        .filter(|connection| connection.settings.name == name)
        .map(|connection| (connection.group_path.join("/"), connection.settings.database.as_str()))
        .collect()
}

fn both(shell: &str) -> CollectedImport {
    Home::linux()
        .with_classic(CONNECTIONS)
        .with_shell(shell)
        .collect(&CONNECTIONS_ONLY)
}

#[test]
fn connections_that_differ_only_by_folder_or_schema_keep_their_own() {
    let collected = both(SHELL_STORE);
    assert_eq!(
        places(&collected, "Main"),
        [
            ("Alpha".to_owned(), "alpha"),
            ("Beta".to_owned(), "beta"),
            ("Staging".to_owned(), "gamma")
        ]
    );
}

#[test]
fn a_schema_changed_in_workbench_26_reaches_the_original_in_its_folder() {
    let collected = both(&SHELL_STORE.replacen("\"alpha\"", "\"alpha_2026\"", 1));
    assert_eq!(
        places(&collected, "Main"),
        [
            ("Alpha".to_owned(), "alpha_2026"),
            ("Beta".to_owned(), "beta"),
            ("Staging".to_owned(), "gamma")
        ]
    );
}

#[test]
fn copies_that_fit_more_than_one_original_are_listed_beside_them() {
    let swapped = SHELL_STORE
        .replacen("\"alpha\"", "\"swap\"", 1)
        .replacen("\"beta\"", "\"alpha\"", 1)
        .replacen("\"swap\"", "\"beta\"", 1);
    let collected = both(&swapped);
    let imported = |group: &str| format!("Imported from MySQL Workbench/{group}");
    assert_eq!(
        places(&collected, "Main"),
        [
            ("Alpha".to_owned(), "alpha"),
            ("Beta".to_owned(), "beta"),
            ("Staging".to_owned(), "gamma"),
            (imported("Alpha"), "beta"),
            (imported("Beta"), "alpha")
        ]
    );
}

#[test]
fn a_socket_or_pipe_changed_to_tcp_in_workbench_26_is_listed_beside_the_older_copy() {
    for platform in [ForeignPlatform::Linux, ForeignPlatform::Windows] {
        let collected = Home::new(platform, Arc::new(PlainHost))
            .with_classic(CONNECTIONS)
            .with_shell(SHELL_STORE)
            .collect(&CONNECTIONS_ONLY);
        let changed = collected
            .connections
            .iter()
            .rfind(|connection| connection.settings.name == "Moved to TCP")
            .expect("the 26 copy");
        assert_eq!(places(&collected, "Moved to TCP").len(), 2, "{platform:?}");
        assert_eq!(
            (
                changed.settings.engine.as_str(),
                changed.settings.host.as_str(),
                changed.settings.port
            ),
            ("MySQL", "localhost", 3306)
        );
    }
}

#[test]
fn a_connection_workbench_26_cannot_hand_over_is_reported() {
    assert!(both(SHELL_STORE).connections_missing);
    assert!(!both(&SHELL_STORE.replacen("'not json'", "'{}'", 1)).connections_missing);

    let only_broken = SHELL_STORE.replacen("INSERT INTO profile_has_db_connection VALUES", "INSERT INTO profile_has_db_connection SELECT * FROM (SELECT 1, 9, 1, 5);\nCREATE TABLE unused (a, b, c, d);\nINSERT INTO unused VALUES", 1);
    assert!(matches!(
        Home::linux().with_shell(&only_broken).try_collect(&CONNECTIONS_ONLY),
        Err(ForeignImportError::Parse { .. })
    ));
}

#[test]
fn a_store_that_cannot_be_read_does_not_hide_the_other_and_is_reported() {
    let damaged = "CREATE TABLE other (x);";
    for (home, count) in [
        (Home::linux().with_classic("<data").with_shell(SHELL_STORE), 16),
        (Home::linux().with_classic(CONNECTIONS).with_shell(damaged), 13),
    ] {
        let collected = home.collect(&CONNECTIONS_ONLY);
        assert_eq!(collected.connections.len(), count);
        assert!(collected.connections_missing);
    }

    let home = Home::linux().with_shell("CREATE TABLE other (x);");
    assert!(matches!(
        home.importer.inventory_blocking(),
        Err(ForeignImportError::Parse { .. })
    ));
}

#[derive(Default)]
struct Keychain {
    items: HashMap<(&'static str, &'static str), &'static str>,
    refuses_after: Option<usize>,
    asked: Mutex<Vec<String>>,
}

impl ForeignKeychain for Keychain {
    fn read_password(&self, service: &str, account: Option<&str>) -> KeychainRead {
        let mut asked = self.asked.lock().expect("a lock");
        asked.push(service.to_owned());
        if self.refuses_after.is_some_and(|limit| asked.len() > limit) {
            return KeychainRead::Denied;
        }
        self.items
            .iter()
            .find(|((item, owner), _)| *item == service && Some(*owner) == account)
            .map_or(KeychainRead::NotFound, |(_, password)| {
                KeychainRead::Found(SecretString::from((*password).to_owned()))
            })
    }
}

const SEAL: &[u8] = b"sealed for this user:";

struct Sealed;

impl DataProtection for Sealed {
    fn unprotect(&self, blob: &[u8], entropy: &[u8]) -> Option<Vec<u8>> {
        entropy
            .is_empty()
            .then(|| blob.strip_prefix(SEAL).map(<[u8]>::to_vec))?
    }
}

#[derive(Default)]
struct Host {
    keychain: Option<Arc<Keychain>>,
    protects: bool,
}

impl ForeignHost for Host {
    fn keychain(&self) -> Option<Arc<dyn ForeignKeychain>> {
        self.keychain
            .clone()
            .map(|keychain| keychain as Arc<dyn ForeignKeychain>)
    }

    fn data_protection(&self) -> Option<Arc<dyn DataProtection>> {
        self.protects.then(|| Arc::new(Sealed) as Arc<dyn DataProtection>)
    }
}

fn mac(keychain: Keychain) -> (Home, Arc<Keychain>) {
    let keychain = Arc::new(keychain);
    let host = Host {
        keychain: Some(Arc::clone(&keychain)),
        ..Host::default()
    };
    (
        Home::new(ForeignPlatform::MacOs, Arc::new(host)).with_classic(CONNECTIONS),
        keychain,
    )
}

#[test]
fn macos_reads_the_items_workbench_files_under_the_server_and_the_tunnel() {
    let (home, _) = mac(Keychain {
        items: HashMap::from([
            (("Mysql@db.example.com:3307", "app"), "orders-password"),
            (("ssh@edge.example.com:22", "ops"), "edge-password"),
            (("Mysql@new.example.com:3306", "app"), "found-by-template"),
        ]),
        ..Keychain::default()
    });
    let collected = home.collect(&WITH_PASSWORDS);

    assert_eq!(collected.passwords, PasswordOutcome::Read);
    assert_eq!(passwords(&collected, "Orders"), [Some("orders-password"), None, None]);
    assert_eq!(
        passwords(&collected, "Tunnel by password"),
        [None, Some("edge-password"), None]
    );
    assert_eq!(
        passwords(&collected, "Newer TLS mode"),
        [Some("found-by-template"), None, None]
    );
    assert_eq!(passwords(&collected, "Borrowed identifier"), [None, None, None]);
}

#[test]
fn a_refused_keychain_prompt_stops_the_rest() {
    let (home, keychain) = mac(Keychain {
        refuses_after: Some(1),
        ..Keychain::default()
    });
    let collected = home.collect(&WITH_PASSWORDS);

    assert_eq!(collected.passwords, PasswordOutcome::Stopped);
    assert_eq!(collected.connections.len(), 13);
    assert_eq!(keychain.asked.lock().expect("a lock").len(), 2);
}

#[test]
fn windows_opens_the_file_sealed_to_the_user() {
    let home = Home::new(
        ForeignPlatform::Windows,
        Arc::new(Host {
            protects: true,
            ..Host::default()
        }),
    )
    .with_classic(CONNECTIONS);
    let key = home.dir.path().join(".ssh/id_ed25519");
    let plain = format!(
        "Mysql@db.example.com:3307\u{2}app\u{3}orders\u{3}password\nssh_keyfile@{}\u{2}jump\u{3}key-passphrase\n\
         ssh@edge.example.com:22\u{2}ops\u{3}edge-password\nno separators\n\0",
        key.display()
    );
    let file = home.classic_folder().join("workbench_user_data.dat");

    assert_eq!(home.collect(&WITH_PASSWORDS).passwords, PasswordOutcome::Read);

    fs::write(&file, [SEAL, plain.as_bytes()].concat()).expect("a file");
    let collected = home.collect(&WITH_PASSWORDS);
    assert_eq!(collected.passwords, PasswordOutcome::Read);
    assert_eq!(
        passwords(&collected, "Orders"),
        [Some("orders\u{3}password"), None, None]
    );
    assert_eq!(
        passwords(&collected, "Tunnel by key"),
        [None, None, Some("key-passphrase")]
    );
    assert_eq!(
        passwords(&collected, "Tunnel by password"),
        [None, Some("edge-password"), None]
    );
    assert!(
        home.collect(&CONNECTIONS_ONLY)
            .connections
            .iter()
            .all(|c| c.credentials.is_none())
    );

    fs::write(&file, "sealed for another user").expect("a file");
    let collected = home.collect(&WITH_PASSWORDS);
    assert_eq!(collected.passwords, PasswordOutcome::Stopped);
    assert_eq!(passwords(&collected, "Orders"), [None, None, None]);
}

#[test]
fn a_connection_whose_password_stays_in_mysql_shell_is_said_to_be_left() {
    let home = Home::new(
        ForeignPlatform::Windows,
        Arc::new(Host {
            protects: true,
            ..Host::default()
        }),
    )
    .with_classic(CONNECTIONS)
    .with_shell(SHELL_STORE);
    assert_eq!(home.collect(&WITH_PASSWORDS).passwords, PasswordOutcome::Stopped);
}

#[test]
fn only_a_host_that_opens_the_password_file_offers_passwords() {
    let windows = Host {
        protects: true,
        ..Host::default()
    };
    assert_eq!(
        ForeignApp::MySqlWorkbench.password_offer(&windows),
        PasswordOffer::DecryptedWhileReading
    );
    assert_eq!(
        ForeignApp::MySqlWorkbench.password_offer(&PlainHost),
        PasswordOffer::SystemStore
    );
    let left = Home::linux().with_classic(CONNECTIONS).collect(&WITH_PASSWORDS);
    assert_eq!(left.passwords, PasswordOutcome::LeftInKeychain);
}
