/// What a foreign key says beyond its columns and its actions.
///
/// The default is a key that says nothing more. A server that reports
/// more fills this in, so a key that is dropped and made again comes
/// back as it was.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct ForeignKeyDetails {
    /// The table declares the key without a name, and the driver made up
    /// the one it lists. The key is written back without it.
    pub unnamed: bool,
    /// MATCH FULL: a key of several columns is all NULL or not at all.
    pub match_full: bool,
    pub deferral: ForeignKeyDeferral,
    pub enforcement: ForeignKeyEnforcement,
    /// A clause this build cannot write, such as PostgreSQL's PERIOD. A
    /// key with one is never made again.
    pub unmodeled: Option<String>,
}

impl ForeignKeyDetails {
    /// A named key with nothing more to say.
    pub const NONE: Self = Self {
        unnamed: false,
        match_full: false,
        deferral: ForeignKeyDeferral::NotDeferrable,
        enforcement: ForeignKeyEnforcement::Every,
        unmodeled: None,
    };
}

/// When a transaction checks the key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ForeignKeyDeferral {
    #[default]
    NotDeferrable,
    /// With each statement, until the transaction asks for later.
    InitiallyImmediate,
    /// When the transaction commits.
    InitiallyDeferred,
}

impl ForeignKeyDeferral {
    /// The clause, `None` for the SQL default.
    pub fn as_sql(self) -> Option<&'static str> {
        match self {
            Self::NotDeferrable => None,
            Self::InitiallyImmediate => Some("DEFERRABLE"),
            Self::InitiallyDeferred => Some("DEFERRABLE INITIALLY DEFERRED"),
        }
    }
}

/// Which rows the server holds to the key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ForeignKeyEnforcement {
    #[default]
    Every,
    /// The rows written since. The ones already there were not checked:
    /// NOT VALID on PostgreSQL, WITH NOCHECK on SQL Server.
    Written,
    /// None: NOT ENFORCED on PostgreSQL, a disabled key on SQL Server.
    Off,
}
