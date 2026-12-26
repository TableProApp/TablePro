use super::DebugTarget;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugPlan {
    pub target: DebugTarget,
    pub entry_points: Vec<DebugEntryPoint>,
    pub may_write: bool,
    // Whether the routine's changes are committed once it runs to its end. A stop always rolls them back.
    pub commits_when_finished: bool,
    pub preparation: Option<DebugPreparation>,
    pub options: Vec<DebugOption>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugEntryPoint {
    pub identity: String,
    // The call's signature in the engine's own spelling.
    pub signature: String,
    pub parameters: Vec<DebugParameter>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugParameter {
    pub name: String,
    pub type_name: String,
    pub mode: DebugParameterMode,
    pub has_default: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DebugParameterMode {
    Input,
    Output,
    InputOutput,
    Variadic,
}

// Statements the app runs, once the person agrees, before a session can start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugPreparation {
    pub reason: DebugPreparationReason,
    pub statements: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DebugPreparationReason {
    // The unit has no debug information. Compiling commits, and for a package other sessions lose its state.
    CompileForDebug { name: String, resets_package_state: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugOption {
    pub id: &'static str,
    pub kind: DebugOptionKind,
    pub default_value: String,
    pub shown_when: Option<DebugOptionRule>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DebugOptionKind {
    Choice(Vec<&'static str>),
    Text,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugOptionRule {
    pub option: &'static str,
    pub values: Vec<&'static str>,
}
