use tablepro_core::{
    BusyReason, ConfigError, DriverError, ErrorCategory, InstanceProblem, LocalSocketProblem, NetworkEndpoint,
    ReadOnlyRefusal, RedirectProblem, ServerCode, ServerDiagnostics, TimeoutPhase, TransportError,
};

use super::files::{certificate_problem_text, file_io_message};
use super::ssh::ssh_failure_message;
use super::tls::tls_message;
use super::unsupported::unsupported_message;

pub fn driver_message(error: &DriverError) -> String {
    // An SSH failure carries its own category and its own next step.
    if let DriverError::Transport(TransportError::Ssh(failure)) = error {
        return ssh_failure_message(failure);
    }
    match error.category() {
        ErrorCategory::Configuration => configuration_message(error),
        ErrorCategory::Network => network_message(error),
        ErrorCategory::Tls => match error {
            DriverError::Tls { failure, detail } => tls_message(*failure, detail),
            _ => crate::i18n::gettext("The secure connection failed."),
        },
        ErrorCategory::Authentication => authentication_message(error),
        ErrorCategory::ReadOnly => read_only_message(error),
        ErrorCategory::Server => match error {
            DriverError::Server(diagnostics) => server_message(diagnostics),
            _ => crate::i18n::gettext("The server refused the request."),
        },
        ErrorCategory::Interrupted => crate::i18n::gettext("Stopped."),
        ErrorCategory::Timeout => timeout_message(error),
        ErrorCategory::ConnectionLost => crate::i18n::gettext("The connection was closed. Try reconnecting."),
        ErrorCategory::WriteOutcome => write_outcome_message(error),
        ErrorCategory::File => file_message(error),
        ErrorCategory::Busy => match error {
            DriverError::Busy(reason) => match reason {
                BusyReason::NoFreeConnection => {
                    crate::i18n::gettext("The server has no room for another connection right now. Try again shortly.")
                }
                BusyReason::FileLocked => crate::i18n::gettext(
                    "Another program, or an editor tab with an open transaction, holds a lock on this database file. Try again when it has finished.",
                ),
            },
            _ => crate::i18n::gettext("This tab is still running a statement. Stop it or wait for it to finish."),
        },
        ErrorCategory::Internal => internal_message(error),
    }
}

fn configuration_message(error: &DriverError) -> String {
    match error {
        DriverError::Config(config) => config_message(config),
        DriverError::Unsupported { feature } => unsupported_message(*feature),
        DriverError::DatabaseNotFound { database } => crate::i18n::gettext_f(
            "The database “{database}” does not exist on the server.",
            &[("database", database)],
        ),
        _ => crate::i18n::gettext("The connection settings cannot be used."),
    }
}

pub fn config_message(error: &ConfigError) -> String {
    match error {
        ConfigError::EmptyHost => crate::i18n::gettext("Enter the server’s host name."),
        ConfigError::InvalidHost => crate::i18n::gettext("The host name has spaces or control characters in it."),
        ConfigError::InvalidPort => crate::i18n::gettext("The port must be a number from 1 to 65535."),
        ConfigError::RelativePath => crate::i18n::gettext("Use a full path, starting with /."),
        ConfigError::UnsupportedTlsMode => crate::i18n::gettext("This database does not offer that TLS mode."),
        ConfigError::CaFileUnsupported => {
            crate::i18n::gettext("A CA certificate needs Verify full and a database that accepts one.")
        }
        ConfigError::ClientIdentityUnsupported => {
            crate::i18n::gettext("A client certificate needs TLS turned on and a database that accepts one.")
        }
        ConfigError::ClientIdentityIncomplete => {
            crate::i18n::gettext("A client certificate needs both its certificate file and its key file.")
        }
        ConfigError::CaFile { path, problem } => crate::i18n::gettext_f(
            "The CA certificate {path} cannot be used: {problem}",
            &[
                ("path", &path.display().to_string()),
                ("problem", &certificate_problem_text(problem)),
            ],
        ),
        ConfigError::ClientIdentityFile { path, problem } => crate::i18n::gettext_f(
            "The client certificate {path} cannot be used: {problem}",
            &[
                ("path", &path.display().to_string()),
                ("problem", &certificate_problem_text(problem)),
            ],
        ),
        ConfigError::InvalidServerName => {
            crate::i18n::gettext("The TLS server name is not a valid host name or IP address.")
        }
        ConfigError::ServerNameOverrideUnsupported { .. } => {
            crate::i18n::gettext("This database cannot check the certificate against another server name here.")
        }
        ConfigError::AuthModeUnsupported => {
            crate::i18n::gettext("This database does not support that way of logging in.")
        }
        ConfigError::DatabaseRequired => crate::i18n::gettext("Enter the name of the database to open."),
        ConfigError::DatabaseNumber => {
            crate::i18n::gettext("Enter the database’s number, such as 0, or leave it empty.")
        }
        ConfigError::SeedListOverSsh => crate::i18n::gettext(
            "A DNS seed list names servers an SSH tunnel cannot reach. Turn it off and enter one server’s host.",
        ),
        ConfigError::NetworkOptionUnsupported => {
            crate::i18n::gettext("This database does not take one of this connection’s options.")
        }
        ConfigError::HostListOverSsh => crate::i18n::gettext(
            "A replica set’s other members cannot be reached through an SSH tunnel. Remove the other hosts and the replica set, or turn the tunnel off.",
        ),
        ConfigError::HostListWithSeedList => crate::i18n::gettext(
            "A DNS seed list names the servers itself. Remove the other hosts, or turn the seed list off.",
        ),
        ConfigError::InvalidInstanceName => crate::i18n::gettext(
            "The name after the backslash is not a SQL Server instance name. Correct it, enter the instance’s real port, or remove the backslash and the name if it listens on 1433.",
        ),
        ConfigError::NamedInstanceOverSsh => crate::i18n::gettext(
            "An SSH tunnel cannot carry the lookup of a SQL Server instance’s port. Enter the instance’s port, or remove the backslash and the name if it is 1433.",
        ),
        ConfigError::LocalSocketUnsupported => {
            crate::i18n::gettext("This database does not connect through a socket. Enter the server’s host name.")
        }
        ConfigError::LocalSocketOverSsh => crate::i18n::gettext(
            "A socket is on this computer, so an SSH tunnel cannot reach it. Turn the tunnel off, or enter the server’s host name.",
        ),
        ConfigError::TlsOverLocalSocket => crate::i18n::gettext(
            "This connection asks for TLS over a socket on this computer, which takes none. Edit the connection and save it to turn TLS off.",
        ),
        ConfigError::RemoteFileOverSsh => crate::i18n::gettext(
            "This connection opens a database file on the SSH host, which only TablePro for macOS can do.",
        ),
        ConfigError::DuckDbNotAFile => crate::i18n::gettext(
            "This connection opens DuckDB on a server or in MotherDuck, which only TablePro for macOS can do.",
        ),
        ConfigError::OracleNetworkEncryption => crate::i18n::gettext(
            "This connection requires Oracle network encryption, and the server doesn’t offer it. Turn TLS on, or set Network encryption to Accepted to connect without encryption.",
        ),
        ConfigError::AccessTokenMissing => crate::i18n::gettext("Enter the access token to sign in with."),
        ConfigError::AccessTokenInvalid => crate::i18n::gettext(
            "The access token has a space, a line break or a character no token has in it. Copy the whole token again.",
        ),
        ConfigError::AccessTokenNeedsTls => crate::i18n::gettext(
            "An access token is only sent over an encrypted connection. Choose an Encryption mode other than Disable.",
        ),
        ConfigError::PasswordNeedsTls => crate::i18n::gettext(
            "A password is only sent to this server over an encrypted connection. Choose an Encryption mode other than Disable, or clear the password if the server asks for none.",
        ),
        ConfigError::IamSignInUnsupported
        | ConfigError::MongoSignInUnsupported
        | ConfigError::KafkaScramUnsupported
        | ConfigError::RedisModeUnsupported
        | ConfigError::TrinoJwtUnsupported => mac_setting_message(error),
    }
}

fn mac_setting_message(error: &ConfigError) -> String {
    match error {
        ConfigError::IamSignInUnsupported => crate::i18n::gettext(
            "This connection signs in with AWS or Google Cloud IAM, which this app can’t do yet. Edit it and enter a database password to use one here.",
        ),
        ConfigError::MongoSignInUnsupported => crate::i18n::gettext(
            "This connection’s Auth Mechanism is X.509 or AWS IAM, which this app can’t sign in with yet. In TablePro for macOS, set Auth Mechanism to Default and sign in with a database user.",
        ),
        ConfigError::KafkaScramUnsupported => crate::i18n::gettext(
            "This connection’s SASL Mechanism is SCRAM, and this app signs in to Kafka with PLAIN only. If the cluster takes PLAIN, choose it as the SASL Mechanism in TablePro for macOS.",
        ),
        ConfigError::RedisModeUnsupported => crate::i18n::gettext(
            "This connection’s Connection Mode is Sentinel or Cluster, and this app connects to one Redis server at a time. Add a connection with that server’s own host and port.",
        ),
        ConfigError::TrinoJwtUnsupported => crate::i18n::gettext(
            "This connection signs in with a JWT access token, which this app can’t send. Edit it and enter a password to use one here.",
        ),
        _ => crate::i18n::gettext("The connection settings cannot be used."),
    }
}

fn network_message(error: &DriverError) -> String {
    match error {
        DriverError::Transport(TransportError::Refused { endpoint }) => crate::i18n::gettext_f(
            "{host}:{port} refused the connection. Is the database running?",
            &[("host", endpoint.host()), ("port", &endpoint.port().to_string())],
        ),
        DriverError::Transport(TransportError::NameResolution { host, .. }) => {
            crate::i18n::gettext_f("Could not look up {host}.", &[("host", host)])
        }
        DriverError::Transport(TransportError::Unreachable { endpoint, .. }) => crate::i18n::gettext_f(
            "Could not reach {host}:{port}.",
            &[("host", endpoint.host()), ("port", &endpoint.port().to_string())],
        ),
        DriverError::Transport(TransportError::LocalSocket { path, problem }) => local_socket_message(path, problem),
        DriverError::Transport(TransportError::NamedInstance {
            host,
            instance,
            problem,
        }) => named_instance_message(host, instance, *problem),
        DriverError::Transport(TransportError::Redirect { target, problem }) => {
            redirect_message(target.as_ref(), *problem)
        }
        _ => crate::i18n::gettext("The server could not be reached."),
    }
}

fn redirect_message(target: Option<&NetworkEndpoint>, problem: RedirectProblem) -> String {
    let port = target.map(|target| target.port().to_string()).unwrap_or_default();
    let address = target.map(|target| [("host", target.host()), ("port", port.as_str())]);
    match (problem, &address) {
        (RedirectProblem::NotForwarded, Some(address)) => crate::i18n::gettext_f(
            "The listener sent this connection to {host}:{port}, which its tunnel does not reach. Edit the connection to use that host and port, then connect again.",
            address,
        ),
        (RedirectProblem::NeedsTls, Some(address)) => crate::i18n::gettext_f(
            "The listener sent this connection to {host}:{port}, which takes only TLS. Edit the connection to turn TLS on, then connect again.",
            address,
        ),
        (RedirectProblem::TooMany, _) => crate::i18n::gettext(
            "The listener kept sending this connection to another address. Ask the server’s administrator to check its configuration.",
        ),
        (RedirectProblem::Unreadable | RedirectProblem::NotForwarded | RedirectProblem::NeedsTls, _) => {
            crate::i18n::gettext(
                "The listener sent this connection to an address TablePro could not read. Ask the server’s administrator to check its configuration.",
            )
        }
    }
}

fn named_instance_message(host: &str, instance: &str, problem: InstanceProblem) -> String {
    let named = [("host", host), ("instance", instance)];
    match problem {
        InstanceProblem::NoAnswer => crate::i18n::gettext_f(
            "{host} did not say which port {instance} uses. Check the instance name, that the SQL Server Browser service is running, and that the firewall allows UDP port 1434. You can also enter the instance’s real port, or remove the backslash and the name if it listens on 1433.",
            &named,
        ),
        InstanceProblem::TcpDisabled => crate::i18n::gettext_f(
            "{instance} on {host} does not accept TCP/IP connections. Turn on TCP/IP for it in SQL Server Configuration Manager, then restart the instance.",
            &named,
        ),
    }
}

fn local_socket_message(path: &std::path::Path, problem: &LocalSocketProblem) -> String {
    let path = path.display().to_string();
    match problem {
        // Flatpak sets FLATPAK_ID in every sandbox, and the sandbox has its own /tmp and /var/run.
        LocalSocketProblem::Missing if std::env::var_os("FLATPAK_ID").is_some() => crate::i18n::gettext_f(
            "No socket is at {path}. The Flatpak sees only the sockets under /run/postgresql and /run/mysqld; connect to 127.0.0.1 for another one.",
            &[("path", &path)],
        ),
        LocalSocketProblem::Missing => crate::i18n::gettext_f(
            "No socket is at {path}. Is the database running, and is this where it puts its socket?",
            &[("path", &path)],
        ),
        LocalSocketProblem::Refused => crate::i18n::gettext_f(
            "Nothing is listening on {path}. Is the database running?",
            &[("path", &path)],
        ),
        LocalSocketProblem::PermissionDenied => crate::i18n::gettext_f(
            "You may not open the socket {path}. Ask for access to it, or connect over the network.",
            &[("path", &path)],
        ),
        LocalSocketProblem::Other { detail } => crate::i18n::gettext_f(
            "Could not connect to the socket {path}: {detail}",
            &[("path", &path), ("detail", detail)],
        ),
    }
}

/// Never echoes what was typed: the server's own explanation is safe to
/// show, the secret is not part of any variant.
fn authentication_message(error: &DriverError) -> String {
    match error {
        DriverError::Auth {
            diagnostics: Some(diagnostics),
        } => crate::i18n::gettext_f(
            "Username or password is wrong. The server said: {detail}",
            &[("detail", &diagnostics.message)],
        ),
        DriverError::AccessTokenRefused {
            diagnostics: Some(diagnostics),
        } => crate::i18n::gettext_f(
            "The server refused the access token. It may have expired. The server said: {detail}",
            &[("detail", &diagnostics.message)],
        ),
        DriverError::AccessTokenRefused { diagnostics: None } => {
            crate::i18n::gettext("The server refused the access token. It may have expired.")
        }
        DriverError::LoginRefused(diagnostics) => crate::i18n::gettext_f(
            "The server refused this login. The server said: {detail}",
            &[("detail", &diagnostics.message)],
        ),
        DriverError::IntegratedAuth(detail) => crate::i18n::gettext_f(
            "Kerberos login failed: {detail}. Check that klist shows a valid ticket, run kinit if it does not, and make sure the server’s SPN matches the host you typed.",
            &[("detail", detail)],
        ),
        _ => crate::i18n::gettext("Username or password is wrong."),
    }
}

fn read_only_message(error: &DriverError) -> String {
    match error {
        DriverError::ReadOnly(ReadOnlyRefusal::ServerRejected(diagnostics)) => crate::i18n::gettext_f(
            "The server refused the write: {message}",
            &[("message", &diagnostics.message)],
        ),
        _ => crate::i18n::gettext(
            "Safe Mode is Read-Only on this connection. Choose another level under Safe Mode in the Session Menu to make changes.",
        ),
    }
}

/// The server's words with whatever it added: its code, the detail line
/// and its hint.
pub fn server_message(diagnostics: &ServerDiagnostics) -> String {
    let mut message = match &diagnostics.code {
        Some(code) => crate::i18n::gettext_f(
            "Query failed ({code}): {message}",
            &[("code", &server_code_text(code)), ("message", &diagnostics.message)],
        ),
        None => crate::i18n::gettext_f("Query failed: {message}", &[("message", &diagnostics.message)]),
    };
    if let Some(detail) = diagnostics.detail.as_deref().filter(|detail| !detail.is_empty()) {
        message.push('\n');
        message.push_str(detail);
    }
    if let Some(hint) = diagnostics.hint.as_deref().filter(|hint| !hint.is_empty()) {
        message.push('\n');
        message.push_str(&crate::i18n::gettext_f("Hint: {hint}", &[("hint", hint)]));
    }
    message
}

/// The code in the words each engine's own documentation uses, so it
/// can be looked up there.
fn server_code_text(code: &ServerCode) -> String {
    let number = code.to_string();
    match code {
        ServerCode::SqlState(_) => crate::i18n::gettext_f("SQLSTATE {code}", &[("code", &number)]),
        ServerCode::MySql { .. } => crate::i18n::gettext_f("MySQL error {code}", &[("code", &number)]),
        ServerCode::Tds { .. } => crate::i18n::gettext_f("SQL Server error {code}", &[("code", &number)]),
        ServerCode::ClickHouse { .. } => crate::i18n::gettext_f("ClickHouse code {code}", &[("code", &number)]),
        ServerCode::Sqlite { .. } => crate::i18n::gettext_f("SQLite error {code}", &[("code", &number)]),
        ServerCode::LibSql { .. } => crate::i18n::gettext_f("libSQL error {code}", &[("code", &number)]),
        ServerCode::DuckDb { .. } => crate::i18n::gettext_f("DuckDB {code} error", &[("code", &number)]),
        ServerCode::Cql { .. } => crate::i18n::gettext_f("CQL error {code}", &[("code", &number)]),
        // Redis names its errors by a word, such as WRONGTYPE, and Oracle's codes start with ORA.
        ServerCode::Redis { .. } | ServerCode::Oracle { .. } => number,
        ServerCode::Mongo { .. } => crate::i18n::gettext_f("MongoDB error {code}", &[("code", &number)]),
    }
}

fn timeout_message(error: &DriverError) -> String {
    let (phase, server_cancelled) = match error {
        DriverError::Timeout {
            phase,
            server_cancelled,
        } => (*phase, *server_cancelled),
        DriverError::Transport(TransportError::Timeout { phase }) => (*phase, false),
        _ => return crate::i18n::gettext("The server took too long to answer."),
    };
    match phase {
        TimeoutPhase::Connect => crate::i18n::gettext("The server did not answer the connection in time."),
        TimeoutPhase::Login => crate::i18n::gettext("The server did not finish the login in time."),
        TimeoutPhase::SshHandshake => crate::i18n::gettext("The SSH server did not finish the handshake in time."),
        TimeoutPhase::SshChannelOpen => {
            crate::i18n::gettext("The SSH server did not open the tunnel to the database in time.")
        }
        TimeoutPhase::LockWait => {
            crate::i18n::gettext("Another session holds a lock this needs. Try again when it has finished.")
        }
        TimeoutPhase::Statement if server_cancelled => {
            crate::i18n::gettext("The statement ran past its time limit, so the server stopped it.")
        }
        TimeoutPhase::Statement => {
            crate::i18n::gettext("The statement ran past its time limit. The server may still be running it.")
        }
        TimeoutPhase::Probe => crate::i18n::gettext("The server did not answer a check in time."),
    }
}

/// After a failed write the question is what is in the database now,
/// and each variant answers it differently. Only `RolledBack` and a
/// failed guard may say nothing changed.
fn write_outcome_message(error: &DriverError) -> String {
    match error {
        DriverError::RolledBack {
            statement_index,
            source,
        } => crate::i18n::gettext_f(
            "Save failed at statement {n}: {error}. The transaction was rolled back; no rows were changed.",
            &[
                ("n", &(statement_index + 1).to_string()),
                ("error", &driver_message(source)),
            ],
        ),
        DriverError::RowGuardFailed { expected: 0, .. } => {
            crate::i18n::gettext("A row with this key already exists, so it was not inserted. Reload to see it.")
        }
        DriverError::RowGuardFailed { expected, actual, .. } => crate::i18n::gettext_f(
            "The save matched {actual} rows where it expected {expected}, so the row is not the one that was loaded. Nothing was changed; reload and try again.",
            &[("actual", &actual.to_string()), ("expected", &expected.to_string())],
        ),
        DriverError::PartiallyApplied {
            applied,
            statement_index,
            ..
        } => crate::i18n::gettext_f(
            "{applied} of the save’s statements were applied before statement {n} failed, and this database has no transaction to undo them. Reload to see what the server has.",
            &[
                ("applied", &applied.to_string()),
                ("n", &(statement_index + 1).to_string()),
            ],
        ),
        _ => crate::i18n::gettext(
            "The connection was lost after the save was sent, so whether it was applied is not known. Reload to see what the server has.",
        ),
    }
}

fn file_message(error: &DriverError) -> String {
    match error {
        DriverError::FileNotFound { path } => {
            crate::i18n::gettext_f("No database file at {path}.", &[("path", &path.display().to_string())])
        }
        DriverError::FileAccessDenied { path } => crate::i18n::gettext_f(
            "No permission to open {path}.",
            &[("path", &path.display().to_string())],
        ),
        DriverError::FileExists { path } => crate::i18n::gettext_f(
            "A file is already at {path}, so it was left as it is. Use Choose… to open it, or New Database… to replace it.",
            &[("path", &path.display().to_string())],
        ),
        DriverError::NotADatabase { path } => crate::i18n::gettext_f(
            "{path} is not a database file.",
            &[("path", &path.display().to_string())],
        ),
        DriverError::FileKeyRequired { path } => crate::i18n::gettext_f(
            "{path} is encrypted or damaged. An encrypted file opens only with its encryption key.",
            &[("path", &path.display().to_string())],
        ),
        DriverError::FileKeyRefused { path } => crate::i18n::gettext_f(
            "The encryption key does not open {path}.",
            &[("path", &path.display().to_string())],
        ),
        DriverError::FileIo { path, kind } => file_io_message(path, *kind),
        DriverError::FileAccessOff { path: Some(path) } => crate::i18n::gettext_f(
            "This connection keeps SQL from files outside its database, so {path} was not opened. Turn on Allow File Access for the connection to let it.",
            &[("path", &path.display().to_string())],
        ),
        DriverError::FileAccessOff { path: None } => crate::i18n::gettext(
            "This connection keeps SQL from files outside its database. Turn on Allow File Access for the connection to let it.",
        ),
        _ => crate::i18n::gettext("The database file cannot be used."),
    }
}

/// The detail of an internal error is the driver's or its client
/// library's English, about our side rather than anything the user can
/// change, so it goes to the log at the wire-detail level instead.
fn internal_message(error: &DriverError) -> String {
    tracing::trace!(%error, "shown as an internal driver error");
    match error {
        DriverError::GuardUnsupported { .. } => crate::i18n::gettext(
            "This database does not report how many rows a statement changed, so the save cannot be checked. Use a table with a primary key.",
        ),
        DriverError::Decode { column, .. } => crate::i18n::gettext_f(
            "The driver could not read a value in column {column}.",
            &[("column", column)],
        ),
        DriverError::Protocol(_) => crate::i18n::gettext("The driver could not read the server’s reply."),
        DriverError::CatalogTooLarge { limit_bytes } => crate::i18n::gettext_f(
            "The database’s structure is larger than TablePro reads at once ({size}).",
            &[("size", gtk4::glib::format_size(*limit_bytes).as_str())],
        ),
        _ => crate::i18n::gettext("The driver hit an internal error."),
    }
}
