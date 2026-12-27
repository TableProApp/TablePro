use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use serde_json::Value;

use super::classic::{socket_host, split_port};
use super::{DEFAULT_HOST, DEFAULT_PORT, Endpoint, KERBEROS_ENGINE, LDAP_ENGINE, PIPE_ENGINE, locations};
use crate::apps::resolve_key_path;
use crate::apps::sqlite::Database;
use crate::{
    ForeignAppDirs, ForeignConnection, ForeignImportError, ForeignPlatform, ForeignSsh, ForeignSshAuth, ForeignSsl,
    ForeignSslMode,
};

// Every connection hangs from this folder, which Workbench names `/`.
const ROOT_FOLDER: i64 = 1;
const MAX_FOLDER_DEPTH: usize = 16;
// Far above what the connection editor writes, so a crafted row is not held in memory.
const MAX_JSON_BYTES: usize = 64 * 1024;

// One connection Workbench 26 saved. Its passwords stay in MySQL Shell's own store.
pub(super) struct ShellConnection {
    pub(super) id: i64,
    pub(super) settings: ForeignConnection,
    pub(super) endpoint: Endpoint,
    pub(super) group_path: Vec<String>,
}

#[derive(Default)]
pub(super) struct ShellStore {
    pub(super) connections: Vec<ShellConnection>,
    pub(super) skipped_rows: bool,
}

pub(super) fn read(path: &Path, dirs: &ForeignAppDirs) -> Result<ShellStore, ForeignImportError> {
    let unreadable = || ForeignImportError::parse("Could not read MySQL Workbench's connections");
    let database = Database::open_read_only(path).ok_or_else(unreadable)?;
    let _snapshot = database.snapshot().ok_or_else(unreadable)?;
    let folders = folders(&database).ok_or_else(unreadable)?;
    let sql = format!(
        "SELECT c.id, c.db_type, c.caption, \
         CASE WHEN length(CAST(c.options AS BLOB)) <= {MAX_JSON_BYTES} THEN c.options END, p.folder_path_id, \
         CASE WHEN length(CAST(c.settings AS BLOB)) <= {MAX_JSON_BYTES} THEN c.settings END \
         FROM db_connection c JOIN profile_has_db_connection p ON p.db_connection_id = c.id \
         ORDER BY p.profile_id, p.folder_path_id, p.\"index\", c.id"
    );
    let mut rows = database.prepare(&sql).ok_or_else(unreadable)?;
    let mut store = ShellStore::default();
    let mut seen = HashSet::new();
    while let Some(row) = rows.next_row() {
        let id = row.int64(0);
        // Two profiles can hold one connection.
        if !seen.insert(id) {
            continue;
        }
        let options = row
            .text(3)
            .and_then(|options| serde_json::from_str::<BTreeMap<String, Value>>(&options).ok());
        let Some(options) = options else {
            tracing::warn!("skipping a MySQL Workbench connection whose options could not be read");
            store.skipped_rows = true;
            continue;
        };
        let options = Options(options);
        let sign_in = row.text(5).and_then(|settings| unsupported_sign_in(&settings));
        store.connections.push(ShellConnection {
            id,
            endpoint: Endpoint::new(
                &options.filled("host").unwrap_or_default(),
                &options.filled("port").unwrap_or_default(),
                &options.filled("socket").unwrap_or_default(),
            ),
            settings: connection(
                row.text(1).unwrap_or_default(),
                row.text(2).unwrap_or_default().trim().to_owned(),
                &options,
                sign_in,
                dirs,
            ),
            group_path: folder_path(&folders, row.int64(4)),
        });
    }
    let nothing_read = store.connections.is_empty() && store.skipped_rows;
    if rows.finished() && !nothing_read {
        Ok(store)
    } else {
        Err(unreadable())
    }
}

struct Folder {
    parent: Option<i64>,
    caption: String,
}

fn folders(database: &Database) -> Option<HashMap<i64, Folder>> {
    let mut rows = database.prepare("SELECT id, parent_folder_id, caption FROM folder_path")?;
    let mut folders = HashMap::new();
    while let Some(row) = rows.next_row() {
        folders.insert(
            row.int64(0),
            Folder {
                parent: row.optional_int64(1),
                caption: row.text(2).unwrap_or_default(),
            },
        );
    }
    rows.finished().then_some(folders)
}

fn folder_path(folders: &HashMap<i64, Folder>, id: i64) -> Vec<String> {
    let mut path = Vec::new();
    let mut next = Some(id);
    // The depth also ends a loop of folders that name each other.
    while let Some(id) = next.filter(|id| *id != ROOT_FOLDER && path.len() < MAX_FOLDER_DEPTH) {
        let Some(folder) = folders.get(&id) else {
            break;
        };
        path.push(folder.caption.clone());
        next = folder.parent;
    }
    path.reverse();
    path
}

// MySQL Shell's connection options, as the connection editor saves them.
struct Options(BTreeMap<String, Value>);

impl Options {
    fn filled(&self, key: &str) -> Option<String> {
        let text = match self.0.get(key)? {
            Value::String(text) => text.trim().to_owned(),
            Value::Number(number) => number.to_string(),
            _ => return None,
        };
        Some(text).filter(|text| !text.is_empty())
    }
}

// The editor saves how a connection signs in beside its options, one entry per factor.
fn unsupported_sign_in(settings: &str) -> Option<String> {
    let settings: Value = serde_json::from_str(settings).ok()?;
    let factors = settings.get("authenticationHints")?.get("factors")?.as_array()?;
    factors.iter().filter_map(Value::as_str).find_map(|factor| {
        Some(match factor {
            // The server checks the user behind `auth_socket`, so the client has nothing to add.
            "password" | "caching_sha2_password" | "mysql_native_password" | "sha256_password" | "auth_socket" => {
                return None;
            }
            "authentication_ldap_sasl" | "authentication_ldap_simple" => LDAP_ENGINE.to_owned(),
            "authentication_kerberos" => KERBEROS_ENGINE.to_owned(),
            "authentication_oci" => "MySQL OCI".to_owned(),
            "authentication_openid_connect" => "MySQL OpenID Connect".to_owned(),
            "authentication_pam" => "MySQL PAM".to_owned(),
            "authentication_webauthn" => "MySQL WebAuthn".to_owned(),
            "authentication_windows" => "MySQL Windows sign-in".to_owned(),
            other => format!("MySQL {other}"),
        })
    })
}

fn connection(
    db_type: String,
    name: String,
    options: &Options,
    sign_in: Option<String>,
    dirs: &ForeignAppDirs,
) -> ForeignConnection {
    if db_type.eq_ignore_ascii_case("sqlite") {
        return ForeignConnection {
            name,
            host: String::new(),
            port: 0,
            database: options.filled("dbFile").unwrap_or_default(),
            username: String::new(),
            engine: "SQLite".to_owned(),
            ssh: None,
            ssl: None,
            color: None,
            additional_fields: BTreeMap::new(),
        };
    }
    let host = options.filled("host");
    let port = options.filled("port");
    // MySQL Shell takes a socket only with no host or `localhost`, and dials the default one when a port is missing too.
    let is_local = host
        .as_deref()
        .is_none_or(|host| host.eq_ignore_ascii_case(DEFAULT_HOST));
    let socket = options
        .filled("socket")
        .or_else(|| {
            let default =
                locations::default_socket(dirs.platform).filter(|_| port.is_none() && options.filled("ssh").is_none());
            default.map(str::to_owned)
        })
        .filter(|_| is_local);
    let engine = if !db_type.eq_ignore_ascii_case("mysql") {
        db_type
    } else if options.filled("bastion-id").is_some() || options.filled("mysql-db-system-id").is_some() {
        "MySQL OCI Bastion".to_owned()
    } else if options.filled("scheme").as_deref() == Some("mysqlx") {
        "MySQL X Protocol".to_owned()
    } else if let Some(sign_in) = sign_in {
        sign_in
    } else if socket.is_some() && dirs.platform == ForeignPlatform::Windows {
        PIPE_ENGINE.to_owned()
    } else {
        "MySQL".to_owned()
    };
    let mut additional_fields = BTreeMap::new();
    let ssh = options.filled("ssh").map(|address| {
        if let Some(file) = options.filled("ssh-config-file") {
            additional_fields.insert(crate::record::SSH_CONFIG_FILE.to_owned(), file);
        }
        ssh(&address, options.filled("ssh-identity-file"))
    });
    let ssl = ssl(options, &mut additional_fields);
    ForeignConnection {
        name,
        host: match (socket, host) {
            (Some(socket), _) => socket_host(&socket, dirs),
            (None, Some(host)) => host,
            (None, None) => DEFAULT_HOST.to_owned(),
        },
        port: port.and_then(|port| port.parse().ok()).unwrap_or(DEFAULT_PORT),
        database: options.filled("schema").unwrap_or_default(),
        username: options.filled("user").unwrap_or_default(),
        engine,
        ssh,
        ssl,
        color: None,
        additional_fields,
    }
}

// `user@host[:port]`, where the user may hold an `@` of its own.
fn ssh(address: &str, identity_file: Option<String>) -> ForeignSsh {
    let address = address.strip_prefix("ssh://").unwrap_or(address);
    let (username, address) = address.rsplit_once('@').unwrap_or(("", address));
    let (host, port) = split_port(address);
    ForeignSsh {
        host,
        port,
        username: username.to_owned(),
        auth: if identity_file.is_some() {
            ForeignSshAuth::PrivateKey
        } else {
            ForeignSshAuth::Password
        },
        private_key_path: resolve_key_path(identity_file.as_deref().unwrap_or_default()),
        jump_hosts: Vec::new(),
    }
}

fn ssl(options: &Options, fields: &mut BTreeMap<String, String>) -> Option<ForeignSsl> {
    let mode = match options.filled("ssl-mode").as_deref() {
        Some("DISABLED") => return None,
        // MySQL Shell prefers TLS when the connection names no mode.
        None | Some("PREFERRED") => ForeignSslMode::Preferred,
        Some("REQUIRED") => ForeignSslMode::Required,
        Some("VERIFY_CA") => ForeignSslMode::VerifyCa,
        Some("VERIFY_IDENTITY") => ForeignSslMode::VerifyIdentity,
        Some(_) => {
            fields.insert(crate::TLS_SETTINGS_UNREAD.to_owned(), "true".to_owned());
            ForeignSslMode::VerifyIdentity
        }
    };
    Some(ForeignSsl {
        mode,
        ca_certificate_path: options.filled("ssl-ca"),
        client_certificate_path: options.filled("ssl-cert"),
        client_key_path: options.filled("ssl-key"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loop_of_folders_ends() {
        let folders = HashMap::from([
            (
                2,
                Folder {
                    parent: Some(3),
                    caption: "a".to_owned(),
                },
            ),
            (
                3,
                Folder {
                    parent: Some(2),
                    caption: "b".to_owned(),
                },
            ),
        ]);
        assert_eq!(folder_path(&folders, 2).len(), MAX_FOLDER_DEPTH);
        assert!(folder_path(&folders, ROOT_FOLDER).is_empty());
        assert!(folder_path(&folders, 9).is_empty());
    }

    #[test]
    fn an_ssh_address_splits_into_user_host_and_port() {
        let read = |address: &str| {
            let ssh = ssh(address, None);
            (ssh.username, ssh.host, ssh.port)
        };
        let parts = |user: &str, host: &str, port| (user.to_owned(), host.to_owned(), port);
        assert_eq!(read("ops@bastion:2222"), parts("ops", "bastion", Some(2222)));
        assert_eq!(read("a@b@bastion"), parts("a@b", "bastion", None));
        assert_eq!(read("ops@[::1]:22"), parts("ops", "::1", Some(22)));
        assert_eq!(read("ops@fe80::1"), parts("ops", "fe80::1", None));
    }
}
