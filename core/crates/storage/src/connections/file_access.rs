use std::collections::BTreeMap;

use super::SavedConnection;

/// The field the Mac keeps a DuckDB connection's choice to let SQL reach files outside the database in. It moves
/// between the person's own devices and never arrives in a file, a link or a shared library.
pub const ALLOW_FILE_ACCESS_FIELD: &str = "duckdbAllowFileAccess";

const DUCKDB: &str = "duckdb";

/// The file the Mac opens for a local DuckDB connection, over the one `database` names.
const MAC_FILE_FIELD: &str = "duckdbFilePath";
const MAC_MODE_FIELD: &str = "duckdbMode";

/// Whether a connection to the driver carries the choice: DuckDB runs inside the app, so its file's SQL would reach
/// the person's files.
pub fn offers_file_access(driver_id: &str) -> bool {
    driver_id == DUCKDB
}

fn is_local_duckdb(fields: &BTreeMap<String, String>) -> bool {
    fields.get(MAC_MODE_FIELD).is_none_or(|mode| mode == "local")
}

impl SavedConnection {
    /// The file a local DuckDB connection opens: the Mac's `duckdbFilePath` when non-blank, else `database`.
    pub fn database_file(&self) -> &str {
        if offers_file_access(&self.driver_id)
            && is_local_duckdb(&self.details.additional_fields)
            && let Some(mac_file) = self
                .details
                .additional_fields
                .get(MAC_FILE_FIELD)
                .filter(|file| !file.trim().is_empty())
        {
            return mac_file;
        }
        &self.database
    }

    /// Anything but `true`, missing included, keeps the engine to the database file.
    pub fn allows_file_access(&self) -> bool {
        allows_file_access_in(&self.details.additional_fields)
    }

    pub fn set_allows_file_access(&mut self, allowed: bool) {
        let file = self.database_file().to_owned();
        set_file_access_in(&mut self.details.additional_fields, &file, allowed);
    }

    /// Point the connection at another file. The access was given to the one before.
    pub fn set_database_file(&mut self, file: String) {
        if self.database_file() != file && self.allows_file_access() {
            self.set_allows_file_access(false);
        }
        if offers_file_access(&self.driver_id)
            && is_local_duckdb(&self.details.additional_fields)
            && let Some(mac_file) = self
                .details
                .additional_fields
                .get_mut(MAC_FILE_FIELD)
                .filter(|mac_file| !mac_file.trim().is_empty())
        {
            mac_file.clone_from(&file);
        }
        self.database = file;
    }
}

pub fn allows_file_access_in(fields: &BTreeMap<String, String>) -> bool {
    fields.get(ALLOW_FILE_ACCESS_FIELD).is_some_and(|value| value == "true")
}

/// Allowed for `file`, the one the connection names here, so the Mac, which the choice syncs to, opens that one too.
pub fn set_file_access_in(fields: &mut BTreeMap<String, String>, file: &str, allowed: bool) {
    if allowed
        && is_local_duckdb(fields)
        && !file.trim().is_empty()
        && let Some(mac_file) = fields
            .get_mut(MAC_FILE_FIELD)
            .filter(|mac_file| !mac_file.trim().is_empty())
    {
        file.clone_into(mac_file);
    }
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
    fn another_file_starts_without_it() {
        let mut saved = connection("duckdb", Some("true"));
        let mut sqlite = connection("sqlite", None);

        saved.set_database_file(saved.database.clone());
        assert!(saved.allows_file_access());
        saved.set_database_file("/home/me/other.duckdb".to_owned());
        sqlite.set_database_file("/home/me/other.db".to_owned());

        assert_eq!(saved.database, "/home/me/other.duckdb");
        assert!(!saved.allows_file_access());
        assert!(sqlite.details.additional_fields.is_empty());
    }

    #[test]
    fn allowing_it_keeps_the_effective_file_and_direct_grant_syncs_the_mac_field() {
        let field = |saved: &SavedConnection| saved.details.additional_fields.get(MAC_FILE_FIELD).cloned();
        let from_the_mac = |mode: &str| {
            let mut saved = connection("duckdb", None);
            let fields = &mut saved.details.additional_fields;
            fields.insert(MAC_FILE_FIELD.to_owned(), "/Users/me/other.duckdb".to_owned());
            fields.insert(MAC_MODE_FIELD.to_owned(), mode.to_owned());
            saved
        };

        let mut allowed = from_the_mac("local");
        allowed.set_allows_file_access(true);
        assert_eq!(field(&allowed).as_deref(), Some("/Users/me/other.duckdb"));

        let mut synced = from_the_mac("local");
        set_file_access_in(&mut synced.details.additional_fields, "/home/me/sales.duckdb", true);
        assert_eq!(field(&synced).as_deref(), Some("/home/me/sales.duckdb"));

        let mut refused = from_the_mac("local");
        refused.set_allows_file_access(false);
        assert_eq!(field(&refused).as_deref(), Some("/Users/me/other.duckdb"));

        let mut motherduck = from_the_mac("motherduck");
        motherduck.set_allows_file_access(true);
        assert_eq!(field(&motherduck).as_deref(), Some("/Users/me/other.duckdb"));

        let mut made_here = connection("duckdb", None);
        made_here.set_allows_file_access(true);
        assert_eq!(field(&made_here), None);
    }

    #[test]
    fn database_file_prefers_mac_path_for_local_duckdb() {
        let mut empty_database = connection("duckdb", None);
        empty_database.database.clear();
        empty_database
            .details
            .additional_fields
            .insert(MAC_FILE_FIELD.to_owned(), "/Users/me/sales.duckdb".to_owned());
        assert_eq!(empty_database.database_file(), "/Users/me/sales.duckdb");

        let mut both = connection("duckdb", None);
        both.details
            .additional_fields
            .insert(MAC_FILE_FIELD.to_owned(), "/Users/me/mac.duckdb".to_owned());
        both.details
            .additional_fields
            .insert(MAC_MODE_FIELD.to_owned(), "local".to_owned());
        assert_eq!(both.database_file(), "/Users/me/mac.duckdb");

        let mut blank_mac = connection("duckdb", None);
        blank_mac
            .details
            .additional_fields
            .insert(MAC_FILE_FIELD.to_owned(), "   ".to_owned());
        assert_eq!(blank_mac.database_file(), "/home/me/sales.duckdb");

        for mode in ["remote", "motherduck"] {
            let mut non_local = connection("duckdb", None);
            non_local
                .details
                .additional_fields
                .insert(MAC_FILE_FIELD.to_owned(), "/Users/me/mac.duckdb".to_owned());
            non_local
                .details
                .additional_fields
                .insert(MAC_MODE_FIELD.to_owned(), mode.to_owned());
            assert_eq!(non_local.database_file(), "/home/me/sales.duckdb", "{mode}");
        }

        let mut sqlite = connection("sqlite", None);
        sqlite
            .details
            .additional_fields
            .insert(MAC_FILE_FIELD.to_owned(), "/Users/me/mac.duckdb".to_owned());
        assert_eq!(sqlite.database_file(), "/home/me/sales.duckdb");
    }

    #[test]
    fn set_database_file_syncs_mac_path_and_clears_access_for_effective_file() {
        let mut from_mac = connection("duckdb", Some("true"));
        from_mac.database.clear();
        from_mac
            .details
            .additional_fields
            .insert(MAC_FILE_FIELD.to_owned(), "/Users/me/sales.duckdb".to_owned());

        from_mac.set_database_file("/Users/me/sales.duckdb".to_owned());
        assert!(from_mac.allows_file_access());
        assert_eq!(from_mac.database, "/Users/me/sales.duckdb");
        assert_eq!(
            from_mac
                .details
                .additional_fields
                .get(MAC_FILE_FIELD)
                .map(String::as_str),
            Some("/Users/me/sales.duckdb")
        );

        from_mac.set_database_file("/home/me/other.duckdb".to_owned());
        assert!(!from_mac.allows_file_access());
        assert_eq!(from_mac.database, "/home/me/other.duckdb");
        assert_eq!(
            from_mac
                .details
                .additional_fields
                .get(MAC_FILE_FIELD)
                .map(String::as_str),
            Some("/home/me/other.duckdb")
        );

        for mode in ["remote", "motherduck"] {
            let mut non_local = connection("duckdb", Some("true"));
            non_local
                .details
                .additional_fields
                .insert(MAC_FILE_FIELD.to_owned(), "/Users/me/mac.duckdb".to_owned());
            non_local
                .details
                .additional_fields
                .insert(MAC_MODE_FIELD.to_owned(), mode.to_owned());
            non_local.set_database_file("/home/me/other.duckdb".to_owned());
            assert_eq!(non_local.database, "/home/me/other.duckdb", "{mode}");
            assert_eq!(
                non_local
                    .details
                    .additional_fields
                    .get(MAC_FILE_FIELD)
                    .map(String::as_str),
                Some("/Users/me/mac.duckdb"),
                "{mode}"
            );
            assert!(!non_local.allows_file_access(), "{mode}");
        }

        let mut made_here = connection("duckdb", None);
        made_here.set_database_file("/home/me/other.duckdb".to_owned());
        assert!(!made_here.details.additional_fields.contains_key(MAC_FILE_FIELD));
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
