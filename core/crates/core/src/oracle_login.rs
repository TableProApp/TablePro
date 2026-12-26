/// How an Oracle connection names its database and what it signs in as.
/// The connection's database holds the name, a service unless `names_sid`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct OracleLogin {
    pub names_sid: bool,
    pub role: OracleRole,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum OracleRole {
    #[default]
    Normal,
    SysDba,
    SysOper,
}
