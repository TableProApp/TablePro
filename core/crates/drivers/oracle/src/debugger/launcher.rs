use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr};
use std::ops::RangeInclusive;
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use tablepro_core::debug::{ConnectBackFailure, DebugError, DebugNotice, DebugServerSession};
use tablepro_core::{DriverError, TransportKind};
use tokio_util::sync::CancellationToken;

use super::channel::{DebugChannel, LinkChannel};
use super::connect_back::{self, CONNECT_BLOCK, FirstTry, Preference};
use super::dbms_session::DbmsDebugSession;
use super::engine::Engine;
use super::entry_point::EntryPoint;
use super::invocation::{Arguments, Invocation, refuse_ambiguous};
use super::jdwp::{Accepted, JdwpParts, JdwpSession, Listener, start_failure};
use super::network;
use super::routine_call::RoutineCall;
use super::run::{Run, RunParts};
use super::support::{self, CALL_END_WAIT};
use super::unit::{Unit, quoted};
use crate::endpoint::OracleEndpoint;
use crate::errors::ends_connection;
use crate::server_output;

// How long the database gets to connect back.
const CONNECT_LIMIT: Duration = Duration::from_secs(15);

pub(super) struct Launch {
    pub(super) entry_point: EntryPoint,
    // Every overload of the entry point's subprogram, itself included.
    pub(super) overloads: Vec<EntryPoint>,
    pub(super) arguments: Arguments,
    pub(super) breakpoints: Vec<(Unit, u32)>,
    pub(super) preference: Preference,
    pub(super) debugger_host: String,
    pub(super) ports: RangeInclusive<u16>,
    pub(super) schema: Option<String>,
    pub(super) startup: Vec<String>,
}

pub(super) struct Launcher {
    pub(super) endpoint: Arc<OracleEndpoint>,
    pub(super) launch: Launch,
    pub(super) cancel: CancellationToken,
}

// Why JDWP did not start, on which port, and whether the target has to be opened again.
struct JdwpFailure {
    reason: ConnectBackFailure,
    port: Option<u16>,
    target_is_gone: bool,
}

enum StartError {
    Jdwp(JdwpFailure),
    Final(DebugError),
}

impl From<DebugError> for StartError {
    fn from(error: DebugError) -> Self {
        Self::Final(error)
    }
}

fn cancelled() -> DebugError {
    DebugError::Driver(DriverError::Cancelled)
}

impl Launcher {
    // Two sessions either way: JDWP's target and one that reads the source, or DBMS_DEBUG's target and its supervisor.
    // A start that fails or is cancelled ends the target as a stop does.
    pub(super) async fn start(self) -> Result<Arc<dyn Engine>, DebugError> {
        let first = self.launch.preference.first_try(&self.launch.debugger_host);
        if first == FirstTry::NoDebuggerHost {
            return Err(DebugError::ConnectBack(ConnectBackFailure::NoDebuggerHost));
        }
        refuse_ambiguous(&self.launch.entry_point, &self.launch.arguments, &self.launch.overloads)?;
        let invocation = Invocation::of(&self.launch.entry_point, &self.launch.arguments)?;
        let helper = self.open().await?;
        let mut target = self.open_target().await?;
        let notice = match first {
            FirstTry::DbmsDebug(reason) => DebugNotice::UsingServerSessions { reason },
            FirstTry::Jdwp | FirstTry::NoDebuggerHost => {
                match self.start_jdwp(&invocation, target.clone(), helper.clone()).await {
                    Ok(session) => return Ok(session),
                    Err(StartError::Final(error)) => return Err(error),
                    Err(StartError::Jdwp(failure)) => {
                        if !self.launch.preference.falls_back(&failure.reason) {
                            return Err(DebugError::ConnectBack(failure.reason));
                        }
                        tracing::info!(
                            code = failure.reason.code(),
                            "the server did not connect back, using DBMS_DEBUG"
                        );
                        if failure.target_is_gone {
                            target = self.open_target().await?;
                        }
                        DebugNotice::FellBack {
                            failure: failure.reason,
                            host: self.launch.debugger_host.clone(),
                            port: failure.port,
                        }
                    }
                }
            }
        };
        let identity = support::session_identity(target.as_ref()).await;
        let run = self.run(&invocation, target, identity, notice);
        let starting = DbmsDebugSession::start(run, helper, &self.launch.breakpoints);
        // The routine has not run, so a session that is dropped here has nothing to roll back.
        tokio::select! {
            biased;
            () = self.cancel.cancelled() => Err(cancelled()),
            session = starting => Ok(session?),
        }
    }

    fn run(
        &self,
        invocation: &Invocation,
        target: Arc<dyn DebugChannel>,
        identity: Option<DebugServerSession>,
        notice: DebugNotice,
    ) -> Run {
        Run::new(RunParts {
            target,
            entry_point: self.launch.entry_point.clone(),
            invocation: invocation.clone(),
            identity,
            notices: vec![notice],
            call_end_wait: CALL_END_WAIT,
        })
    }

    async fn open(&self) -> Result<Arc<dyn DebugChannel>, DebugError> {
        let link = self.endpoint.open_workspace(&self.cancel).await?;
        let channel = Arc::new(LinkChannel::new(link));
        tokio::select! {
            biased;
            () = self.cancel.cancelled() => return Err(cancelled()),
            started = self.run_startup(&*channel) => started?,
        }
        Ok(channel)
    }

    // One the server refuses does not keep the person from debugging, as it does not keep them from connecting.
    async fn run_startup(&self, channel: &dyn DebugChannel) -> Result<(), DebugError> {
        for statement in &self.launch.startup {
            if let Err(error) = channel.execute(statement, &[]).await {
                let error = DebugError::from(error);
                match &error {
                    DebugError::Driver(cause) if ends_connection(cause) => return Err(error),
                    _ => tracing::warn!(%error, "a startup statement failed on a debug session"),
                }
            }
        }
        Ok(())
    }

    async fn open_target(&self) -> Result<Arc<dyn DebugChannel>, DebugError> {
        let target = self.open().await?;
        let set_up = async {
            target.execute(server_output::ENABLE_SQL, &[]).await?;
            if let Some(schema) = &self.launch.schema {
                let set_schema = format!("ALTER SESSION SET CURRENT_SCHEMA = {}", quoted(schema));
                target.execute(&set_schema, &[]).await?;
            }
            Ok::<_, DebugError>(())
        };
        tokio::select! {
            biased;
            () = self.cancel.cancelled() => return Err(cancelled()),
            set_up = set_up => set_up?,
        }
        Ok(target)
    }

    async fn listen(&self) -> Option<Listener> {
        let database = self.endpoint.transport().service_endpoint();
        let mut allowed: HashSet<IpAddr> = network::addresses(database.host()).await;
        let bind = match self.endpoint.transport().kind() {
            TransportKind::DirectTcp => {
                network::bind_for(&self.launch.debugger_host, database.host(), database.port()).await
            }
            // What a person forwards back through a tunnel of their own arrives from this computer.
            TransportKind::SshForward { .. } | TransportKind::LocalSocket { .. } => {
                allowed.insert(IpAddr::V4(Ipv4Addr::LOCALHOST));
                network::bind_for(&self.launch.debugger_host, "127.0.0.1", database.port()).await
            }
        };
        Listener::open(self.launch.ports.clone(), bind, allowed).await
    }

    async fn start_jdwp(
        &self,
        invocation: &Invocation,
        target: Arc<dyn DebugChannel>,
        helper: Arc<dyn DebugChannel>,
    ) -> Result<Arc<JdwpSession>, StartError> {
        let failed = |reason, port, target_is_gone| {
            StartError::Jdwp(JdwpFailure {
                reason,
                port,
                target_is_gone,
            })
        };
        let listener = self
            .listen()
            .await
            .ok_or_else(|| failed(ConnectBackFailure::NoFreePort, None, false))?;
        let port = listener.port();
        let identity = support::session_identity(target.as_ref()).await;
        let binds = [self.launch.debugger_host.clone(), port.to_string()];
        let dialing = target.clone();
        let connect_call = RoutineCall::start(async move { dialing.execute(CONNECT_BLOCK, &binds).await });
        let accepted = self.accept(listener, &connect_call, target.as_ref()).await?;
        let notice = DebugNotice::ConnectedBack {
            host: self.launch.debugger_host.clone(),
            port,
        };
        let opened = JdwpSession::open(JdwpParts {
            run: self.run(invocation, target, identity, notice),
            accepted,
            helper,
            connect_call,
        });
        let session = opened
            .await
            .map_err(|error| failed(start_failure(error), Some(port), true))?;
        let started = tokio::select! {
            biased;
            () = self.cancel.cancelled() => Err(None),
            started = session.start(&self.launch.breakpoints) => started.map_err(Some),
        };
        let Err(error) = started else {
            return Ok(session);
        };
        session.stop().await;
        Err(match error {
            Some(error) => failed(start_failure(error), Some(port), true),
            None => cancelled().into(),
        })
    }

    async fn accept(
        &self,
        listener: Listener,
        connect_call: &RoutineCall<()>,
        target: &dyn DebugChannel,
    ) -> Result<Accepted, StartError> {
        let port = Some(listener.port());
        let rejected = listener.rejected();
        // A refused CONNECT_TCP ends the wait at once. One that hangs on a host nobody answers at is cut at the limit.
        tokio::select! {
            biased;
            () = self.cancel.cancelled() => {
                target.close();
                return Err(cancelled().into());
            }
            accepted = listener.accept() => return Ok(accepted),
            _ = connect_call.ended() => {}
            () = tokio::time::sleep(CONNECT_LIMIT) => {}
        }
        let refusal = connect_call.ends_within(Duration::from_secs(1)).await;
        let still_dials = refusal.is_none();
        if still_dials {
            // It waits on the network, and closing its connection is the only way to end that.
            target.close();
            let _ = connect_call.ends_within(Duration::from_secs(5)).await;
        }
        let rejected = rejected.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let is_lost = matches!(&refusal, Some(Err(error)) if error.number.is_none());
        let reason = match refusal {
            _ if !rejected.is_empty() => ConnectBackFailure::UnexpectedPeer { addresses: rejected },
            Some(Err(error)) if error.number.is_none() => return Err(DebugError::from(error).into()),
            Some(Err(error)) => connect_back::failure(&error.message),
            Some(Ok(())) => ConnectBackFailure::HandshakeFailed,
            None => ConnectBackFailure::TimedOut,
        };
        Err(StartError::Jdwp(JdwpFailure {
            reason,
            port,
            target_is_gone: still_dials || is_lost,
        }))
    }
}
