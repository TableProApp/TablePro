/// Why SQL Server Browser gave no port for a named instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InstanceProblem {
    /// Nothing usable came back. Browser stays silent about a name it does not
    /// know, so a wrong name, a stopped service and a blocked port look alike.
    NoAnswer,
    /// The instance is there and takes no TCP connections.
    TcpDisabled,
}

impl InstanceProblem {
    /// A name for the variant that stays the same across releases.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoAnswer => "instance.no_answer",
            Self::TcpDisabled => "instance.tcp_disabled",
        }
    }
}

impl std::fmt::Display for InstanceProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NoAnswer => "SQL Server Browser did not answer",
            Self::TcpDisabled => "the instance takes no TCP connections",
        })
    }
}
