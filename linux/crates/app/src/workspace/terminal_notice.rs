use uuid::Uuid;

// A notification a program in a terminal tab asked for (core ADR 0139): `title` is empty for OSC 9.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalNotice {
    pub tab: Uuid,
    pub title: String,
    pub body: String,
}
