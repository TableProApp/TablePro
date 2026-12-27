use super::DebugLocation;

// `level` 0 is the frame that runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugFrame {
    pub level: u32,
    pub location: Option<DebugLocation>,
    pub subprogram: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DebugVariableKind {
    Argument,
    Local,
    Package,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugVariable {
    pub name: String,
    pub kind: DebugVariableKind,
    pub type_name: Option<String>,
    pub value: DebugValue,
    pub is_constant: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DebugValue {
    // None is SQL NULL.
    Text(Option<String>),
    Record(Vec<DebugMember>),
    // None when the server does not say how many elements it holds.
    Collection(Option<u64>),
    Unreadable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugMember {
    pub name: String,
    pub value: Option<String>,
}
