use std::fmt;

// SQL to run as it stands. One that sets a password has it in the text, so its Debug leaves the text out, and an app
// keeps it out of its history and its log.
#[derive(Clone, PartialEq, Eq)]
pub struct PrincipalStatement {
    sql: String,
    holds_password: bool,
}

impl PrincipalStatement {
    pub fn new(sql: impl Into<String>) -> Self {
        Self {
            sql: sql.into(),
            holds_password: false,
        }
    }

    pub fn with_password(sql: impl Into<String>) -> Self {
        Self {
            sql: sql.into(),
            holds_password: true,
        }
    }

    pub fn sql(&self) -> &str {
        &self.sql
    }

    pub fn into_sql(self) -> String {
        self.sql
    }

    pub fn holds_password(&self) -> bool {
        self.holds_password
    }
}

impl fmt::Debug for PrincipalStatement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sql = match self.holds_password {
            true => "[redacted]",
            false => self.sql.as_str(),
        };
        f.debug_struct("PrincipalStatement")
            .field("sql", &sql)
            .field("holds_password", &self.holds_password)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_statement_with_a_password_hides_its_text() {
        let secret = PrincipalStatement::with_password("CREATE USER \"SCOTT\" IDENTIFIED BY \"tiger\"");
        let plain = PrincipalStatement::new("CREATE ROLE \"READER\"");

        assert!(!format!("{secret:?}").contains("tiger"));
        assert!(format!("{plain:?}").contains("READER"));
    }
}
