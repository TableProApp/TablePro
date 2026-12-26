use tablepro_core::dialect::SqlDialect;
use tablepro_core::{DriverRegistry, ServerInfo, WriteAtomicity};
use tablepro_session::Session;

/// What a structure review says about the engine the workspace's
/// session runs on. A workspace never changes session, so this is read
/// once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineProfile {
    pub name: String,
    pub ddl_writes: WriteAtomicity,
}

impl EngineProfile {
    pub fn of_session(drivers: &DriverRegistry, session: &Session) -> Self {
        let profile = Self::of(drivers, &session.metadata().driver_id);
        match (session.server_info(), session.current_dialect()) {
            (Some(server), Some(dialect)) => profile.on_server(&server, &*dialect),
            _ => profile,
        }
    }

    /// One driver can reach more than one product, and the server knows
    /// which: CockroachDB answers PostgreSQL's driver, and applies each
    /// structure change on its own.
    fn on_server(self, server: &ServerInfo, dialect: &dyn SqlDialect) -> Self {
        Self {
            ddl_writes: dialect
                .ddl()
                .map_or(self.ddl_writes, |ddl| ddl.ddl_writes(self.ddl_writes)),
            name: match server.product.is_empty() {
                true => self.name,
                false => server.product.clone(),
            },
        }
    }

    /// A driver the registry does not know is taken to apply each
    /// statement on its own, so every save of more than one statement
    /// asks first.
    pub fn of(drivers: &DriverRegistry, driver_id: &str) -> Self {
        match drivers.get(driver_id) {
            Some(driver) => Self {
                name: driver.display_name().to_owned(),
                ddl_writes: driver.capabilities().ddl_writes,
            },
            None => Self {
                name: driver_id.to_owned(),
                ddl_writes: WriteAtomicity::StatementByStatement,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn a_product_behind_another_driver_is_named_and_applies_changes_its_own_way() {
        let mut drivers = DriverRegistry::new();
        drivers.register(Arc::new(tablepro_driver_postgres::PgDriver));
        let on = |server: ServerInfo| {
            let dialect = tablepro_driver_postgres::PgDialect::new(&server);
            EngineProfile::of(&drivers, "postgres").on_server(&server, &dialect)
        };

        assert_eq!(
            on(ServerInfo::new("CockroachDB", "CockroachDB CCL v26.4.3", 26, 4, 3)),
            EngineProfile {
                name: "CockroachDB".to_owned(),
                ddl_writes: WriteAtomicity::StatementByStatement,
            }
        );
        assert_eq!(
            on(ServerInfo::new("PostgreSQL", "18.1", 18, 1, 0)).ddl_writes,
            WriteAtomicity::Transactional
        );
    }

    #[test]
    fn an_engine_comes_from_its_driver_and_an_unknown_one_asks() {
        let mut drivers = DriverRegistry::new();
        drivers.register(Arc::new(tablepro_driver_mysql::MysqlDriver));

        assert_eq!(
            EngineProfile::of(&drivers, "mysql"),
            EngineProfile {
                name: "MySQL".to_owned(),
                ddl_writes: WriteAtomicity::StatementByStatement,
            }
        );
        assert_eq!(
            EngineProfile::of(&drivers, "gone").ddl_writes,
            WriteAtomicity::StatementByStatement
        );
    }
}
