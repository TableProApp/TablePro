use futures::FutureExt;
use futures::future::BoxFuture;
use tablepro_core::{DatabaseDriver, DriverError, SafeModeLevel, TransportClass};
use tablepro_session::connect::StoreConnectionWrites;
use tablepro_session::registry::FileIdentity;
use tablepro_session::runtime::ProcessHold;
use tablepro_session::{ConnectError, ConnectIntent, ConnectSource, PendingSession, RequestTarget};
use tablepro_storage::{CredentialDemand, SavedConnection};
use tokio_util::sync::CancellationToken;

use super::file_location_dialog::FileCheck;
use super::session_window_command::{AttemptError, ConnectFailure, Connected, SessionWindowCommand};
use super::session_window_input::SessionWindowInput;
use super::{WindowState, connect_flow, file_display_name, resolve_file_identity, secret_retry};
use crate::services::secret_save_report::SecretSaveOutcome;
use crate::services::session_context::SessionContext;

/// The connection a message carries that its window will never adopt
/// now. It is closed rather than dropped, so the server sees it end.
pub(super) fn unadopted(message: SessionWindowInput) -> Option<PendingSession> {
    match message {
        SessionWindowInput::Command(command) => match *command {
            SessionWindowCommand::Attempt { result, .. } => result.ok().map(|connected| connected.pending),
        },
        _ => None,
    }
}

/// Throw away a connection nobody adopted, closing it under the close
/// deadline while the process stays alive for it.
pub(super) fn discard_pending(
    pending: PendingSession,
    tasks: &tablepro_session::runtime::Tasks,
    hold: &dyn ProcessHold,
) {
    crate::runtime::spawn_held(tasks, hold, async move {
        let report = pending.discard().await;
        tracing::debug!(?report, "closed a connection that was not adopted");
    });
}

/// The connect a source makes, off the GTK thread, once `check` finds
/// its file safe to open. Reading the keyring, asking for what it lacks
/// and connecting all happen there; only the outcome comes back.
pub(super) fn connect_work(
    state: &WindowState,
    source: &ConnectSource,
    check: FileCheck,
    demand: CredentialDemand,
    cancel: CancellationToken,
) -> BoxFuture<'static, Result<Connected, AttemptError>> {
    let connecting = connect_source(state, source, check.read_only(), demand, cancel.clone());
    check.guard(&state.services.tasks, cancel, connecting)
}

/// `read_only` opens it read-only whatever the source says.
fn connect_source(
    state: &WindowState,
    source: &ConnectSource,
    read_only: bool,
    demand: CredentialDemand,
    cancel: CancellationToken,
) -> BoxFuture<'static, Result<Connected, AttemptError>> {
    match source {
        ConnectSource::Saved(saved) => connect_saved(&state.context, saved, read_only, demand, cancel),
        ConnectSource::Intent(intent) => connect_intent(state, intent, read_only, cancel),
        ConnectSource::File(identity) => connect_file(&state.context, identity, read_only, cancel),
    }
}

pub(super) fn connect_saved(
    context: &SessionContext,
    saved: &SavedConnection,
    read_only: bool,
    demand: CredentialDemand,
    cancel: CancellationToken,
) -> BoxFuture<'static, Result<Connected, AttemptError>> {
    let connector = context.connector.clone();
    let interaction = context.attended();
    let saved = saved.clone();
    let mut opened = saved.clone();
    if read_only {
        opened.safe_mode = SafeModeLevel::ReadOnly;
    }
    let drivers = context.drivers.clone();
    let credentials = context.credentials_for(Some(&saved));
    let server_name_shown = crate::ui::connect_dialog::driver_shows_server_name(
        drivers
            .get(&saved.driver_id)
            .as_deref()
            .map(DatabaseDriver::capabilities),
        route(saved.ssh.as_ref().is_some_and(|ssh| ssh.enabled)),
    );
    async move {
        let connected = connect_flow::connect_saved(
            &opened,
            &drivers,
            &*credentials,
            &*connector,
            interaction,
            demand,
            cancel,
        )
        .await;
        match connected {
            Ok(login) => Ok(Connected {
                pending: login.pending,
                saved: Some(saved),
                secrets: SecretSaveOutcome::of_connection(login.asked_to_keep, &login.refused),
                session_only: login.session_only,
            }),
            Err(error) => Err(match attempt_error(&error, server_name_shown) {
                AttemptError::Failed(failure) => AttemptError::Failed(ConnectFailure {
                    reenter: secret_retry::refused_secret(&error, &saved),
                    ..failure
                }),
                cancelled => cancelled,
            }),
        }
    }
    .boxed()
}

/// A connection typed into the connect dialog, saved first when the
/// dialog asked for that.
fn connect_intent(
    state: &WindowState,
    intent: &ConnectIntent,
    read_only: bool,
    cancel: CancellationToken,
) -> BoxFuture<'static, Result<Connected, AttemptError>> {
    let context = &state.context;
    let connector = context.connector.clone();
    let interaction = context.attended();
    let mut request = intent.request.clone();
    if read_only {
        request.open_read_only();
    }
    let server_name_shown = match &request.target {
        RequestTarget::Network { ssh, .. } => crate::ui::connect_dialog::driver_shows_server_name(
            Some(request.driver.capabilities()),
            route(ssh.is_some()),
        ),
        RequestTarget::File(_) => false,
    };
    let Some(pending_save) = intent.pending_save.clone() else {
        return async move {
            connect_flow::connect_request(&*connector, request, interaction, cancel)
                .await
                .map(unsaved)
                .map_err(|error| attempt_error(&error, server_name_shown))
        }
        .boxed();
    };
    let asked_to_keep = pending_save.secrets.len();
    let secrets = context.secrets.clone();
    let writes = StoreConnectionWrites::new(
        state.services.storage.connections().clone(),
        state.services.tasks.clone(),
    );
    async move {
        let saving = connect_flow::connect_then_save(
            &*connector,
            request,
            interaction,
            cancel,
            &*secrets,
            &writes,
            pending_save,
        )
        .await;
        match saving {
            Ok((pending, report)) => Ok(Connected {
                pending,
                secrets: SecretSaveOutcome::of_connection(asked_to_keep, &report.secret_failures),
                session_only: report.secret_failures.iter().map(|(kind, _)| *kind).collect(),
                saved: Some(report.saved),
            }),
            Err(connect_flow::SubmitError::Connect(error)) => Err(attempt_error(&error, server_name_shown)),
            Err(connect_flow::SubmitError::Save(error)) => Err(AttemptError::Failed(ConnectFailure {
                heading: Some(crate::i18n::gettext("Could Not Save the Connection")),
                ..ConnectFailure::new(crate::ui::error_text::saved_connection_error_message(
                    &crate::services::saved_connection_error::SavedConnectionError::Storage(error),
                ))
            })),
        }
    }
    .boxed()
}

fn connect_file(
    context: &SessionContext,
    identity: &FileIdentity,
    read_only: bool,
    cancel: CancellationToken,
) -> BoxFuture<'static, Result<Connected, AttemptError>> {
    let connector = context.connector.clone();
    let interaction = context.attended();
    let drivers = context.drivers.clone();
    let identity = identity.clone();
    let path = resolve_file_identity::file_path(&identity);
    let header_len = drivers.file_header_len();
    // Which engine opens the file is in its first bytes, read off the
    // GTK thread.
    let reading = context
        .tasks
        .spawn_blocking_task(move || resolve_file_identity::read_header_blocking(&path, header_len));
    async move {
        let header = cancel
            .run_until_cancelled(reading)
            .await
            .ok_or(AttemptError::Cancelled)?
            .map_err(|failure| DriverError::Protocol(format!("reading the file stopped: {failure}")))
            .and_then(|read| read)
            .map_err(|error| attempt_error(&ConnectError::Driver(error), false))?;
        let request = resolve_file_identity::file_request(&identity, &drivers, &header, read_only)
            .map_err(|error| attempt_error(&error, false))?;
        connect_flow::connect_request(&*connector, request, interaction, cancel)
            .await
            .map(unsaved)
            .map_err(|error| attempt_error(&error, false))
    }
    .boxed()
}

pub(super) fn unsaved(pending: PendingSession) -> Connected {
    Connected {
        pending,
        saved: None,
        secrets: None,
        session_only: Vec::new(),
    }
}

fn route(tunnelled: bool) -> TransportClass {
    if tunnelled {
        TransportClass::SshForward
    } else {
        TransportClass::DirectTcp
    }
}

/// `server_name_shown` says whether the connect dialog shows the server
/// name row for this connection, so a remedy never opens a hidden row.
fn attempt_error(error: &ConnectError, server_name_shown: bool) -> AttemptError {
    match error {
        ConnectError::Cancelled => AttemptError::Cancelled,
        error => AttemptError::Failed(ConnectFailure {
            message: crate::ui::error_text::connect_error_message(error),
            remedy: crate::ui::error_text::connect_remedy(error, server_name_shown),
            reenter: None,
            missing_file: match error {
                ConnectError::Driver(DriverError::FileNotFound { path }) => Some(path.clone()),
                _ => None,
            },
            heading: None,
        }),
    }
}

/// What the connecting page, the tree and a failure's toast call a
/// connect: the connection, or the file.
pub(super) fn source_name(source: &ConnectSource) -> String {
    match source {
        ConnectSource::Saved(saved) => tablepro_storage::shown_name(&saved.name),
        ConnectSource::Intent(intent) => intent.request.metadata.name.clone(),
        ConnectSource::File(identity) => file_display_name(&identity.uri),
    }
}
