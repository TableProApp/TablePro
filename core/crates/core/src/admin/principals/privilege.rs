use crate::meta::TableRef;

use super::PrincipalRef;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PrivilegeScope {
    Server,
    Schema(String),
    Table(TableRef),
    Column { table: TableRef, column: String },
}

impl PrivilegeScope {
    pub fn parent(&self) -> Option<Self> {
        match self {
            Self::Server => None,
            Self::Schema(_) => Some(Self::Server),
            Self::Table(table) => Some(table.schema.clone().map_or(Self::Server, Self::Schema)),
            Self::Column { table, .. } => Some(Self::Table(table.clone())),
        }
    }

    pub fn contains(&self, other: &Self) -> bool {
        std::iter::successors(other.parent(), Self::parent).any(|scope| scope == *self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Grant {
    pub privilege: String,
    pub scope: PrivilegeScope,
    // The grantee may grant it to others.
    pub grantable: bool,
}

impl Grant {
    pub fn new(privilege: impl Into<String>, scope: PrivilegeScope) -> Self {
        Self {
            privilege: privilege.into(),
            scope,
            grantable: false,
        }
    }

    pub fn grantable(self) -> Self {
        Self {
            grantable: true,
            ..self
        }
    }
}

// Whose grants an export writes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum GrantsOf {
    Principal(PrincipalRef),
    Object(TableRef),
    // Every object of the schema.
    Schema(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PrivilegeCategory {
    Data,
    Structure,
    Administration,
}

impl PrivilegeCategory {
    pub fn code(self) -> &'static str {
        match self {
            Self::Data => "data",
            Self::Structure => "structure",
            Self::Administration => "administration",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PrivilegeDescriptor {
    // The engine's own word, which an app shows as it is.
    pub name: String,
    pub category: PrivilegeCategory,
}

impl PrivilegeDescriptor {
    pub fn new(name: impl Into<String>, category: PrivilegeCategory) -> Self {
        Self {
            name: name.into(),
            category,
        }
    }
}

// What can be granted at each scope. An empty list means nothing can.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PrivilegeCatalog {
    pub server: Vec<PrivilegeDescriptor>,
    pub schema: Vec<PrivilegeDescriptor>,
    pub table: Vec<PrivilegeDescriptor>,
    pub column: Vec<PrivilegeDescriptor>,
}

impl PrivilegeCatalog {
    pub fn at(&self, scope: &PrivilegeScope) -> &[PrivilegeDescriptor] {
        match scope {
            PrivilegeScope::Server => &self.server,
            PrivilegeScope::Schema(_) => &self.schema,
            PrivilegeScope::Table(_) => &self.table,
            PrivilegeScope::Column { .. } => &self.column,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scope_contains_what_is_below_it_and_not_itself() {
        let employees = TableRef::new(Some("HR".to_owned()), "EMPLOYEES");
        let schema = PrivilegeScope::Schema("HR".to_owned());
        let table = PrivilegeScope::Table(employees.clone());
        let column = PrivilegeScope::Column {
            table: employees,
            column: "SALARY".to_owned(),
        };

        assert!(PrivilegeScope::Server.contains(&column));
        assert!(schema.contains(&table) && schema.contains(&column) && table.contains(&column));
        assert!(!table.contains(&table) && !column.contains(&table));
        assert!(!PrivilegeScope::Schema("OE".to_owned()).contains(&column));
    }
}
