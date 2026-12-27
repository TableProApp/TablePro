mod classic;
mod locations;
mod passwords;
mod shell_store;

use std::collections::HashMap;
use std::path::PathBuf;

use tokio_util::sync::CancellationToken;

use self::classic::ClassicConnection;
use self::passwords::PasswordStore;
use self::shell_store::{ShellConnection, ShellStore};
use crate::app::{AppReader, check_cancel};
use crate::collect::assemble;
use crate::{
    CollectedImport, ForeignApp, ForeignAppDirs, ForeignConnection, ForeignConnectionRecord, ForeignHost,
    ForeignImportError, ImportRequest, Inventory, PasswordOutcome,
};

const APP: ForeignApp = ForeignApp::MySqlWorkbench;
const CONNECTIONS_FILE: &str = "connections.xml";
// Where 26's importer puts what it copies from 8.0, a group as a folder inside.
const IMPORT_FOLDER: &str = "Imported from MySQL Workbench";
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
    connections_missing: bool,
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

    fn read_shell(&self) -> Result<ShellStore, ForeignImportError> {
        if self.shell_database.exists() {
            shell_store::read(&self.shell_database, &self.dirs)
        } else {
            Ok(ShellStore::default())
        }
    }

    // One store that cannot be read is an error only when the other brings nothing.
    fn read(&self) -> Result<Saved, ForeignImportError> {
        let (mut classic, shell, connections_missing) = match (self.read_classic(), self.read_shell()) {
            (Ok(classic), Ok(shell)) => (classic, shell.connections, shell.skipped_rows),
            (Ok(classic), Err(error)) if !classic.is_empty() => {
                tracing::warn!(
                    code = error.code(),
                    "MySQL Workbench 26's connections could not be read"
                );
                (classic, Vec::new(), true)
            }
            (Err(error), Ok(shell)) if !shell.connections.is_empty() => {
                tracing::warn!(
                    code = error.code(),
                    "MySQL Workbench 8.0's connections could not be read"
                );
                (Vec::new(), shell.connections, true)
            }
            (Err(error), _) | (_, Err(error)) => return Err(error),
        };
        // The 8.0 copy is kept, since only it has readable passwords, with 26's schema and the stricter TLS of the two.
        let originals = originals_of(&shell, &classic);
        let mut unmatched = Vec::new();
        for (copy, original) in shell.into_iter().zip(originals) {
            let Some(original) = original.and_then(|index| classic.get_mut(index)) else {
                unmatched.push(copy);
                continue;
            };
            original.settings.database.clone_from(&copy.settings.database);
            let mode = |settings: &ForeignConnection| settings.ssl.as_ref().map(|ssl| ssl.mode);
            if mode(&copy.settings) > mode(&original.settings) {
                original.settings.ssl.clone_from(&copy.settings.ssl);
            }
            if copy.settings.additional_fields.contains_key(crate::TLS_SETTINGS_UNREAD) {
                original
                    .settings
                    .additional_fields
                    .insert(crate::TLS_SETTINGS_UNREAD.to_owned(), "true".to_owned());
            }
        }
        Ok(Saved {
            classic,
            shell: unmatched,
            connections_missing,
        })
    }
}

// The 8.0 connection each of 26's was copied from, by index, and each used once. A copy in its original's folder with its
// schema is matched first. One changed since is matched by whichever of the two it kept, and only when nothing else
// fits, since the wrong original would open the wrong schema.
fn originals_of(copies: &[ShellConnection], originals: &[ClassicConnection]) -> Vec<Option<usize>> {
    let mut free: Vec<usize> = (0..originals.len()).collect();
    let mut matched: Vec<Option<usize>> = copies
        .iter()
        .map(|copy| {
            let position = free.iter().position(|index| {
                originals.get(*index).is_some_and(|original| {
                    same_folder(original, copy) && same_schema(original, copy) && same_connection(original, copy)
                })
            })?;
            Some(free.remove(position))
        })
        .collect();

    let mut claims: HashMap<usize, usize> = HashMap::new();
    let mut only_fits = Vec::with_capacity(copies.len());
    for (copy, original) in copies.iter().zip(&matched) {
        let mut fits = free.iter().copied().filter(|index| {
            original.is_none()
                && originals.get(*index).is_some_and(|original| {
                    (same_folder(original, copy) || same_schema(original, copy)) && same_connection(original, copy)
                })
        });
        let first = fits.next();
        let rest: Vec<usize> = fits.collect();
        for index in first.iter().chain(&rest) {
            *claims.entry(*index).or_default() += 1;
        }
        only_fits.push(first.filter(|_| rest.is_empty()));
    }
    for (original, only_fit) in matched.iter_mut().zip(only_fits) {
        if let Some(index) = only_fit.filter(|index| claims.get(index) == Some(&1)) {
            *original = Some(index);
        }
    }
    matched
}

fn same_folder(classic: &ClassicConnection, shell: &ShellConnection) -> bool {
    let folder = match shell.group_path.split_first() {
        Some((first, rest)) if first == IMPORT_FOLDER => rest,
        _ => &shell.group_path,
    };
    folder == classic.group.as_slice()
}

fn same_schema(classic: &ClassicConnection, shell: &ShellConnection) -> bool {
    classic.settings.database.trim() == shell.settings.database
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
    // A pipe's host is no address, so only what the stores wrote can tell it from a server of the same name.
    let is_pipe = left.engine == PIPE_ENGINE || right.engine == PIPE_ENGINE;
    let same_server = !is_pipe && left.host.eq_ignore_ascii_case(&right.host) && left.port == right.port;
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
        collected.connections_missing = saved.connections_missing;
        Ok(collected)
    }
}
