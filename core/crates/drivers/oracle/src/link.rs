use std::sync::Arc;
use std::time::Duration;

use oracledb::{Connection, Error};
use tablepro_core::{ConnectionWarning, DriverError, LossPhase};

use crate::decode::RegionNames;
use crate::errors::{ends_connection, map_error, password_expiry};
use crate::relay::Relay;
use crate::session::Session;
use crate::stop::StopGate;

const CLOSED: DriverError = DriverError::ConnectionLost {
    during: LossPhase::Idle,
};

const LOGOFF_WAIT: Duration = Duration::from_secs(5);

// One logged-in connection. The crate's calls block, so each runs on the blocking pool.
pub(crate) struct OracleLink {
    client: Option<Arc<Connection>>,
    relay: Option<Arc<Relay>>,
    regions: Arc<RegionNames>,
    login_warning: Option<ConnectionWarning>,
}

impl OracleLink {
    pub(crate) fn new(client: Connection, relay: Arc<Relay>, regions: Arc<RegionNames>) -> Self {
        // Later statements put their own warnings in its place.
        let login_warning = client.last_warning().ok().flatten();
        Self {
            login_warning: login_warning.as_deref().and_then(password_expiry),
            client: Some(Arc::new(client)),
            relay: Some(relay),
            regions,
        }
    }

    pub(crate) fn login_warning(&self) -> Option<ConnectionWarning> {
        self.login_warning
    }

    // Dropping the future leaves the call running until the link is dropped, which closes its socket.
    pub(crate) async fn call<T, F>(&self, work: F) -> Result<T, DriverError>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> Result<T, DriverError> + Send + 'static,
    {
        let client = self.client.clone().ok_or(CLOSED)?;
        let outcome = tokio::task::spawn_blocking(move || work(&client))
            .await
            .map_err(|error| DriverError::Protocol(format!("the call stopped: {error}")))?;
        outcome.map_err(|error| self.explain(error))
    }

    pub(crate) async fn execute(&self, sql: impl Into<String>) -> Result<(), DriverError> {
        let sql = sql.into();
        self.call(move |client| run(client.execute(&sql, &[]).map(drop))).await
    }

    pub(crate) async fn roll_back(&self) -> Result<(), DriverError> {
        self.call(|client| run(client.rollback())).await
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.relay.as_ref().is_none_or(|relay| relay.is_closed())
    }

    pub(crate) fn failure(&self) -> Option<DriverError> {
        self.relay
            .as_ref()
            .and_then(|relay| relay.take_failure())
            .filter(|failure| !matches!(failure, DriverError::ConnectionLost { .. }))
    }

    // What one call stops its statement through.
    pub(crate) fn gate(&self) -> Result<StopGate, DriverError> {
        self.relay.clone().map(StopGate::new).ok_or(CLOSED)
    }

    pub(crate) async fn work<T, W>(&self, gate: Arc<StopGate>, work: W) -> Result<T, DriverError>
    where
        T: Send + 'static,
        W: FnOnce(&Session<'_>) -> Result<T, DriverError> + Send + 'static,
    {
        let regions = self.regions.clone();
        self.call(move |client| work(&Session::new(client, &gate, &regions)))
            .await
    }

    pub(crate) async fn ping(&self) -> Result<(), DriverError> {
        self.call(|client| run(client.ping())).await
    }

    // Ends the connection under whatever runs on it.
    #[cfg(feature = "debugger")]
    pub(crate) fn sever(&self) {
        if let Some(relay) = &self.relay {
            relay.sever();
        }
    }

    fn explain(&self, error: DriverError) -> DriverError {
        if !ends_connection(&error) {
            return error;
        }
        let failure = self.relay.as_ref().and_then(|relay| relay.take_failure());
        explained(error, failure)
    }
}

// The relay knows why the connection ended, and only the session whether a COMMIT was on its way.
fn explained(error: DriverError, failure: Option<DriverError>) -> DriverError {
    match (error, failure) {
        (DriverError::CommitOutcomeUnknown { token, .. }, Some(failure)) => DriverError::CommitOutcomeUnknown {
            token,
            source: Box::new(failure),
        },
        (error, failure) => failure.unwrap_or(error),
    }
}

impl Drop for OracleLink {
    // The crate logs off as its connection drops, which blocks, and a dead server never answers.
    fn drop(&mut self) {
        let (client, relay) = (self.client.take(), self.relay.take());
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            if let Some(relay) = relay {
                relay.sever();
            }
            return;
        };
        let logging_off = runtime.spawn_blocking(move || drop(client));
        runtime.spawn(async move {
            let _ = tokio::time::timeout(LOGOFF_WAIT, logging_off).await;
            if let Some(relay) = relay {
                relay.sever();
            }
        });
    }
}

pub(crate) fn run<T>(outcome: Result<T, Error>) -> Result<T, DriverError> {
    outcome.map_err(|error| map_error(&error))
}
