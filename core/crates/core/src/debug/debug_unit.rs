#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DebugUnitKind {
    Procedure,
    Function,
    Package,
    PackageBody,
    Trigger,
    Type,
    TypeBody,
}

// `identity` is the driver's own name for the unit, and only the driver reads it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DebugTarget {
    pub identity: String,
    pub schema: Option<String>,
    pub name: String,
    pub kind: DebugUnitKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DebugUnit {
    pub identity: String,
    pub schema: Option<String>,
    pub name: String,
    pub kind: DebugUnitKind,
}

// `line` counts from 1 in the text `DebugSession::source` returns for the unit.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DebugLocation {
    pub unit: DebugUnit,
    pub line: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DebugBreakpoint {
    pub unit_identity: String,
    pub line: u32,
}
