//! Debugging a PL/SQL routine, over DBMS_DEBUG_JDWP or DBMS_DEBUG.

mod breakpoint_holds;
mod catalog;
mod channel;
mod connect_back;
mod dbms_session;
mod dbms_statements;
mod declaration_scan;
mod engine;
mod entry_point;
mod invocation;
mod jdwp;
mod launcher;
mod network;
mod notices;
mod payload;
mod routine_call;
mod run;
#[cfg(test)]
mod scripted_channel;
mod session;
mod support;
mod unit;

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use tablepro_core::debug::{
    DebugError, DebugOption, DebugOptionKind, DebugOptionRule, DebugPlan, DebugPreparation, DebugPreparationReason,
    DebugPrivilege, DebugRequest, DebugSession, DebugTarget, DebugUnitKind, RoutineDebugger,
};
use tablepro_core::meta::ObjectKind;
use tablepro_core::{CallOptions, DriverError, ReadOnlyRefusal, TransportKind};
use tokio_util::sync::CancellationToken;

use self::catalog::Readiness;
use self::connect_back::{DEFAULT_PORTS, Preference};
use self::entry_point::EntryPoint;
use self::launcher::{Launch, Launcher};
use self::session::RoutineSession;
use self::unit::{Unit, has_subprograms};
use crate::connection::OracleConnection;

enum Prepared {
    Refused(DebugPrivilege),
    Unreadable,
    Found(Readiness, Vec<EntryPoint>),
}

impl OracleConnection {
    // The server calls back over plain TCP, whatever protects the connection itself, so only a person may choose that.
    async fn is_encrypted(&self, options: CallOptions) -> bool {
        self.endpoint().always_encrypts()
            || self
                .read(options, |session, _| catalog::is_encrypted(session))
                .await
                .unwrap_or(true)
    }

    async fn default_debugger_host(&self, options: CallOptions) -> String {
        let transport = self.endpoint().transport();
        // Through a tunnel the server sees another computer, so only a person knows an address it can reach.
        if transport.kind() != TransportKind::DirectTcp {
            return String::new();
        }
        if self.is_encrypted(options).await {
            return String::new();
        }
        let server = transport.service_endpoint();
        network::address_toward(server.host(), server.port())
            .await
            .map(|address| address.to_string())
            .unwrap_or_default()
    }

    async fn debug_options(&self, options: CallOptions) -> Vec<DebugOption> {
        let needs_host = || DebugOptionRule {
            option: Preference::OPTION,
            values: vec![Preference::Automatic.value(), Preference::Jdwp.value()],
        };
        vec![
            DebugOption {
                id: Preference::OPTION,
                kind: DebugOptionKind::Choice(Preference::ALL.map(Preference::value).to_vec()),
                default_value: Preference::Automatic.value().to_owned(),
                shown_when: None,
            },
            DebugOption {
                id: Preference::HOST_OPTION,
                kind: DebugOptionKind::Text,
                default_value: self.default_debugger_host(options).await,
                shown_when: Some(needs_host()),
            },
            DebugOption {
                id: Preference::PORTS_OPTION,
                kind: DebugOptionKind::Text,
                default_value: DEFAULT_PORTS.to_owned(),
                shown_when: Some(needs_host()),
            },
        ]
    }

    async fn launch_of(&self, request: DebugRequest, options: CallOptions) -> Result<Launch, DebugError> {
        let unreadable = || DebugError::UnitUnreadable {
            name: request.entry_point.clone(),
        };
        let entry = EntryPoint::named_by(&request.entry_point).ok_or_else(unreadable)?;
        let value = |option: &str| request.option_values.get(option).map(|value| value.trim());
        let preference = value(Preference::OPTION)
            .and_then(Preference::from_value)
            .unwrap_or(Preference::Automatic);
        let ports = value(Preference::PORTS_OPTION)
            .filter(|ports| !ports.is_empty())
            .unwrap_or(DEFAULT_PORTS);
        let ports = connect_back::ports(ports).ok_or_else(|| DebugError::InvalidPorts { text: ports.to_owned() })?;
        let debugger_host = match value(Preference::HOST_OPTION) {
            Some(host) => host.to_owned(),
            None => self.default_debugger_host(options.clone()).await,
        };
        let breakpoints = request
            .breakpoints
            .iter()
            .filter_map(|breakpoint| Some((Unit::from_identity(&breakpoint.unit_identity)?, breakpoint.line)))
            .collect();
        let unit = entry.unit.clone();
        let (server_major, readiness, entry_points) = self
            .read(options, move |session, _| {
                Ok((
                    session.version()?.major,
                    catalog::readiness(session, &unit)?,
                    catalog::entry_points(session, &unit)?,
                ))
            })
            .await?;
        let overloads: Vec<EntryPoint> = entry_points
            .into_iter()
            .filter(|found| found.entry.subprogram == entry.subprogram)
            .collect();
        let entry_point = overloads
            .iter()
            .find(|found| found.identity() == request.entry_point)
            .filter(|_| readiness != Readiness::NeedsDebugCompile)
            .cloned()
            .ok_or_else(|| {
                let name = entry.subprogram.clone();
                match overloads.is_empty() {
                    true => DebugError::NoEntryPoints { name },
                    false => DebugError::PlanOutdated { name },
                }
            })?;
        Ok(Launch {
            entry_point,
            overloads,
            arguments: request
                .arguments
                .into_iter()
                .map(|argument| (argument.parameter, argument.value))
                .collect(),
            server_major,
            breakpoints,
            preference,
            debugger_host,
            ports,
            schema: self.server().owner(request.schema.as_deref()),
            startup: request.startup,
        })
    }
}

#[async_trait]
impl RoutineDebugger for OracleConnection {
    fn debug_target(&self, schema: Option<&str>, name: &str, kind: ObjectKind) -> Option<DebugTarget> {
        let kind = match kind {
            ObjectKind::Procedure => DebugUnitKind::Procedure,
            ObjectKind::Function => DebugUnitKind::Function,
            _ => return None,
        };
        Some(Unit::new(self.server().owner(schema), name, kind).target())
    }

    async fn debug_targets(&self, schema: Option<&str>, options: CallOptions) -> Result<Vec<DebugTarget>, DebugError> {
        let owner = self.server().owner(schema);
        Ok(self
            .read(options, move |session, _| catalog::targets(session, &owner))
            .await?)
    }

    async fn prepare_debug(&self, target: &DebugTarget, options: CallOptions) -> Result<DebugPlan, DebugError> {
        let unreadable = || DebugError::UnitUnreadable {
            name: target.name.clone(),
        };
        let unit = Unit::from_identity(&target.identity).ok_or_else(unreadable)?;
        let asked = unit.clone();
        let prepared = self
            .read(options.clone(), move |session, _| {
                if let Some(missing) = catalog::missing_privilege(session, &asked)? {
                    return Ok(Prepared::Refused(missing));
                }
                Ok(match catalog::readiness(session, &asked)? {
                    Readiness::NotVisible => Prepared::Unreadable,
                    readiness => Prepared::Found(readiness, catalog::entry_points(session, &asked)?),
                })
            })
            .await?;
        let (readiness, entry_points) = match prepared {
            Prepared::Refused(privilege) => {
                return Err(DebugError::PrivilegeMissing {
                    privilege,
                    message: None,
                });
            }
            Prepared::Unreadable => return Err(unreadable()),
            Prepared::Found(readiness, entry_points) => (readiness, entry_points),
        };
        if entry_points.is_empty() {
            return Err(DebugError::NoEntryPoints {
                name: target.name.clone(),
            });
        }
        Ok(DebugPlan {
            target: target.clone(),
            entry_points: entry_points.iter().map(EntryPoint::described).collect(),
            may_write: true,
            commits_when_finished: true,
            preparation: (readiness == Readiness::NeedsDebugCompile).then(|| DebugPreparation {
                reason: DebugPreparationReason::CompileForDebug {
                    name: target.name.clone(),
                    resets_package_state: has_subprograms(unit.kind),
                },
                statements: vec![unit.compile_for_debug()],
            }),
            options: self.debug_options(options).await,
        })
    }

    async fn start_debug(
        &self,
        request: DebugRequest,
        cancel: CancellationToken,
    ) -> Result<Arc<dyn DebugSession>, DebugError> {
        // A session that only reads is the client's own rule here, and nothing on the server would keep it.
        if self.is_read_only() {
            return Err(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard).into());
        }
        let launch = self.launch_of(request, CallOptions::new(None, cancel.clone())).await?;
        let cancel = cancel.child_token();
        let _cancelled_when_dropped = cancel.clone().drop_guard();
        let launcher = Launcher {
            endpoint: self.endpoint().clone(),
            launch,
            cancel,
            opened: Mutex::default(),
        };
        // On a task of its own, so that a caller that went away does not leave a target half started.
        let starting = tokio::spawn(async move { launcher.start().await.map(RoutineSession::new) });
        match starting.await {
            Ok(session) => Ok(Arc::new(session?)),
            Err(error) => Err(DriverError::Protocol(format!("the start stopped: {error}")).into()),
        }
    }
}
