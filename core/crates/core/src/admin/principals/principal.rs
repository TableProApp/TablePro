use secrecy::SecretString;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PrincipalKind {
    User,
    Role,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PrincipalRef {
    pub name: String,
    pub kind: PrincipalKind,
}

impl PrincipalRef {
    pub fn user(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            kind: PrincipalKind::User,
        }
    }

    pub fn role(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            kind: PrincipalKind::Role,
        }
    }

    pub fn is_role(&self) -> bool {
        self.kind == PrincipalKind::Role
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RoleMembership {
    pub role: String,
    // The member may grant the role to others.
    pub admin_option: bool,
}

impl RoleMembership {
    pub fn new(role: impl Into<String>) -> Self {
        Self {
            role: role.into(),
            admin_option: false,
        }
    }

    pub fn with_admin_option(role: impl Into<String>) -> Self {
        Self {
            role: role.into(),
            admin_option: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrincipalInfo {
    pub principal: PrincipalRef,
    // False for a role, and for a user whose account is locked.
    pub can_login: bool,
    pub member_of: Vec<RoleMembership>,
}

// SecretString prints itself redacted, so the derived Debug holds no password.
#[derive(Debug, Clone)]
pub struct NewPrincipal {
    pub principal: PrincipalRef,
    pub password: Option<SecretString>,
    pub member_of: Vec<RoleMembership>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_principals_debug_text_has_no_password() {
        let new = NewPrincipal {
            principal: PrincipalRef::user("SCOTT"),
            password: Some(SecretString::from("tiger")),
            member_of: vec![RoleMembership::new("CONNECT")],
        };

        let text = format!("{new:?}");

        assert!(text.contains("SCOTT") && !text.contains("tiger"), "{text}");
    }
}
