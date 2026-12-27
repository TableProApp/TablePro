use thiserror::Error;

// A change the engine's SQL cannot express, found before anything is sent.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[non_exhaustive]
pub enum PrincipalRefusal {
    #[error("a user needs a password")]
    PasswordRequired,

    #[error("the password holds {character:?}, which the engine's SQL cannot carry")]
    PasswordCharacter { character: char },

    #[error("a role has no password")]
    RolePassword,

    #[error("a role cannot sign in")]
    RoleLogin,

    #[error("a principal keeps its name and its kind")]
    Rename,

    #[error("{privilege} cannot be revoked from the column {column} alone")]
    ColumnRevoke { privilege: String, column: String },

    #[error("no privilege is granted on a whole schema")]
    SchemaScope { schema: String },

    #[error("a role cannot hold {privilege}")]
    RolePrivilege { privilege: String },

    #[error("a role cannot be given {privilege} with the right to grant it on")]
    RoleGrantOption { privilege: String },

    #[error("{privilege:?} is not a privilege's name")]
    PrivilegeName { privilege: String },
}

impl PrincipalRefusal {
    pub fn code(&self) -> &'static str {
        match self {
            Self::PasswordRequired => "principal.password_required",
            Self::PasswordCharacter { .. } => "principal.password_character",
            Self::RolePassword => "principal.role_password",
            Self::RoleLogin => "principal.role_login",
            Self::Rename => "principal.rename",
            Self::ColumnRevoke { .. } => "principal.column_revoke",
            Self::SchemaScope { .. } => "principal.schema_scope",
            Self::RolePrivilege { .. } => "principal.role_privilege",
            Self::RoleGrantOption { .. } => "principal.role_grant_option",
            Self::PrivilegeName { .. } => "principal.privilege_name",
        }
    }
}
