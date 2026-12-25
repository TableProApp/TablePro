use std::path::Path;

use tablepro_process::ProgramError;
use tablepro_terminal::{CliPrepareError, CliRefusal, CredentialError, SessionError};

use super::super::TerminalFailureInfo;
use crate::error::{CoreError, ErrorInfo};
use crate::library::TlsModeTag;

pub(in crate::terminal) fn session_closed() -> CoreError {
    CoreError::failed("ffi.session_closed", "the session was closed")
}

pub(super) fn relay_failed(error: &std::io::Error) -> CoreError {
    CoreError::failed(
        "relay.bind_failed",
        format!("the client's relay to the server could not listen: {error}"),
    )
}

pub(super) fn no_client() -> CoreError {
    CoreError::failed("terminal.no_client", "the connection has no client the terminal opens")
}

fn failure(codes: &[&str], message: String, path: Option<&Path>, detail: TerminalFailureInfo) -> CoreError {
    let info = ErrorInfo {
        path: path.map(|path| path.to_string_lossy().into_owned()),
        terminal: (detail != TerminalFailureInfo::default()).then_some(detail),
        ..ErrorInfo::plain(codes, message)
    };
    CoreError::Failed { info: Box::new(info) }
}

pub(in crate::terminal) fn session_error(error: SessionError) -> CoreError {
    let mut codes = vec![error.code()];
    codes.extend(error.cause_code());
    let limit_bytes = match &error {
        SessionError::PasteTooLarge { limit, .. } | SessionError::InputFull { limit, .. } => {
            Some(u64::try_from(*limit).unwrap_or(u64::MAX))
        }
        _ => None,
    };
    let path = match &error {
        SessionError::NoShell(error) => program_path(error),
        SessionError::CredentialsFailed(error) => credential_path(error),
        _ => None,
    };
    let detail = TerminalFailureInfo {
        limit_bytes,
        ..TerminalFailureInfo::default()
    };
    failure(&codes, error.to_string(), path, detail)
}

pub(super) fn refusal(refusal: &CliRefusal) -> CoreError {
    let mut detail = TerminalFailureInfo::default();
    let mut path = None;
    match refusal {
        CliRefusal::ControlCharacter { field }
        | CliRefusal::MissingField { field }
        | CliRefusal::NotAbsolute { field } => {
            detail.field = Some((*field).into());
        }
        CliRefusal::MissingFile { path: file } => path = Some(file.as_path()),
        CliRefusal::TlsModeUnsupported { client, mode } => {
            detail.client = Some((*client).into());
            detail.tls_mode = Some(TlsModeTag::from(*mode));
        }
        CliRefusal::ServerNameUnsupported { client }
        | CliRefusal::HostListUnsupported { client }
        | CliRefusal::ClientIdentityUnsupported { client }
        | CliRefusal::CaFileUnsupported { client }
        | CliRefusal::HostsNotRelayed { client }
        | CliRefusal::HostUnsupported { client }
        | CliRefusal::FileModeUnsupported { client } => {
            detail.client = Some((*client).into());
        }
        CliRefusal::TrustRootsMissing { mode } => detail.tls_mode = Some(TlsModeTag::from(*mode)),
        CliRefusal::RouteUnsupported { .. } | CliRefusal::NoNativePort { .. } => {}
    }
    failure(&[refusal.code()], refusal.to_string(), path, detail)
}

pub(super) fn prepare_error(error: &CliPrepareError) -> CoreError {
    match error {
        CliPrepareError::Refused(refused) => refusal(refused),
        CliPrepareError::Program(error) => program_error(error),
        CliPrepareError::Credentials(error) => credential_error(error),
    }
}

pub(super) fn program_error(error: &ProgramError) -> CoreError {
    failure(
        &[error.code()],
        error.to_string(),
        program_path(error),
        TerminalFailureInfo::default(),
    )
}

pub(super) fn credential_error(error: &CredentialError) -> CoreError {
    failure(
        &[error.code()],
        error.to_string(),
        credential_path(error),
        TerminalFailureInfo::default(),
    )
}

fn program_path(error: &ProgramError) -> Option<&Path> {
    match error {
        ProgramError::NotAbsolute { path } | ProgramError::NotExecutable { path } => Some(path),
        ProgramError::NotFound(_) => None,
    }
}

fn credential_path(error: &CredentialError) -> Option<&Path> {
    match error {
        CredentialError::NotAbsolute { path }
        | CredentialError::NotADirectory { path }
        | CredentialError::OtherOwner { path }
        | CredentialError::OpenToOthers { path }
        | CredentialError::Io { path, .. } => Some(path),
        CredentialError::InvalidName { .. } => None,
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::TlsMode;
    use tablepro_terminal::CliClient;

    use super::super::super::TerminalCliClient;
    use super::*;

    #[test]
    fn a_refusal_about_a_tls_mode_names_the_mode() {
        let detail = |refused: CliRefusal| match refusal(&refused) {
            CoreError::Failed { info } => info.terminal,
            CoreError::Cancelled => panic!("cancelled"),
        };

        let unsupported = detail(CliRefusal::TlsModeUnsupported {
            client: CliClient::MariaDb,
            mode: TlsMode::Prefer,
        });
        let missing = detail(CliRefusal::TrustRootsMissing {
            mode: TlsMode::VerifyCa,
        });

        assert_eq!(
            unsupported,
            Some(TerminalFailureInfo {
                client: Some(TerminalCliClient::MariaDb),
                tls_mode: Some(TlsModeTag::Prefer),
                ..TerminalFailureInfo::default()
            })
        );
        assert_eq!(
            missing,
            Some(TerminalFailureInfo {
                tls_mode: Some(TlsModeTag::VerifyCa),
                ..TerminalFailureInfo::default()
            })
        );
    }
}
