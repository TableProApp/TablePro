/// How an Oracle connection names its database, what it signs in as and how it is encrypted without TLS.
/// The connection's database holds the name, a service unless `names_sid`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct OracleLogin {
    pub names_sid: bool,
    pub role: OracleRole,
    pub encryption: OracleEncryption,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum OracleRole {
    #[default]
    Normal,
    SysDba,
    SysOper,
}

/// Oracle's own network encryption, in the levels `SQLNET.ENCRYPTION_CLIENT` has.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum OracleEncryption {
    /// Only when the server asks for it.
    #[default]
    Accepted,
    /// Whenever the server can.
    Requested,
    /// Always, or the connect fails.
    Required,
    Rejected,
}
