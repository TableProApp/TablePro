use std::collections::BTreeMap;

use super::SavedConnection;

/// The field the Mac keeps a DuckDB connection's choice to let SQL reach files outside the database in. It moves
/// between the person's own devices and never arrives in a file, a link or a shared library.
pub const ALLOW_FILE_ACCESS_FIELD: &str = "duckdbAllowFileAccess";

const DUCKDB: &str = "duckdb";

/// Whether a connection to the driver carries the choice: DuckDB runs inside the app, so its file's SQL would reach
/// the person's files.
pub fn offers_file_access(driver_id: &str) -> bool {
    driver_id == DUCKDB
}

impl SavedConnection {
    /// Anything but `true`, missing included, keeps the engine to the database file.
    pub fn allows_file_access(&self) -> bool {
        allows_file_access_in(&self.details.additional_fields)
    }

    pub fn set_allows_file_access(&mut self, allowed: bool) {
        set_file_access_in(&mut self.details.additional_fields, allowed);
    }
}

pub fn allows_file_access_in(fields: &BTreeMap<String, String>) -> bool {
    fields.get(ALLOW_FILE_ACCESS_FIELD).is_some_and(|value| value == "true")
}

pub fn set_file_access_in(fields: &mut BTreeMap<String, String>, allowed: bool) {
    fields.insert(ALLOW_FILE_ACCESS_FIELD.to_owned(), allowed.to_string());
}

// A DuckDB connection saved before the choice existed reached other files, so it keeps doing so; one added afterwards,
// by the form, a link, an import or a pull, starts without.
pub(crate) fn keep_file_access_of_earlier_connections<'a>(connections: impl Iterator<Item = &'a mut SavedConnection>) {
    for connection in connections.filter(|connection| offers_file_access(&connection.driver_id)) {
        connection
            .details
            .additional_fields
            .entry(ALLOW_FILE_ACCESS_FIELD.to_owned())
            .or_insert_with(|| true.to_string());
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::connections::field_trust::{FieldTrust, field_trust, portable_fields, syncable_fields};

    fn connection(driver_id: &str, field: Option<&str>) -> SavedConnection {
        let mut details = crate::connections::ConnectionDetails::default();
        if let Some(field) = field {
            details
                .additional_fields
                .insert(ALLOW_FILE_ACCESS_FIELD.to_owned(), field.to_owned());
        }
        SavedConnection {
            id: uuid::Uuid::new_v4(),
            name: "sales".to_owned(),
            driver_id: driver_id.to_owned(),
            host: String::new(),
            port: 0,
            database: "/home/me/sales.duckdb".to_owned(),
            username: String::new(),
            tls: tablepro_core::TlsConfig::disabled(),
            safe_mode: tablepro_core::SafeModeLevel::Silent,
            external_access: tablepro_core::ExternalAccess::ReadOnly,
            ai_policy: tablepro_core::AiPolicy::Ask,
            query_timeout_secs: None,
            auth_mode: tablepro_core::AuthMode::Password,
            ssh: None,
            last_opened_at: None,
            color: None,
            group_id: None,
            project_id: None,
            order: 0,
            tags: Vec::new(),
            icon: None,
            options: Default::default(),
            details,
            device: Default::default(),
            unknown: Default::default(),
        }
    }

    #[test]
    fn only_true_allows_it() {
        assert!(connection("duckdb", Some("true")).allows_file_access());
        for field in [Some("false"), Some("TRUE"), Some("1"), Some(""), None] {
            assert!(!connection("duckdb", field).allows_file_access(), "{field:?}");
        }
    }

    #[test]
    fn a_duckdb_connection_saved_before_the_choice_keeps_access_and_a_set_one_keeps_its_choice() {
        let mut earlier = connection("duckdb", None);
        let mut chosen = connection("duckdb", Some("false"));
        let mut sqlite = connection("sqlite", None);

        keep_file_access_of_earlier_connections([&mut earlier, &mut chosen, &mut sqlite].into_iter());

        assert!(earlier.allows_file_access());
        assert!(!chosen.allows_file_access());
        assert!(!sqlite.details.additional_fields.contains_key(ALLOW_FILE_ACCESS_FIELD));
    }

    #[test]
    fn it_moves_between_own_devices_and_never_in_a_file_or_link() {
        let fields = BTreeMap::from([(ALLOW_FILE_ACCESS_FIELD.to_owned(), "true".to_owned())]);

        assert_eq!(field_trust(ALLOW_FILE_ACCESS_FIELD), Some(FieldTrust::OwnDevices));
        assert_eq!(syncable_fields(&fields), fields);
        assert!(portable_fields(&fields, true).is_empty());
        assert!(portable_fields(&fields, false).is_empty());
    }

    #[test]
    fn setting_it_writes_the_value_the_mac_reads() {
        let mut saved = connection("duckdb", None);

        saved.set_allows_file_access(true);
        let allowed = saved.details.additional_fields.get(ALLOW_FILE_ACCESS_FIELD).cloned();
        saved.set_allows_file_access(false);

        assert_eq!(allowed.as_deref(), Some("true"));
        assert_eq!(
            saved
                .details
                .additional_fields
                .get(ALLOW_FILE_ACCESS_FIELD)
                .map(String::as_str),
            Some("false")
        );
    }
}
