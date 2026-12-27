use std::collections::HashMap;
use std::sync::Arc;

use tablepro_core::Connection;
use tablepro_core::debug::{
    DebugArgument, DebugArgumentValue, DebugBreakpoint, DebugCommand, DebugOptionKind, DebugParameterMode, DebugPlan,
    DebugPreparation, DebugPreparationReason, DebugRequest, DebugTarget, DebugUnit, DebugUnitKind, RoutineDebugger,
};
use tablepro_core::meta::ObjectKind;

use super::debug_error::EngineDebugError;
use super::debug_session::EngineDebugSession;
use super::session::EngineSession;
use crate::cancel_token::{CancelToken, token};
use crate::catalog::ObjectKindTag;
use crate::error::CoreError;
use crate::runtime::on_runtime;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum EngineDebugUnitKind {
    Procedure,
    Function,
    Package,
    PackageBody,
    Trigger,
    Type,
    TypeBody,
}

// `identity` is the engine's own name for the unit, which the app only hands back.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineDebugUnit {
    pub identity: String,
    pub schema: Option<String>,
    pub name: String,
    pub kind: EngineDebugUnitKind,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineDebugPlan {
    pub target: EngineDebugUnit,
    pub entry_points: Vec<EngineDebugEntryPoint>,
    pub may_write: bool,
    // Whether the routine's changes are committed once it runs to its end. A stop always rolls them back.
    pub commits_when_finished: bool,
    pub preparation: Option<EngineDebugPreparation>,
    pub options: Vec<EngineDebugOption>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineDebugEntryPoint {
    pub identity: String,
    pub signature: String,
    pub parameters: Vec<EngineDebugParameter>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineDebugParameter {
    pub name: String,
    pub type_name: String,
    pub mode: EngineDebugParameterMode,
    pub has_default: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum EngineDebugParameterMode {
    Input,
    Output,
    InputOutput,
    Variadic,
}

// Statements to run, once the person agrees, before a session can start. They commit, so they go to a session of their
// own and never to the person's.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineDebugPreparation {
    pub reason: EngineDebugPreparationReason,
    pub statements: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum EngineDebugPreparationReason {
    // With `resets_package_state`, other sessions lose the state they had in the package.
    CompileForDebug { name: String, resets_package_state: bool },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineDebugOption {
    pub id: String,
    // Empty where the person types the value.
    pub choices: Vec<String>,
    pub default_value: String,
    pub shown_when: Option<EngineDebugOptionRule>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineDebugOptionRule {
    pub option: String,
    pub values: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineDebugRequest {
    pub entry_point: String,
    pub arguments: Vec<EngineDebugArgument>,
    pub breakpoints: Vec<EngineDebugBreakpoint>,
    // By `EngineDebugOption.id`. One left out takes its default.
    pub option_values: HashMap<String, String>,
    // Where an unqualified name resolves while the routine runs. None is the login's own schema.
    pub schema: Option<String>,
    // Run on both sessions the debugger opens, before anything else.
    #[uniffi(default = [])]
    pub startup: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineDebugArgument {
    pub parameter: String,
    pub value: EngineDebugArgumentValue,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum EngineDebugArgumentValue {
    Text { text: String },
    Null,
    Default,
}

// `line` counts from 1 in what `EngineDebugSession::source` returns for the unit.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineDebugBreakpoint {
    pub unit_identity: String,
    pub line: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum EngineDebugCommand {
    Continue,
    StepOver,
    StepInto,
    StepOut,
}

#[uniffi::export]
impl EngineSession {
    // False for an engine with no debugger, and in a library built without the `debugger` feature.
    pub fn debugs_routines(&self) -> bool {
        self.shared.connection.routine_debugger().is_some()
    }

    // Asks the server nothing. None for what cannot be debugged.
    pub fn debug_target(&self, schema: Option<String>, name: String, kind: ObjectKindTag) -> Option<EngineDebugUnit> {
        let kind = match kind {
            ObjectKindTag::Procedure => ObjectKind::Procedure,
            ObjectKindTag::Function => ObjectKind::Function,
            ObjectKindTag::Trigger => ObjectKind::Trigger,
            _ => return None,
        };
        let debugger = self.shared.connection.routine_debugger()?;
        debugger
            .debug_target(schema.as_deref(), &name, kind)
            .map(EngineDebugUnit::from)
    }

    pub async fn debug_targets(
        &self,
        schema: Option<String>,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Vec<EngineDebugUnit>, EngineDebugError> {
        self.on_catalog(cancel, |connection, options| async move {
            let targets = debugger(&*connection)?.debug_targets(schema.as_deref(), options).await;
            Ok(targets.map(|targets| targets.into_iter().map(EngineDebugUnit::from).collect()))
        })
        .await?
        .map_err(EngineDebugError::from)
    }

    pub async fn prepare_debug(
        &self,
        target: EngineDebugUnit,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<EngineDebugPlan, EngineDebugError> {
        self.on_catalog(cancel, |connection, options| async move {
            let plan = debugger(&*connection)?.prepare_debug(&target.into(), options).await;
            Ok(plan.map(EngineDebugPlan::from))
        })
        .await?
        .map_err(EngineDebugError::from)
    }

    // The debug session has two connections of its own, apart from this one's, and closes them when it ends. A cancelled
    // start ends what it began first.
    pub async fn start_debug(
        &self,
        request: EngineDebugRequest,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Arc<EngineDebugSession>, EngineDebugError> {
        let shared = self.shared.clone();
        let cancel = token(cancel);
        let tasks = self.tasks.clone();
        on_runtime(&self.tasks, async move {
            let started = debugger(&*shared.connection)?.start_debug(request.into(), cancel).await;
            Ok(started.map(|session| Arc::new(EngineDebugSession::new(session, tasks))))
        })
        .await?
        .map_err(EngineDebugError::from)
    }
}

fn debugger(connection: &dyn Connection) -> Result<&dyn RoutineDebugger, CoreError> {
    connection
        .routine_debugger()
        .ok_or_else(|| CoreError::failed("engine.no_debugger", "the engine debugs no routines in this library"))
}

impl From<DebugUnitKind> for EngineDebugUnitKind {
    fn from(kind: DebugUnitKind) -> Self {
        match kind {
            DebugUnitKind::Procedure => Self::Procedure,
            DebugUnitKind::Function => Self::Function,
            DebugUnitKind::Package => Self::Package,
            DebugUnitKind::PackageBody => Self::PackageBody,
            DebugUnitKind::Trigger => Self::Trigger,
            DebugUnitKind::Type => Self::Type,
            DebugUnitKind::TypeBody => Self::TypeBody,
        }
    }
}

impl From<EngineDebugUnitKind> for DebugUnitKind {
    fn from(kind: EngineDebugUnitKind) -> Self {
        match kind {
            EngineDebugUnitKind::Procedure => Self::Procedure,
            EngineDebugUnitKind::Function => Self::Function,
            EngineDebugUnitKind::Package => Self::Package,
            EngineDebugUnitKind::PackageBody => Self::PackageBody,
            EngineDebugUnitKind::Trigger => Self::Trigger,
            EngineDebugUnitKind::Type => Self::Type,
            EngineDebugUnitKind::TypeBody => Self::TypeBody,
        }
    }
}

impl From<DebugTarget> for EngineDebugUnit {
    fn from(target: DebugTarget) -> Self {
        Self {
            identity: target.identity,
            schema: target.schema,
            name: target.name,
            kind: target.kind.into(),
        }
    }
}

impl From<DebugUnit> for EngineDebugUnit {
    fn from(unit: DebugUnit) -> Self {
        Self {
            identity: unit.identity,
            schema: unit.schema,
            name: unit.name,
            kind: unit.kind.into(),
        }
    }
}

impl From<EngineDebugUnit> for DebugTarget {
    fn from(unit: EngineDebugUnit) -> Self {
        Self {
            identity: unit.identity,
            schema: unit.schema,
            name: unit.name,
            kind: unit.kind.into(),
        }
    }
}

impl From<DebugPlan> for EngineDebugPlan {
    fn from(plan: DebugPlan) -> Self {
        let entry_points = plan.entry_points.into_iter().map(|entry| EngineDebugEntryPoint {
            identity: entry.identity,
            signature: entry.signature,
            parameters: entry
                .parameters
                .into_iter()
                .map(|parameter| EngineDebugParameter {
                    name: parameter.name,
                    type_name: parameter.type_name,
                    mode: match parameter.mode {
                        DebugParameterMode::Input => EngineDebugParameterMode::Input,
                        DebugParameterMode::Output => EngineDebugParameterMode::Output,
                        DebugParameterMode::InputOutput => EngineDebugParameterMode::InputOutput,
                        DebugParameterMode::Variadic => EngineDebugParameterMode::Variadic,
                    },
                    has_default: parameter.has_default,
                })
                .collect(),
        });
        let owned = |values: Vec<&'static str>| values.into_iter().map(str::to_owned).collect::<Vec<_>>();
        let options = plan.options.into_iter().map(|option| EngineDebugOption {
            id: option.id.to_owned(),
            choices: match option.kind {
                DebugOptionKind::Choice(choices) => owned(choices),
                DebugOptionKind::Text => Vec::new(),
            },
            default_value: option.default_value,
            shown_when: option.shown_when.map(|rule| EngineDebugOptionRule {
                option: rule.option.to_owned(),
                values: owned(rule.values),
            }),
        });
        Self {
            target: plan.target.into(),
            entry_points: entry_points.collect(),
            may_write: plan.may_write,
            commits_when_finished: plan.commits_when_finished,
            preparation: plan.preparation.map(Into::into),
            options: options.collect(),
        }
    }
}

impl From<DebugPreparation> for EngineDebugPreparation {
    fn from(preparation: DebugPreparation) -> Self {
        let DebugPreparationReason::CompileForDebug {
            name,
            resets_package_state,
        } = preparation.reason;
        Self {
            reason: EngineDebugPreparationReason::CompileForDebug {
                name,
                resets_package_state,
            },
            statements: preparation.statements,
        }
    }
}

impl From<EngineDebugRequest> for DebugRequest {
    fn from(request: EngineDebugRequest) -> Self {
        Self {
            entry_point: request.entry_point,
            arguments: request
                .arguments
                .into_iter()
                .map(|argument| DebugArgument {
                    parameter: argument.parameter,
                    value: match argument.value {
                        EngineDebugArgumentValue::Text { text } => DebugArgumentValue::Text(text),
                        EngineDebugArgumentValue::Null => DebugArgumentValue::Null,
                        EngineDebugArgumentValue::Default => DebugArgumentValue::Default,
                    },
                })
                .collect(),
            breakpoints: request.breakpoints.into_iter().map(Into::into).collect(),
            option_values: request.option_values.into_iter().collect(),
            schema: request.schema,
            startup: request.startup,
        }
    }
}

impl From<EngineDebugBreakpoint> for DebugBreakpoint {
    fn from(breakpoint: EngineDebugBreakpoint) -> Self {
        Self {
            unit_identity: breakpoint.unit_identity,
            line: breakpoint.line,
        }
    }
}

impl From<DebugBreakpoint> for EngineDebugBreakpoint {
    fn from(breakpoint: DebugBreakpoint) -> Self {
        Self {
            unit_identity: breakpoint.unit_identity,
            line: breakpoint.line,
        }
    }
}

impl From<EngineDebugCommand> for DebugCommand {
    fn from(command: EngineDebugCommand) -> Self {
        match command {
            EngineDebugCommand::Continue => Self::Continue,
            EngineDebugCommand::StepOver => Self::StepOver,
            EngineDebugCommand::StepInto => Self::StepInto,
            EngineDebugCommand::StepOut => Self::StepOut,
        }
    }
}

impl From<DebugCommand> for EngineDebugCommand {
    fn from(command: DebugCommand) -> Self {
        match command {
            DebugCommand::Continue => Self::Continue,
            DebugCommand::StepOver => Self::StepOver,
            DebugCommand::StepInto => Self::StepInto,
            DebugCommand::StepOut => Self::StepOut,
        }
    }
}
