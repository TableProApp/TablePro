use std::collections::BTreeMap;

use super::DebugBreakpoint;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DebugRequest {
    pub entry_point: String,
    pub arguments: Vec<DebugArgument>,
    pub breakpoints: Vec<DebugBreakpoint>,
    // By `DebugOption::id`. One left out takes its default.
    pub option_values: BTreeMap<String, String>,
    // The schema an unqualified name resolves in while the routine runs. None is the login's own.
    pub schema: Option<String>,
    // Run on each session the debugger opens, before anything else.
    pub startup: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugArgument {
    pub parameter: String,
    pub value: DebugArgumentValue,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DebugArgumentValue {
    Text(String),
    Null,
    Default,
}
