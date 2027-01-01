use std::path::Path;
use std::sync::Arc;

use tablepro_account::AccountError;
use tablepro_ai::AiError;
use tablepro_core::app_sql::AppSqlError;
use tablepro_core::{
    CertificateFileProblem, ConfigError, DriverError, ErrorCategory, NetworkEndpoint, ReadOnlyRefusal, Recovery,
    ServerDiagnostics, SshFailure, TimeoutPhase, TlsFailure, TransportError,
};
use tablepro_net::tls::TlsSetupError;
use tablepro_session::{ConnectError, OperationError};

use crate::ai::AiFailureInfo;
use crate::host::SecretKindTag;

/// Why a call produced no value. A cancel is its own variant, so a
/// binding can turn it into its language's cancellation.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum CoreError {
    #[error("cancelled")]
    Cancelled,
    #[error("{}", info.message)]
    // Boxed, so error details stay off the stack.
    Failed { info: Box<ErrorInfo> },
}

/// An error as the app words it: by `code`, the innermost of `codes`,
/// which run from the outermost error in. `message` is English for the
/// log only.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ErrorInfo {
    pub code: String,
    pub codes: Vec<String>,
    pub message: String,
    /// What the server said, in its own words, which the app shows as
    /// it came.
    pub server: Option<ServerMessage>,
    /// The file an error about a database file names.
    pub path: Option<String>,
    /// The secret a keyring error is about, so the app can ask for it.
    pub secret: Option<SecretKindTag>,
    pub host_key: Option<HostKeyFailure>,
    pub tls_failure: Option<TlsFailureTag>,
    // What an `ai.*` error is about; the provider's own words are in `server`.
    #[uniffi(default = None)]
    pub ai: Option<AiFailureInfo>,
    // What a `sync.*` refusal carries beyond its code: a step-up challenge, a wait, a change's code, a lock.
    #[uniffi(default = None)]
    pub sync: Option<crate::sync::SyncFailureInfo>,
    // The challenge `account.step_up_required` carries, which `AccountService::step_up` takes.
    #[uniffi(default = None)]
    pub step_up: Option<crate::account::StepUpChallengeInfo>,
    // Set for a driver's error. `recovery` is the category's steps, the main one first; an app adds its own ahead.
    #[uniffi(default = None)]
    pub category: Option<ErrorCategoryTag>,
    #[uniffi(default = [])]
    pub recovery: Vec<RecoveryTag>,
    // What a `cli.*` or `terminal.*` refusal names: the field at fault, the client, a limit, a TLS mode.
    #[uniffi(default = None)]
    pub terminal: Option<crate::terminal::TerminalFailureInfo>,
    // What a `certificate_file.*` problem carries beyond its code; the file is in `path`.
    #[uniffi(default = None)]
    pub certificate_file: Option<CertificateFileInfo>,
    // Where a `redirect.*` problem was sent. None where the server's answer could not be read.
    #[uniffi(default = None)]
    pub redirect: Option<NetworkAddress>,
    // What a `driver.timeout` or a `transport.timeout` waited for.
    #[uniffi(default = None)]
    pub timeout: Option<TimeoutPhaseTag>,
    // The server `transport.local_network_blocked` could not reach, the SSH host where one comes first.
    #[uniffi(default = None)]
    pub blocked: Option<NetworkAddress>,
    // Why `driver.file_io` failed on the file in `path`.
    #[uniffi(default = None)]
    pub io_error: Option<FileIoErrorTag>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TimeoutPhaseTag {
    Connect,
    Login,
    SshHandshake,
    SshChannelOpen,
    // Another session holds the lock.
    LockWait,
    Statement,
    Probe,
}

impl From<TimeoutPhase> for TimeoutPhaseTag {
    fn from(phase: TimeoutPhase) -> Self {
        match phase {
            TimeoutPhase::Connect => Self::Connect,
            TimeoutPhase::Login => Self::Login,
            TimeoutPhase::SshHandshake => Self::SshHandshake,
            TimeoutPhase::SshChannelOpen => Self::SshChannelOpen,
            TimeoutPhase::LockWait => Self::LockWait,
            TimeoutPhase::Statement => Self::Statement,
            TimeoutPhase::Probe => Self::Probe,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NetworkAddress {
    pub host: String,
    pub port: u16,
}

impl From<&NetworkEndpoint> for NetworkAddress {
    fn from(endpoint: &NetworkEndpoint) -> Self {
        Self {
            host: endpoint.host().to_owned(),
            port: endpoint.port(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, uniffi::Record)]
pub struct CertificateFileInfo {
    // The size `certificate_file.too_large` allows.
    pub limit_bytes: Option<u64>,
    // How many certificates `certificate_file.multiple_certificates` found.
    pub count: Option<u64>,
    // Why `certificate_file.unreadable` could not read the file.
    pub io_error: Option<FileIoErrorTag>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FileIoErrorTag {
    NotFound,
    PermissionDenied,
    // The app has the file open.
    ResourceBusy,
    // A full disk or a used-up quota.
    StorageFull,
    Other,
}

fn file_io_error_tag(kind: std::io::ErrorKind) -> FileIoErrorTag {
    match kind {
        std::io::ErrorKind::NotFound => FileIoErrorTag::NotFound,
        std::io::ErrorKind::PermissionDenied => FileIoErrorTag::PermissionDenied,
        std::io::ErrorKind::ResourceBusy => FileIoErrorTag::ResourceBusy,
        std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded => FileIoErrorTag::StorageFull,
        _ => FileIoErrorTag::Other,
    }
}

impl From<&CertificateFileProblem> for CertificateFileInfo {
    fn from(problem: &CertificateFileProblem) -> Self {
        let wide = |value: usize| Some(u64::try_from(value).unwrap_or(u64::MAX));
        match problem {
            CertificateFileProblem::TooLarge { limit_bytes } => Self {
                limit_bytes: wide(*limit_bytes),
                ..Self::default()
            },
            CertificateFileProblem::MultipleCertificates { count } => Self {
                count: wide(*count),
                ..Self::default()
            },
            CertificateFileProblem::Unreadable { kind } => Self {
                io_error: Some(file_io_error_tag(*kind)),
                ..Self::default()
            },
            CertificateFileProblem::NotRegularFile
            | CertificateFileProblem::NoCertificates
            | CertificateFileProblem::InvalidCertificate
            | CertificateFileProblem::NoPrivateKey
            | CertificateFileProblem::InvalidPrivateKey => Self::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ErrorCategoryTag {
    Configuration,
    Network,
    Tls,
    Authentication,
    ReadOnly,
    Server,
    Interrupted,
    Timeout,
    ConnectionLost,
    WriteOutcome,
    File,
    Busy,
    Internal,
}

impl From<ErrorCategory> for ErrorCategoryTag {
    fn from(category: ErrorCategory) -> Self {
        match category {
            ErrorCategory::Configuration => Self::Configuration,
            ErrorCategory::Network => Self::Network,
            ErrorCategory::Tls => Self::Tls,
            ErrorCategory::Authentication => Self::Authentication,
            ErrorCategory::ReadOnly => Self::ReadOnly,
            ErrorCategory::Server => Self::Server,
            ErrorCategory::Interrupted => Self::Interrupted,
            ErrorCategory::Timeout => Self::Timeout,
            ErrorCategory::ConnectionLost => Self::ConnectionLost,
            ErrorCategory::WriteOutcome => Self::WriteOutcome,
            ErrorCategory::File => Self::File,
            ErrorCategory::Busy => Self::Busy,
            ErrorCategory::Internal => Self::Internal,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RecoveryTag {
    Retry,
    EditConnection,
    ShowDetails,
}

impl From<Recovery> for RecoveryTag {
    fn from(recovery: Recovery) -> Self {
        match recovery {
            Recovery::Retry => Self::Retry,
            Recovery::EditConnection => Self::EditConnection,
            Recovery::ShowDetails => Self::ShowDetails,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct HostKeyFailure {
    pub host: String,
    pub algorithm: String,
    pub fingerprint: String,
    pub known_hosts: String,
    pub line: u64,
    pub trust_allowed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TlsFailureTag {
    UnknownIssuer,
    NameMismatch,
    Expired,
    NotYetValid,
    Revoked,
    ServerRefusedTls,
    ServerRequiresTls,
    ServerRefusedStrict,
    ServerRequiresStrict,
    HandshakeRejected,
    CaFileInvalid,
    ClientIdentityInvalid,
    Other,
}

impl From<TlsFailure> for TlsFailureTag {
    fn from(failure: TlsFailure) -> Self {
        match failure {
            TlsFailure::UnknownIssuer => Self::UnknownIssuer,
            TlsFailure::NameMismatch => Self::NameMismatch,
            TlsFailure::Expired => Self::Expired,
            TlsFailure::NotYetValid => Self::NotYetValid,
            TlsFailure::Revoked => Self::Revoked,
            TlsFailure::ServerRefusedTls => Self::ServerRefusedTls,
            TlsFailure::ServerRequiresTls => Self::ServerRequiresTls,
            TlsFailure::ServerRefusedStrict => Self::ServerRefusedStrict,
            TlsFailure::ServerRequiresStrict => Self::ServerRequiresStrict,
            TlsFailure::HandshakeRejected => Self::HandshakeRejected,
            TlsFailure::CaFileInvalid => Self::CaFileInvalid,
            TlsFailure::ClientIdentityInvalid => Self::ClientIdentityInvalid,
            TlsFailure::Other => Self::Other,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServerMessage {
    pub message: String,
    pub code: Option<String>,
    pub sqlstate: Option<String>,
    pub detail: Option<String>,
    pub hint: Option<String>,
    // In characters from 1, from the start of the SQL the run was given.
    pub position: Option<u32>,
}

impl CoreError {
    pub(crate) fn failed(code: &str, message: impl Into<String>) -> Self {
        Self::Failed {
            info: Box::new(ErrorInfo {
                code: code.to_owned(),
                codes: vec![code.to_owned()],
                message: message.into(),
                server: None,
                path: None,
                secret: None,
                host_key: None,
                tls_failure: None,
                ai: None,
                sync: None,
                step_up: None,
                category: None,
                recovery: Vec::new(),
                terminal: None,
                certificate_file: None,
                redirect: None,
                timeout: None,
                blocked: None,
                io_error: None,
            }),
        }
    }

    // No core transport runs a tunnel command (core ADR 0126).
    pub(crate) fn tunnel_command_unsupported() -> Self {
        Self::failed(
            "transport.tunnel_command_unsupported",
            "this app does not run tunnel commands",
        )
    }

    pub fn code(&self) -> &str {
        match self {
            Self::Cancelled => "cancelled",
            Self::Failed { info } => &info.code,
        }
    }

    // As a record, a cancel included, for an outcome that reports the error instead of failing the call.
    pub(crate) fn into_info(self) -> Box<ErrorInfo> {
        match self {
            Self::Failed { info } => info,
            Self::Cancelled => Box::new(ErrorInfo::plain(&["cancelled"], "cancelled".to_owned())),
        }
    }
}

impl ErrorInfo {
    pub(crate) fn from_driver(error: &DriverError) -> Self {
        Self::wrapping(&[], error, error.to_string())
    }

    fn wrapping(outer: &[&str], error: &DriverError, message: String) -> Self {
        let mut codes: Vec<String> = outer.iter().map(|code| (*code).to_owned()).collect();
        driver_codes(error, &mut codes);
        let cause = error.cause();
        let category = error.category();
        Self {
            code: codes.last().cloned().unwrap_or_default(),
            codes,
            message,
            server: server_message(cause),
            path: file_path(cause).map(|path| path.display().to_string()),
            secret: None,
            host_key: host_key_failure(cause),
            tls_failure: match cause {
                DriverError::Tls { failure, .. } => Some((*failure).into()),
                _ => None,
            },
            ai: None,
            sync: None,
            step_up: None,
            category: Some(category.into()),
            recovery: category.recovery().iter().copied().map(RecoveryTag::from).collect(),
            terminal: None,
            certificate_file: None,
            redirect: redirect_target(cause),
            timeout: timeout_phase(cause),
            blocked: blocked_address(cause),
            io_error: file_io_error(cause),
        }
    }

    pub(crate) fn plain(codes: &[&str], message: String) -> Self {
        Self {
            code: codes.last().map(|code| (*code).to_owned()).unwrap_or_default(),
            codes: codes.iter().map(|code| (*code).to_owned()).collect(),
            message,
            server: None,
            path: None,
            secret: None,
            host_key: None,
            tls_failure: None,
            ai: None,
            sync: None,
            step_up: None,
            category: None,
            recovery: Vec::new(),
            terminal: None,
            certificate_file: None,
            redirect: None,
            timeout: None,
            blocked: None,
            io_error: None,
        }
    }
}

fn host_key_failure(error: &DriverError) -> Option<HostKeyFailure> {
    let DriverError::Transport(TransportError::Ssh(SshFailure::HostKeyChanged {
        host,
        algorithm,
        sha256_fingerprint,
        known_hosts,
        line,
        trust_allowed,
    })) = error
    else {
        return None;
    };
    Some(HostKeyFailure {
        host: host.clone(),
        algorithm: algorithm.clone(),
        fingerprint: sha256_fingerprint.clone(),
        known_hosts: known_hosts.display().to_string(),
        line: u64::try_from(*line).unwrap_or(u64::MAX),
        trust_allowed: *trust_allowed,
    })
}

fn redirect_target(error: &DriverError) -> Option<NetworkAddress> {
    match error {
        DriverError::Transport(TransportError::Redirect { target, .. }) => target.as_ref().map(NetworkAddress::from),
        _ => None,
    }
}

fn blocked_address(error: &DriverError) -> Option<NetworkAddress> {
    match error {
        DriverError::Transport(TransportError::LocalNetworkBlocked { endpoint }) => Some(endpoint.into()),
        _ => None,
    }
}

fn timeout_phase(error: &DriverError) -> Option<TimeoutPhaseTag> {
    match error {
        DriverError::Timeout { phase, .. } | DriverError::Transport(TransportError::Timeout { phase }) => {
            Some((*phase).into())
        }
        _ => None,
    }
}

fn driver_codes(error: &DriverError, codes: &mut Vec<String>) {
    codes.push(error.code().to_owned());
    match error {
        DriverError::Transport(transport) => {
            codes.push(transport.code().to_owned());
            match transport {
                TransportError::Ssh(failure) => codes.push(failure.code().to_owned()),
                TransportError::LocalSocket { problem, .. } => codes.push(problem.code().to_owned()),
                TransportError::NamedInstance { problem, .. } => codes.push(problem.code().to_owned()),
                TransportError::Redirect { problem, .. } => codes.push(problem.code().to_owned()),
                _ => {}
            }
        }
        DriverError::Config(config) => codes.push(config.code().to_owned()),
        DriverError::Unsupported { feature } => codes.push(feature.code().to_owned()),
        DriverError::RolledBack { source, .. }
        | DriverError::CommitOutcomeUnknown { source, .. }
        | DriverError::PartiallyApplied { source, .. } => driver_codes(source, codes),
        _ => {}
    }
}

fn server_message(error: &DriverError) -> Option<ServerMessage> {
    let diagnostics: &ServerDiagnostics = match error {
        DriverError::Server(diagnostics) | DriverError::LoginRefused(diagnostics) => diagnostics,
        DriverError::Auth {
            diagnostics: Some(diagnostics),
        }
        | DriverError::AccessTokenRefused {
            diagnostics: Some(diagnostics),
        } => diagnostics,
        DriverError::ReadOnly(ReadOnlyRefusal::ServerRejected(diagnostics)) => diagnostics,
        // The variant keeps only the name, which an app shows after its
        // own sentence for the code, as it does the server's words.
        DriverError::DatabaseNotFound { database } => return Some(named_only(database)),
        _ => return None,
    };
    Some(ServerMessage {
        message: diagnostics.message.clone(),
        code: diagnostics.code.as_ref().map(ToString::to_string),
        sqlstate: diagnostics.sqlstate().map(str::to_owned),
        detail: diagnostics.detail.clone(),
        hint: diagnostics.hint.clone(),
        position: diagnostics.position,
    })
}

fn named_only(name: &str) -> ServerMessage {
    ServerMessage {
        message: name.to_owned(),
        code: None,
        sqlstate: None,
        detail: None,
        hint: None,
        position: None,
    }
}

fn file_io_error(error: &DriverError) -> Option<FileIoErrorTag> {
    match error {
        DriverError::FileIo { kind, .. } => Some(file_io_error_tag(*kind)),
        _ => None,
    }
}

fn file_path(error: &DriverError) -> Option<&Path> {
    match error {
        DriverError::FileNotFound { path }
        | DriverError::FileAccessDenied { path }
        | DriverError::FileExists { path }
        | DriverError::NotADatabase { path }
        | DriverError::FileKeyRequired { path }
        | DriverError::FileKeyRefused { path }
        | DriverError::FileIo { path, .. }
        | DriverError::FileAccessOff { path: Some(path) } => Some(path),
        _ => None,
    }
}

impl From<DriverError> for CoreError {
    fn from(error: DriverError) -> Self {
        match error {
            DriverError::Cancelled => Self::Cancelled,
            error => Self::Failed {
                info: ErrorInfo::from_driver(&error).into(),
            },
        }
    }
}

impl From<AppSqlError> for CoreError {
    fn from(error: AppSqlError) -> Self {
        Self::failed(error.code(), error.to_string())
    }
}

impl From<&OperationError> for CoreError {
    fn from(error: &OperationError) -> Self {
        match error {
            OperationError::Cancelled | OperationError::Driver(DriverError::Cancelled) => Self::Cancelled,
            OperationError::Driver(driver) => Self::Failed {
                info: ErrorInfo::wrapping(&[error.code()], driver, error.to_string()).into(),
            },
            // The filter's own code says which rule the app has to word, down to a value the column cannot take.
            OperationError::Browse(browse) => {
                let mut codes = vec![error.code()];
                codes.extend(browse.codes());
                Self::Failed {
                    info: ErrorInfo::plain(&codes, error.to_string()).into(),
                }
            }
            other => Self::Failed {
                info: ErrorInfo::plain(&[other.code()], other.to_string()).into(),
            },
        }
    }
}

impl From<OperationError> for CoreError {
    fn from(error: OperationError) -> Self {
        Self::from(&error)
    }
}

impl From<Arc<OperationError>> for CoreError {
    fn from(error: Arc<OperationError>) -> Self {
        Self::from(error.as_ref())
    }
}

// The codes from the outermost in, and for a CA or client certificate file its path and what its problem carries, so
// the app names the file and the limit or count.
impl From<&TlsSetupError> for CoreError {
    fn from(error: &TlsSetupError) -> Self {
        let mut codes = vec![error.code()];
        let mut path = None;
        let mut certificate_file = None;
        if let TlsSetupError::Config(config) = error {
            codes.push(config.code());
            if let ConfigError::CaFile { path: file, problem }
            | ConfigError::ClientIdentityFile { path: file, problem } = config
            {
                codes.push(problem.code());
                path = Some(file.display().to_string());
                certificate_file = Some(CertificateFileInfo::from(problem)).filter(|info| *info != Default::default());
            }
        }
        Self::Failed {
            info: Box::new(ErrorInfo {
                path,
                certificate_file,
                ..ErrorInfo::plain(&codes, error.to_string())
            }),
        }
    }
}

impl From<ConnectError> for CoreError {
    fn from(error: ConnectError) -> Self {
        match &error {
            ConnectError::Cancelled | ConnectError::Driver(DriverError::Cancelled) => Self::Cancelled,
            ConnectError::Driver(driver) => Self::Failed {
                info: ErrorInfo::wrapping(&[error.code()], driver, error.to_string()).into(),
            },
            // The app words the last code, and this one says more than the transport's.
            ConnectError::SupabaseDirectHost { source, .. } => {
                let mut info = ErrorInfo::wrapping(&[], source, error.to_string());
                info.code = error.code().to_owned();
                info.codes.push(info.code.clone());
                Self::Failed { info: info.into() }
            }
            ConnectError::Keyring(keyring) => Self::Failed {
                info: Box::new(ErrorInfo {
                    secret: Some(keyring.kind().into()),
                    ..ErrorInfo::plain(&[error.code(), keyring.code()], error.to_string())
                }),
            },
            other => Self::Failed {
                info: ErrorInfo::plain(&[other.code()], other.to_string()).into(),
            },
        }
    }
}

// A cancelled sign-in is a cancel. A problem the account service answered keeps its own code in `server`, and a
// step-up its challenge in `step_up`.
impl From<AccountError> for CoreError {
    fn from(error: AccountError) -> Self {
        let server = match &error {
            AccountError::SignInCanceled => return Self::Cancelled,
            AccountError::Refused { code, detail, .. } => Some(ServerMessage {
                code: Some(code.clone()),
                ..named_only(detail)
            }),
            _ => None,
        };
        let step_up = match &error {
            AccountError::StepUpRequired(challenge) => Some(challenge.clone().into()),
            _ => None,
        };
        Self::Failed {
            info: Box::new(ErrorInfo {
                server,
                step_up,
                ..ErrorInfo::plain(&[error.code()], error.to_string())
            }),
        }
    }
}

// The host, status and provider are typed fields the app words; what the provider said goes in `server`.
impl From<AiError> for CoreError {
    fn from(error: AiError) -> Self {
        let server = error.server_message().map(named_only);
        let mut ai = AiFailureInfo::default();
        match &error {
            AiError::MissingKey(provider) => ai.provider = Some((*provider).into()),
            AiError::Tls(detail) | AiError::Protocol(detail) => ai.detail = Some(detail.clone()),
            AiError::Unreachable { host, detail } => {
                ai.host = Some(host.clone());
                ai.detail = Some(detail.clone());
            }
            AiError::TimedOut { host } | AiError::Unauthorized { host, .. } | AiError::RateLimited { host, .. } => {
                ai.host = Some(host.clone());
            }
            AiError::Status { host, status, .. } => {
                ai.host = Some(host.clone());
                ai.status = Some(*status);
            }
            AiError::MissingModel
            | AiError::InvalidAddress
            | AiError::KeyOverPlainHttp
            | AiError::InvalidKey
            | AiError::Provider(_)
            | AiError::TooLong => {}
        }
        Self::Failed {
            info: Box::new(ErrorInfo {
                server,
                ai: Some(ai),
                ..ErrorInfo::plain(&[error.code()], error.to_string())
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use tablepro_core::{RedirectProblem, ServerCode};

    use super::*;

    fn info(error: CoreError) -> ErrorInfo {
        match error {
            CoreError::Failed { info } => *info,
            CoreError::Cancelled => panic!("cancelled"),
        }
    }

    #[test]
    fn a_statement_kept_from_another_file_names_the_file_when_the_engine_did() {
        let named = info(CoreError::from(DriverError::FileAccessOff {
            path: Some(PathBuf::from("/data/rates.csv")),
        }));
        let unnamed = info(CoreError::from(DriverError::FileAccessOff { path: None }));

        assert_eq!(named.code, "driver.file_access_off");
        assert_eq!(named.path.as_deref(), Some("/data/rates.csv"));
        assert_eq!((unnamed.code.as_str(), unnamed.path), ("driver.file_access_off", None));
    }

    #[test]
    fn a_refused_write_keeps_the_server_s_words() {
        let words = "attempt to write to a read-only database";
        let refused = info(CoreError::from(DriverError::ReadOnly(ReadOnlyRefusal::server(
            ServerDiagnostics::new(Some(ServerCode::Oracle { number: 16000 }), words),
        ))));

        assert_eq!(refused.code, "driver.read_only");
        let server = refused.server.unwrap();
        assert_eq!(server.message, words);
        assert_eq!(server.code.as_deref(), Some("ORA-16000"));
    }

    #[test]
    fn a_wait_that_ran_out_says_what_for() {
        let waited = |error: DriverError| info(CoreError::from(error)).timeout;

        assert_eq!(
            waited(DriverError::Timeout {
                phase: TimeoutPhase::LockWait,
                server_cancelled: true,
            }),
            Some(TimeoutPhaseTag::LockWait)
        );
        assert_eq!(
            waited(DriverError::Transport(TransportError::Timeout {
                phase: TimeoutPhase::Connect,
            })),
            Some(TimeoutPhaseTag::Connect)
        );
        assert_eq!(waited(DriverError::FileAccessOff { path: None }), None);
    }

    #[test]
    fn a_redirect_that_was_not_followed_says_why_and_where_to() {
        let refused = info(CoreError::from(DriverError::Transport(TransportError::Redirect {
            target: Some(NetworkEndpoint::new("node2.example.com", 1522).unwrap()),
            problem: RedirectProblem::NotForwarded,
        })));

        assert_eq!(
            refused.codes,
            ["driver.transport", "transport.redirect", "redirect.not_forwarded"]
        );
        assert_eq!(refused.code, "redirect.not_forwarded");
        assert_eq!(
            refused.redirect,
            Some(NetworkAddress {
                host: "node2.example.com".to_owned(),
                port: 1522
            })
        );
    }

    #[test]
    fn a_server_the_system_keeps_from_the_app_is_named_apart_from_a_timeout() {
        let blocked = info(CoreError::from(ConnectError::Driver(DriverError::Transport(
            TransportError::LocalNetworkBlocked {
                endpoint: NetworkEndpoint::new("192.168.1.20", 5432).unwrap(),
            },
        ))));

        assert_eq!(blocked.code, "transport.local_network_blocked");
        assert_eq!(blocked.category, Some(ErrorCategoryTag::Network));
        assert_eq!(blocked.timeout, None);
        assert_eq!(
            blocked.blocked,
            Some(NetworkAddress {
                host: "192.168.1.20".to_owned(),
                port: 5432
            })
        );
    }

    #[test]
    fn a_certificate_file_s_problem_carries_its_limit_its_count_and_why_it_was_unreadable() {
        let refused = |problem| {
            info(CoreError::from(&TlsSetupError::Config(ConfigError::CaFile {
                path: PathBuf::from("/etc/tp/ca.pem"),
                problem,
            })))
        };

        let large = refused(CertificateFileProblem::TooLarge { limit_bytes: 1 << 20 });
        let many = refused(CertificateFileProblem::MultipleCertificates { count: 3 });
        let denied = refused(CertificateFileProblem::Unreadable {
            kind: std::io::ErrorKind::PermissionDenied,
        });
        let empty = refused(CertificateFileProblem::NoCertificates);

        assert_eq!(large.code, "certificate_file.too_large");
        assert_eq!(large.path.as_deref(), Some("/etc/tp/ca.pem"));
        assert_eq!(
            large.certificate_file,
            Some(CertificateFileInfo {
                limit_bytes: Some(1 << 20),
                ..CertificateFileInfo::default()
            })
        );
        assert_eq!(
            many.certificate_file,
            Some(CertificateFileInfo {
                count: Some(3),
                ..CertificateFileInfo::default()
            })
        );
        assert_eq!(
            denied.certificate_file,
            Some(CertificateFileInfo {
                io_error: Some(FileIoErrorTag::PermissionDenied),
                ..CertificateFileInfo::default()
            })
        );
        assert_eq!(empty.certificate_file, None);
    }

    #[test]
    fn a_file_io_error_reports_its_kind_and_path() {
        let path = PathBuf::from("/srv/shop.db");
        for (kind, tag) in [
            (std::io::ErrorKind::ResourceBusy, FileIoErrorTag::ResourceBusy),
            (std::io::ErrorKind::StorageFull, FileIoErrorTag::StorageFull),
            (std::io::ErrorKind::QuotaExceeded, FileIoErrorTag::StorageFull),
            (std::io::ErrorKind::IsADirectory, FileIoErrorTag::Other),
        ] {
            let info = info(
                DriverError::FileIo {
                    path: path.clone(),
                    kind,
                }
                .into(),
            );

            assert_eq!(info.code, "driver.file_io");
            assert_eq!(info.io_error, Some(tag), "{kind:?}");
            assert_eq!(info.path.as_deref(), Some("/srv/shop.db"));
        }
        assert_eq!(info(DriverError::FileNotFound { path }.into()).io_error, None);
    }

    #[test]
    fn a_wrapped_error_names_every_layer_and_the_innermost_decides() {
        let error = ConnectError::Driver(DriverError::FileNotFound {
            path: PathBuf::from("/srv/app.db"),
        });

        let info = info(error.into());

        assert_eq!(info.codes, ["connect.driver", "driver.file_not_found"]);
        assert_eq!(info.code, "driver.file_not_found");
        assert_eq!(
            info.path.as_deref(),
            Some(Path::new("/srv/app.db").display().to_string().as_str())
        );
    }

    #[test]
    fn tls_failures_remain_typed_across_the_connection_boundary() {
        for failure in [
            TlsFailure::ServerRequiresStrict,
            TlsFailure::ServerRefusedStrict,
            TlsFailure::NameMismatch,
        ] {
            let info = info(
                ConnectError::Driver(DriverError::Tls {
                    failure,
                    detail: String::new(),
                })
                .into(),
            );
            assert_eq!(info.code, "driver.tls");
            assert_eq!(info.tls_failure, Some(failure.into()));
        }
    }

    #[test]
    fn a_refused_filter_names_the_rule_the_app_words() {
        let error = OperationError::Browse(tablepro_core::browse::BrowseSqlError::Filter(
            tablepro_core::filter::BuildFilterError::UnknownColumn("ghost".to_owned()),
        ));

        let info = info(error.into());

        assert_eq!(
            info.codes,
            ["operation.browse", "browse.filter", "filter.unknown_column"]
        );
        assert_eq!(info.code, "filter.unknown_column");
    }

    #[test]
    fn a_config_error_carries_its_own_code() {
        let info = info(OperationError::Driver(DriverError::Config(ConfigError::RelativePath)).into());

        assert_eq!(
            info.codes,
            ["operation.driver", "driver.config", "config.relative_path"]
        );
    }

    #[test]
    fn a_changed_host_key_carries_the_facts_needed_for_an_explicit_recovery() {
        let known_hosts = PathBuf::from("/keys/known_hosts");
        for trust_allowed in [false, true] {
            let error = ConnectError::Driver(DriverError::from(TransportError::Ssh(SshFailure::HostKeyChanged {
                host: "[db.internal]:2222".to_owned(),
                algorithm: "ED25519".to_owned(),
                sha256_fingerprint: "SHA256:new-key".to_owned(),
                known_hosts: known_hosts.clone(),
                line: 7,
                trust_allowed,
            })));

            let info = info(error.into());

            assert_eq!(info.code, "ssh.host_key_changed");
            assert_eq!(
                info.host_key,
                Some(HostKeyFailure {
                    host: "[db.internal]:2222".to_owned(),
                    algorithm: "ED25519".to_owned(),
                    fingerprint: "SHA256:new-key".to_owned(),
                    known_hosts: known_hosts.display().to_string(),
                    line: 7,
                    trust_allowed,
                })
            );
        }
    }

    #[test]
    fn a_revoked_host_key_has_no_recovery_action() {
        let info = info(
            DriverError::from(TransportError::Ssh(SshFailure::HostKeyRevoked {
                host: "db.internal".to_owned(),
                detail: "revoked".to_owned(),
            }))
            .into(),
        );

        assert_eq!(info.code, "ssh.host_key_revoked");
        assert!(info.host_key.is_none());
    }

    #[test]
    fn the_server_s_words_come_through_as_they_came() {
        let mut diagnostics = ServerDiagnostics::new(
            Some(ServerCode::Sqlite {
                primary: 1,
                extended: 1,
            }),
            "no such table: nope",
        );
        diagnostics.position = Some(15);

        let info = info(DriverError::reported(diagnostics).into());

        let server = info.server.expect("the server's message");
        assert_eq!(info.code, "driver.server");
        assert_eq!(server.message, "no such table: nope");
        assert_eq!(server.code.as_deref(), Some("1"));
        assert_eq!(server.position, Some(15));
    }

    #[test]
    fn a_supabase_direct_host_is_worded_over_its_transport_failure() {
        let host = "db.abcdefghijklmnopqrst.supabase.co";
        let error = ConnectError::SupabaseDirectHost {
            host: host.to_owned(),
            source: Box::new(DriverError::Transport(TransportError::NameResolution {
                host: host.to_owned(),
                detail: "no address".to_owned(),
            })),
        };

        let info = info(error.into());

        assert_eq!(info.code, "connect.supabase_direct_host");
        assert_eq!(info.codes.last(), Some(&info.code));
        assert!(info.codes.iter().any(|code| code == "transport.name_resolution"));
        assert_eq!(info.category, Some(tablepro_core::ErrorCategory::Network.into()));
    }

    #[test]
    fn a_missing_database_names_it_where_the_server_s_words_go() {
        let error = ConnectError::Driver(DriverError::DatabaseNotFound {
            database: "shopp".to_owned(),
        });

        let info = info(error.into());

        assert_eq!(info.codes, ["connect.driver", "driver.database_not_found"]);
        assert_eq!(info.code, "driver.database_not_found");
        let server = info.server.expect("the database's name");
        assert_eq!(server.message, "shopp");
        assert_eq!((server.code, server.sqlstate, server.detail), (None, None, None));
        assert!(info.path.is_none());
    }

    #[test]
    fn an_account_error_keeps_its_code_and_a_refusal_the_server_s_own() {
        let limited = info(AccountError::DeviceLimitReached { devices: Vec::new() }.into());
        let refused = info(
            AccountError::Refused {
                status: 409,
                code: "offline_file_active".to_owned(),
                detail: "The device holds an offline file".to_owned(),
            }
            .into(),
        );

        assert_eq!(limited.codes, ["account.device_limit_reached"]);
        assert_eq!(limited.server, None);
        assert_eq!(refused.code, "account.refused");
        let server = refused.server.expect("the server's problem");
        assert_eq!(server.code.as_deref(), Some("offline_file_active"));
        assert_eq!(server.message, "The device holds an offline file");
        assert_eq!(CoreError::from(AccountError::SignInCanceled), CoreError::Cancelled);
    }

    #[test]
    fn a_step_up_error_carries_its_challenge_for_the_step_up_call() {
        let challenge = tablepro_account::StepUpChallenge {
            acr_values: vec![
                "urn:tablepro:acr:passkey".to_owned(),
                "urn:tablepro:acr:email-code".to_owned(),
            ],
            max_age_secs: Some(300),
        };

        let required = info(AccountError::StepUpRequired(challenge.clone()).into());
        let other = info(AccountError::StepUpOtherAccount.into());

        assert_eq!(required.code, "account.step_up_required");
        let carried = required.step_up.expect("the challenge");
        assert_eq!(carried.acr_values, challenge.acr_values);
        assert_eq!(carried.max_age_secs, Some(300));
        assert_eq!(tablepro_account::StepUpChallenge::from(carried), challenge);
        assert_eq!(other.code, "account.step_up_other_account");
        assert_eq!(other.step_up, None);
    }

    #[test]
    fn a_driver_error_carries_its_category_and_the_steps_past_it() {
        let lost = info(
            OperationError::Driver(DriverError::ConnectionLost {
                during: tablepro_core::LossPhase::Statement,
            })
            .into(),
        );
        let refused = info(ConnectError::Driver(DriverError::Auth { diagnostics: None }).into());

        assert_eq!(lost.category, Some(ErrorCategoryTag::ConnectionLost));
        assert_eq!(lost.recovery, [RecoveryTag::Retry, RecoveryTag::ShowDetails]);
        assert_eq!(refused.category, Some(ErrorCategoryTag::Authentication));
        assert_eq!(
            refused.recovery,
            [RecoveryTag::EditConnection, RecoveryTag::ShowDetails]
        );
    }

    #[test]
    fn an_error_outside_the_driver_has_no_category() {
        let info = info(AccountError::DeviceLimitReached { devices: Vec::new() }.into());

        assert_eq!(info.category, None);
        assert!(info.recovery.is_empty());
    }

    #[test]
    fn every_kind_of_cancel_is_a_cancel() {
        assert_eq!(CoreError::from(DriverError::Cancelled), CoreError::Cancelled);
        assert_eq!(CoreError::from(OperationError::Cancelled), CoreError::Cancelled);
        assert_eq!(
            CoreError::from(OperationError::Driver(DriverError::Cancelled)),
            CoreError::Cancelled
        );
        assert_eq!(CoreError::from(ConnectError::Cancelled), CoreError::Cancelled);
    }
}
