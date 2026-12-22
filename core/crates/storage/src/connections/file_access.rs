use std::collections::BTreeMap;

use super::{ConnectionDetails, SavedConnection, SavedSshConfig};
use crate::error::StorageError;

/// The field the Mac keeps a DuckDB connection's choice to let SQL reach files outside the database in. It moves
/// between the person's own devices and never arrives in a file, a link or a shared library.
pub const ALLOW_FILE_ACCESS_FIELD: &str = "duckdbAllowFileAccess";
// The file the choice was made for (core ADR 0146).
pub const FILE_ACCESS_PATH_FIELD: &str = "duckdbFileAccessPath";

const DUCKDB: &str = "duckdb";

/// The file the Mac opens for a local DuckDB connection, over the one `database` names.
const MAC_FILE_FIELD: &str = "duckdbFilePath";
const MAC_MODE_FIELD: &str = "duckdbMode";

/// Whether a connection to the driver carries the choice: DuckDB runs inside the app, so its file's SQL would reach
/// the person's files.
pub fn offers_file_access(driver_id: &str) -> bool {
    driver_id == DUCKDB
}

// A mode this build does not know is no file here, as the Mac reads it.
fn is_local(fields: &BTreeMap<String, String>) -> bool {
    fields
        .get(MAC_MODE_FIELD)
        .is_none_or(|mode| mode.is_empty() || mode == "local")
}

fn mac_file(fields: &BTreeMap<String, String>) -> Option<&String> {
    fields.get(MAC_FILE_FIELD).filter(|file| !file.is_empty())
}

fn is_on(fields: &BTreeMap<String, String>) -> bool {
    fields.get(ALLOW_FILE_ACCESS_FIELD).is_some_and(|value| value == "true")
}

impl SavedConnection {
    /// Anything but `true` for the file it opens keeps the engine to the database file.
    pub fn allows_file_access(&self) -> bool {
        let fields = &self.details.additional_fields;
        is_on(fields)
            && is_local(fields)
            && !self.database.is_empty()
            && fields.get(FILE_ACCESS_PATH_FIELD) == Some(&self.database)
    }

    pub fn set_allows_file_access(&mut self, allowed: bool) {
        set_file_access_in(&mut self.details.additional_fields, &self.database, allowed);
    }

    // `database` still names the file from before the Mac moved the connection to a server or to MotherDuck.
    pub fn opens_elsewhere(&self) -> bool {
        offers_file_access(&self.driver_id) && !is_local(&self.details.additional_fields)
    }

    // The path names a file on the SSH host, which no app on the core opens, so access to it is never given here.
    pub fn opens_file_on_ssh_host(&self) -> bool {
        self.ssh.as_ref().is_some_and(SavedSshConfig::opens_remote_file)
    }

    // The Mac opens the file on the SSH host with the access this entry holds.
    pub fn gives_access_on_ssh_host(&self) -> bool {
        offers_file_access(&self.driver_id) && self.allows_file_access() && self.opens_file_on_ssh_host()
    }

    // A write of every detail, as a whole-library or details write makes it, with the file a whole-library write names.
    // The file and the access in them change only through `set_database_file` and `set_allows_file_access`, so access
    // stays with the file it was given for, and neither changes for a connection the Mac opens elsewhere (core ADR
    // 0146).
    pub fn set_details(&mut self, details: ConnectionDetails, file: Option<String>) -> Result<(), StorageError> {
        if !offers_file_access(&self.driver_id) {
            self.details = details;
            if let Some(file) = file {
                self.set_database_file(file);
            }
            return Ok(());
        }
        let held_remote_access = self.gives_access_on_ssh_host();
        let held = &self.details.additional_fields;
        let next = &details.additional_fields;
        let file = file.filter(|file| *file != self.database);
        let moves_mac_file = held.get(MAC_FILE_FIELD) != next.get(MAC_FILE_FIELD);
        let changes_access = [ALLOW_FILE_ACCESS_FIELD, FILE_ACCESS_PATH_FIELD]
            .iter()
            .any(|key| held.get(*key) != next.get(*key));
        if (file.is_some() || moves_mac_file || changes_access) && !(is_local(held) && is_local(next)) {
            return Err(StorageError::ConnectionFileMoved { id: self.id });
        }
        let gives_access = changes_access && is_on(next);
        let access_path = next.get(FILE_ACCESS_PATH_FIELD).cloned();
        let mac_file = mac_file(next).cloned();
        let mut details = details;
        for key in [ALLOW_FILE_ACCESS_FIELD, FILE_ACCESS_PATH_FIELD] {
            match held.get(key) {
                Some(value) => details.additional_fields.insert(key.to_owned(), value.clone()),
                None => details.additional_fields.remove(key),
            };
        }
        self.details = details;
        let moved_to = match (file, moves_mac_file) {
            (Some(file), _) => Some(file),
            (None, true) => Some(mac_file.unwrap_or_else(|| self.recorded_database().to_owned())),
            (None, false) => None,
        };
        match moved_to {
            Some(file) => self.set_database_file(file),
            // The mode can have changed, and with it the file the record opens.
            None => self.open_mac_file(),
        }
        if changes_access {
            // Given for another file than the one it opens now, or for one on the SSH host.
            if gives_access && (access_path.as_ref() != Some(&self.database) || self.opens_file_on_ssh_host()) {
                return Err(StorageError::ConnectionFileMoved { id: self.id });
            }
            self.set_allows_file_access(gives_access);
        }
        // A mode change alone can open the file a grant held from before names again, on the SSH host.
        if self.gives_access_on_ssh_host() && !held_remote_access {
            return Err(StorageError::ConnectionFileMoved { id: self.id });
        }
        Ok(())
    }

    /// Point the connection at another file. The access was given to the one before.
    pub fn set_database_file(&mut self, file: String) {
        if offers_file_access(&self.driver_id) {
            let fields = &mut self.details.additional_fields;
            // One that was another engine's for a while can still carry the Mac's file from before.
            let mac_opens_another = is_local(fields) && mac_file(fields).is_some_and(|held| *held != file);
            if self.database == file && !mac_opens_another {
                return;
            }
            if mac_file(fields).is_some() {
                fields.insert(MAC_FILE_FIELD.to_owned(), file.clone());
            }
            if is_on(fields) {
                set_file_access_in(fields, &file, false);
            }
        }
        self.device.recorded_database = None;
        self.database = file;
    }

    // Only a store that names drivers by the core's ids reads the record so: the Apple apps keep the two members apart.
    pub fn open_mac_file(&mut self) {
        if !offers_file_access(&self.driver_id) {
            self.device.recorded_database = None;
            return;
        }
        // From the record's own value each time, so a Mac file taken out of the fields is not opened again.
        self.name_recorded_database();
        let fields = &self.details.additional_fields;
        if let Some(file) = mac_file(fields).filter(|file| is_local(fields) && **file != self.database) {
            let recorded = std::mem::replace(&mut self.database, file.clone());
            self.device.recorded_database = Some(recorded);
        }
    }

    // `database` as the record has it, for what leaves this process.
    pub(crate) fn name_recorded_database(&mut self) {
        if let Some(recorded) = self.device.recorded_database.take() {
            self.database = recorded;
        }
    }

    // For disk and other devices: an iPhone opens the record's `database`, which the Mac's file never replaces.
    pub fn recorded_database(&self) -> &str {
        self.device.recorded_database.as_deref().unwrap_or(&self.database)
    }
}

fn set_file_access_in(fields: &mut BTreeMap<String, String>, file: &str, allowed: bool) {
    let allowed = allowed && !file.is_empty();
    fields.insert(ALLOW_FILE_ACCESS_FIELD.to_owned(), allowed.to_string());
    if allowed {
        fields.insert(FILE_ACCESS_PATH_FIELD.to_owned(), file.to_owned());
    } else {
        fields.remove(FILE_ACCESS_PATH_FIELD);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::connections::field_trust::{FieldTrust, field_trust, portable_fields, syncable_fields};

    const FILE: &str = "/home/me/sales.duckdb";
    const OTHER: &str = "/home/me/other.duckdb";

    fn connection(driver_id: &str, fields: &[(&str, &str)]) -> SavedConnection {
        SavedConnection {
            id: uuid::Uuid::new_v4(),
            name: "sales".to_owned(),
            driver_id: driver_id.to_owned(),
            host: String::new(),
            port: 0,
            database: FILE.to_owned(),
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
            details: crate::connections::ConnectionDetails {
                additional_fields: fields
                    .iter()
                    .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                    .collect(),
                ..Default::default()
            },
            device: Default::default(),
            unknown: Default::default(),
        }
    }

    fn field<'a>(saved: &'a SavedConnection, key: &str) -> Option<&'a str> {
        saved.details.additional_fields.get(key).map(String::as_str)
    }

    #[test]
    fn only_true_for_the_file_it_opens_allows_it() {
        let allows = |fields: &[(&str, &str)]| connection(DUCKDB, fields).allows_file_access();

        assert!(allows(&[
            (ALLOW_FILE_ACCESS_FIELD, "true"),
            (FILE_ACCESS_PATH_FIELD, FILE)
        ]));
        for value in ["false", "TRUE", "1", ""] {
            assert!(
                !allows(&[(ALLOW_FILE_ACCESS_FIELD, value), (FILE_ACCESS_PATH_FIELD, FILE)]),
                "{value}"
            );
        }
        assert!(!allows(&[]));
        assert!(!allows(&[(ALLOW_FILE_ACCESS_FIELD, "true")]), "for no file");
        assert!(!allows(&[(FILE_ACCESS_PATH_FIELD, FILE)]), "never allowed");
        assert!(
            !allows(&[(ALLOW_FILE_ACCESS_FIELD, "true"), (FILE_ACCESS_PATH_FIELD, OTHER)]),
            "for another file"
        );
        assert!(
            !allows(&[
                (ALLOW_FILE_ACCESS_FIELD, "true"),
                (FILE_ACCESS_PATH_FIELD, FILE),
                (MAC_MODE_FIELD, "remote"),
            ]),
            "on a server"
        );
        let mut without_a_file = connection(DUCKDB, &[]);
        without_a_file.database = String::new();
        without_a_file.set_allows_file_access(true);
        assert!(!without_a_file.allows_file_access());
        assert_eq!(field(&without_a_file, ALLOW_FILE_ACCESS_FIELD), Some("false"));
    }

    #[test]
    fn it_moves_between_own_devices_and_never_in_a_file_or_link() {
        let fields = BTreeMap::from([
            (ALLOW_FILE_ACCESS_FIELD.to_owned(), "true".to_owned()),
            (FILE_ACCESS_PATH_FIELD.to_owned(), FILE.to_owned()),
        ]);

        assert_eq!(field_trust(ALLOW_FILE_ACCESS_FIELD), Some(FieldTrust::OwnDevices));
        assert_eq!(field_trust(FILE_ACCESS_PATH_FIELD), Some(FieldTrust::OwnDevices));
        assert_eq!(syncable_fields(&fields), fields);
        assert!(portable_fields(&fields, true).is_empty());
        assert!(portable_fields(&fields, false).is_empty());
    }

    #[test]
    fn another_file_starts_without_it() {
        let mut saved = connection(DUCKDB, &[]);
        let mut sqlite = connection("sqlite", &[]);
        saved.set_allows_file_access(true);

        saved.set_database_file(FILE.to_owned());
        assert!(saved.allows_file_access());
        saved.set_database_file(OTHER.to_owned());
        sqlite.set_database_file("/home/me/other.db".to_owned());

        assert_eq!(saved.database, OTHER);
        assert!(!saved.allows_file_access());
        assert_eq!(field(&saved, ALLOW_FILE_ACCESS_FIELD), Some("false"));
        assert_eq!(field(&saved, FILE_ACCESS_PATH_FIELD), None);
        assert_eq!(sqlite.database, "/home/me/other.db");
        assert!(sqlite.details.additional_fields.is_empty());
    }

    #[test]
    fn a_file_change_moves_the_mac_s_path_only_where_there_is_one() {
        let mut from_the_mac = connection(DUCKDB, &[(MAC_FILE_FIELD, FILE)]);
        let mut emptied = connection(DUCKDB, &[(MAC_FILE_FIELD, "")]);
        let mut made_here = connection(DUCKDB, &[]);
        let mut was_another_engine = connection(DUCKDB, &[(MAC_FILE_FIELD, OTHER)]);

        from_the_mac.set_database_file(OTHER.to_owned());
        emptied.set_database_file(OTHER.to_owned());
        made_here.set_database_file(OTHER.to_owned());
        was_another_engine.set_database_file(FILE.to_owned());

        assert_eq!(
            (from_the_mac.database.as_str(), field(&from_the_mac, MAC_FILE_FIELD)),
            (OTHER, Some(OTHER))
        );
        assert_eq!(field(&emptied, MAC_FILE_FIELD), Some(""));
        assert_eq!(field(&made_here, MAC_FILE_FIELD), None);
        assert_eq!(field(&was_another_engine, MAC_FILE_FIELD), Some(FILE));
    }

    #[test]
    fn a_connection_the_mac_made_opens_the_mac_s_file_and_records_its_own() {
        for mode in [None, Some(""), Some("local")] {
            let mut fields = vec![(MAC_FILE_FIELD, OTHER)];
            fields.extend(mode.map(|mode| (MAC_MODE_FIELD, mode)));
            let mut saved = connection(DUCKDB, &fields);

            saved.open_mac_file();
            saved.open_mac_file();

            assert_eq!(
                (saved.database.as_str(), saved.recorded_database()),
                (OTHER, FILE),
                "{mode:?}"
            );
            saved.set_database_file("/home/me/third.duckdb".to_owned());
            assert_eq!(saved.recorded_database(), "/home/me/third.duckdb");
        }
    }

    #[test]
    fn a_mac_s_file_taken_out_of_the_fields_is_not_opened_again() {
        let mut saved = connection(DUCKDB, &[(MAC_FILE_FIELD, OTHER)]);
        saved.open_mac_file();
        saved.set_allows_file_access(true);

        saved.details.additional_fields.remove(MAC_FILE_FIELD);
        saved.open_mac_file();

        assert_eq!((saved.database.as_str(), saved.recorded_database()), (FILE, FILE));
        assert!(!saved.allows_file_access(), "it was given for the Mac's file");
    }

    #[test]
    fn the_mac_s_file_is_left_alone_on_a_server_in_its_own_store_and_under_another_engine() {
        for (driver, mode) in [
            (DUCKDB, "remote"),
            (DUCKDB, "motherduck"),
            (DUCKDB, "a mode to come"),
            ("DuckDB", "local"),
            ("sqlite", "local"),
        ] {
            let mut saved = connection(driver, &[(MAC_FILE_FIELD, OTHER), (MAC_MODE_FIELD, mode)]);

            saved.open_mac_file();

            assert_eq!(
                (saved.database.as_str(), saved.recorded_database()),
                (FILE, FILE),
                "{driver} {mode}"
            );
            assert_eq!(saved.opens_elsewhere(), driver == DUCKDB, "{driver} {mode}");
        }
    }

    #[test]
    fn turning_it_off_takes_the_file_out() {
        let mut saved = connection(DUCKDB, &[]);

        saved.set_allows_file_access(true);
        let allowed = saved.details.additional_fields.clone();
        saved.set_allows_file_access(false);

        assert_eq!(
            allowed,
            BTreeMap::from([
                (ALLOW_FILE_ACCESS_FIELD.to_owned(), "true".to_owned()),
                (FILE_ACCESS_PATH_FIELD.to_owned(), FILE.to_owned()),
            ])
        );
        assert_eq!(
            saved.details.additional_fields,
            BTreeMap::from([(ALLOW_FILE_ACCESS_FIELD.to_owned(), "false".to_owned())])
        );
    }
}
