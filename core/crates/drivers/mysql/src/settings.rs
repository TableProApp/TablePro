use tablepro_core::server_settings::{ServerSettingNames, ServerSettingsDialect};

use crate::dialect::MySqlDialect;

// SHOW takes no column aliases, and the tables that could alias them name a status counter in capitals on MariaDB.
impl ServerSettingsDialect for MySqlDialect {
    fn variables_sql(&self) -> Option<String> {
        Some("SHOW GLOBAL VARIABLES".to_owned())
    }

    fn variables_names(&self) -> ServerSettingNames {
        ServerSettingNames::native("Variable_name", "Value")
    }

    fn status_sql(&self) -> Option<String> {
        Some("SHOW GLOBAL STATUS".to_owned())
    }

    fn status_names(&self) -> ServerSettingNames {
        ServerSettingNames::native("Variable_name", "Value")
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::ServerInfo;

    use super::*;
    use crate::flavour::MySqlFlavour;

    fn dialect(flavour: MySqlFlavour) -> MySqlDialect {
        MySqlDialect::new(flavour, &ServerInfo::new(flavour.product(), "8.4.3", 8, 4, 3))
    }

    fn assert_native_names(names: ServerSettingNames) {
        assert_eq!(names, ServerSettingNames::native("Variable_name", "Value"));
    }

    #[test]
    fn variables_list_as_show_global_variables() {
        for flavour in [MySqlFlavour::MySql, MySqlFlavour::MariaDb] {
            let dialect = dialect(flavour);

            assert_eq!(dialect.variables_sql().as_deref(), Some("SHOW GLOBAL VARIABLES"));
            assert_native_names(dialect.variables_names());
        }
    }

    #[test]
    fn status_lists_as_show_global_status() {
        for flavour in [MySqlFlavour::MySql, MySqlFlavour::MariaDb] {
            let dialect = dialect(flavour);

            assert_eq!(dialect.status_sql().as_deref(), Some("SHOW GLOBAL STATUS"));
            assert_native_names(dialect.status_names());
        }
    }
}
