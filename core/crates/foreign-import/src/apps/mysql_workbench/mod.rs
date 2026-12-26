mod classic;
mod locations;
mod passwords;
mod shell_store;

use std::path::PathBuf;

use tokio_util::sync::CancellationToken;

use self::classic::ClassicConnection;
use self::passwords::PasswordStore;
use self::shell_store::ShellConnection;
use crate::app::{AppReader, check_cancel};
use crate::collect::assemble;
use crate::{
    CollectedImport, ForeignApp, ForeignAppDirs, ForeignConnection, ForeignConnectionRecord, ForeignHost,
    ForeignImportError, ImportRequest, Inventory, PasswordOutcome,
};

const APP: ForeignApp = ForeignApp::MySqlWorkbench;
const CONNECTIONS_FILE: &str = "connections.xml";
const DEFAULT_HOST: &str = "localhost";
const DEFAULT_PORT: u16 = 3306;
// No driver here dials a named pipe, so the review says so.
const PIPE_ENGINE: &str = "MySQL named pipe";
// Sign-ins TablePro has no way to make, named so the review says which one keeps the connection out.
const LDAP_ENGINE: &str = "MySQL LDAP";
const KERBEROS_ENGINE: &str = "MySQL Kerberos";

// Workbench 8.0 and 26 keep separate stores, and 26 copies the 8.0 connections into its own on first start.
pub(crate) struct MySqlWorkbench {
    dirs: ForeignAppDirs,
    classic_file: PathBuf,
    shell_database: PathBuf,
    passwords: Option<PasswordStore>,
}

struct Saved {
    classic: Vec<ClassicConnection>,
    shell: Vec<ShellConnection>,
    store_unread: bool,
}

// Where a connection points as its store wrote it, which 26 copies from 8.0 unchanged: a socket with no path arrives
// there as a server with no name.
#[derive(Debug, PartialEq, Eq)]
struct Endpoint {
    host: String,
    port: String,
    socket: String,
}

impl Endpoint {
    fn new(host: &str, port: &str, socket: &str) -> Self {
        Self {
            host: host.trim().to_lowercase(),
            port: port.trim().to_owned(),
            socket: socket.trim().to_owned(),
        }
    }
}

impl MySqlWorkbench {
    pub(crate) fn locate(dirs: &ForeignAppDirs, host: &dyn ForeignHost) -> Self {
        let folder = locations::classic_folder(dirs);
        Self {
            dirs: dirs.clone(),
            classic_file: folder.join(CONNECTIONS_FILE),
            shell_database: locations::shell_database(dirs),
            passwords: PasswordStore::of(host, &folder),
        }
    }

    fn read_classic(&self) -> Result<Vec<ClassicConnection>, ForeignImportError> {
        if !self.classic_file.exists() {
            return Ok(Vec::new());
        }
        let text =
            crate::files::read_capped_string(&self.classic_file).map_err(|source| ForeignImportError::Unreadable {
                path: self.classic_file.clone(),
                source,
            })?;
        let document = crate::apps::xml::parse(&text)?;
        Ok(classic::connection_elements(&document)?
            .into_iter()
            .map(|element| classic::connection(element, &self.dirs))
            .collect())
    }

    fn read_shell(&self) -> Result<Vec<ShellConnection>, ForeignImportError> {
        if self.shell_database.exists() {
            shell_store::read(&self.shell_database, &self.dirs)
        } else {
            Ok(Vec::new())
        }
    }

    // One store that cannot be read is an error only when the other brings nothing.
    fn read(&self) -> Result<Saved, ForeignImportError> {
        let (mut classic, mut shell, store_unread) = match (self.read_classic(), self.read_shell()) {
            (Ok(classic), Ok(shell)) => (classic, shell, false),
            (Ok(classic), Err(error)) if !classic.is_empty() => {
                tracing::warn!(
                    code = error.code(),
                    "MySQL Workbench 26's connections could not be read"
                );
                (classic, Vec::new(), true)
            }
            (Err(error), Ok(shell)) if !shell.is_empty() => {
                tracing::warn!(
                    code = error.code(),
                    "MySQL Workbench 8.0's connections could not be read"
                );
                (Vec::new(), shell, true)
            }
            (Err(error), _) | (_, Err(error)) => return Err(error),
        };
        // The 8.0 copy is kept, since only it has readable passwords, with 26's schema and the stricter TLS of the two.
        shell.retain(|copy| {
            let original = classic.iter_mut().find(|original| same_connection(original, copy));
            let Some(original) = original else {
                return true;
            };
            original.settings.database.clone_from(&copy.settings.database);
            let mode = |settings: &ForeignConnection| settings.ssl.as_ref().map(|ssl| ssl.mode);
            if mode(&copy.settings) > mode(&original.settings) {
                original.settings.ssl.clone_from(&copy.settings.ssl);
            }
            false
        });
        Ok(Saved {
            classic,
            shell,
            store_unread,
        })
    }
}

fn same_connection(classic: &ClassicConnection, shell: &ShellConnection) -> bool {
    let (left, right) = (&classic.settings, &shell.settings);
    let tunnel = |settings: &ForeignConnection| {
        settings
            .ssh
            .as_ref()
            .map(|ssh| (ssh.host.to_lowercase(), ssh.port.unwrap_or(22), ssh.username.clone()))
    };
    // 26 has one driver for all three, so a different name is a way in that 8.0's copy lacks.
    let plain = |engine: &str| matches!(engine, "MySQL" | "MariaDB" | PIPE_ENGINE);
    let same_way_in = left.engine == right.engine || (plain(&left.engine) && plain(&right.engine));
    let same_server = left.host.eq_ignore_ascii_case(&right.host) && left.port == right.port;
    left.name == right.name
        && (same_server || classic.endpoint == shell.endpoint)
        && same_way_in
        && left.username == right.username
        && tunnel(left) == tunnel(right)
}

impl AppReader for MySqlWorkbench {
    fn has_data(&self) -> bool {
        self.classic_file.exists() || self.shell_database.exists()
    }

    fn inventory(&self) -> Result<Inventory, ForeignImportError> {
        let saved = self.read()?;
        Ok(Inventory {
            connections: saved.classic.len() + saved.shell.len(),
            saved_queries: 0,
        })
    }

    fn collect(
        &self,
        request: &ImportRequest,
        cancel: &CancellationToken,
    ) -> Result<CollectedImport, ForeignImportError> {
        if !self.has_data() {
            return Err(ForeignImportError::FileNotFound { app: APP });
        }
        let saved = self.read()?;
        let (has_classic, has_shell) = (!saved.classic.is_empty(), !saved.shell.is_empty());
        let mut passwords = self
            .passwords
            .as_ref()
            .filter(|_| request.include_passwords && has_classic)
            .map(PasswordStore::open);

        let mut records = Vec::with_capacity(saved.classic.len() + saved.shell.len());
        for connection in saved.classic {
            check_cancel(cancel)?;
            records.push(ForeignConnectionRecord {
                credentials: passwords
                    .as_mut()
                    .and_then(|passwords| passwords.credentials(&connection)),
                source_id: connection.id,
                settings: connection.settings,
                group_path: connection.group.into_iter().collect(),
            });
        }
        records.extend(saved.shell.into_iter().map(|connection| ForeignConnectionRecord {
            source_id: Some(format!("mysqlsh-{}", connection.id)),
            settings: connection.settings,
            group_path: connection.group_path,
            credentials: None,
        }));

        let outcome = match passwords {
            _ if !request.include_passwords => PasswordOutcome::NotRequested,
            None => PasswordOutcome::LeftInKeychain,
            Some(passwords) if passwords.stopped || has_shell => PasswordOutcome::Stopped,
            Some(_) => PasswordOutcome::Read,
        };
        let mut collected = assemble(APP, records, Vec::new(), outcome)?;
        collected.connections_missing = saved.store_unread;
        Ok(collected)
    }
}
