use tablepro_core::{OracleEncryption, OracleLogin, OracleRole};

use super::SavedConnection;

const ORACLE: &str = "oracle";

// The fields the Mac and iOS keep an Oracle connection in, which sync and the connections file carry.
const TYPE_FIELD: &str = "oracleConnectionType";
const SERVICE_FIELD: &str = "oracleServiceName";
const SID_FIELD: &str = "oracleSID";
const ROLE_FIELD: &str = "oracleRole";
const ENCRYPTION_FIELD: &str = "oracleNetworkEncryption";

impl SavedConnection {
    pub fn oracle_login(&self) -> OracleLogin {
        if self.driver_id != ORACLE {
            return OracleLogin::default();
        }
        let field = |key: &str| self.details.additional_fields.get(key).map(String::as_str);
        OracleLogin {
            names_sid: field(TYPE_FIELD) == Some("sid"),
            role: match field(ROLE_FIELD) {
                Some("sysdba") => OracleRole::SysDba,
                Some("sysoper") => OracleRole::SysOper,
                _ => OracleRole::Normal,
            },
            encryption: match field(ENCRYPTION_FIELD) {
                Some("rejected") => OracleEncryption::Rejected,
                Some("requested") => OracleEncryption::Requested,
                Some("required") => OracleEncryption::Required,
                _ => OracleEncryption::Accepted,
            },
        }
    }

    /// The service or SID the connection opens, which the Mac may keep apart from `database`.
    pub fn database_to_open(&self) -> &str {
        if self.driver_id != ORACLE {
            return &self.database;
        }
        let key = if self.oracle_login().names_sid {
            SID_FIELD
        } else {
            SERVICE_FIELD
        };
        self.details
            .additional_fields
            .get(key)
            .filter(|name| !name.trim().is_empty())
            .unwrap_or(&self.database)
    }

    pub fn set_oracle_login(&mut self, login: OracleLogin) {
        if self.driver_id != ORACLE {
            return;
        }
        let (kind, named) = match login.names_sid {
            true => ("sid", SID_FIELD),
            false => ("service", SERVICE_FIELD),
        };
        let role = match login.role {
            OracleRole::Normal => "normal",
            OracleRole::SysDba => "sysdba",
            OracleRole::SysOper => "sysoper",
        };
        let encryption = match login.encryption {
            OracleEncryption::Accepted => "accepted",
            OracleEncryption::Requested => "requested",
            OracleEncryption::Required => "required",
            OracleEncryption::Rejected => "rejected",
        };
        let fields = &mut self.details.additional_fields;
        fields.insert(ENCRYPTION_FIELD.to_owned(), encryption.to_owned());
        fields.insert(TYPE_FIELD.to_owned(), kind.to_owned());
        fields.insert(ROLE_FIELD.to_owned(), role.to_owned());
        // The other name stays, as the Mac keeps both for its form.
        fields.insert(named.to_owned(), self.database.clone());
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_types,
    reason = "JSON in a test is written with json!; its key order means nothing to the store"
)]
mod tests {
    use super::*;
    use crate::connections::field_trust::syncable_fields;

    fn oracle(database: &str, fields: &[(&str, &str)]) -> SavedConnection {
        let mut saved: SavedConnection = serde_json::from_value(serde_json::json!({
            "id": "6f1f0f0e-0000-4000-8000-000000000001",
            "name": "Orders",
            "driver_id": "oracle",
            "host": "db.example.com",
            "port": 1521,
            "database": database,
            "username": "app",
            "tls": tablepro_core::TlsConfig::verify_full(),
            "safe_mode": tablepro_core::SafeModeLevel::Silent,
            "external_access": tablepro_core::ExternalAccess::ReadOnly,
            "ai_policy": tablepro_core::AiPolicy::Ask,
        }))
        .unwrap();
        for (key, value) in fields {
            saved
                .details
                .additional_fields
                .insert((*key).to_owned(), (*value).to_owned());
        }
        saved
    }

    #[test]
    fn a_connection_from_the_mac_opens_the_name_its_form_shows() {
        let service = oracle("", &[(SERVICE_FIELD, "orders.example.com"), (SID_FIELD, "OLD")]);
        let sid = oracle(
            "ignored",
            &[
                (TYPE_FIELD, "sid"),
                (SID_FIELD, "ORCL"),
                (ROLE_FIELD, "sysdba"),
                (ENCRYPTION_FIELD, "required"),
            ],
        );
        let bare = oracle("FREEPDB1", &[(SERVICE_FIELD, " ")]);

        assert_eq!(service.database_to_open(), "orders.example.com");
        assert_eq!(service.oracle_login(), OracleLogin::default());
        assert_eq!(sid.database_to_open(), "ORCL");
        assert_eq!(
            sid.oracle_login(),
            OracleLogin {
                names_sid: true,
                role: OracleRole::SysDba,
                encryption: OracleEncryption::Required,
            }
        );
        assert_eq!(bare.database_to_open(), "FREEPDB1");
    }

    #[test]
    fn a_login_written_here_reads_back_and_syncs_whole() {
        let login = |encryption| OracleLogin {
            names_sid: true,
            role: OracleRole::SysOper,
            encryption,
        };
        for login in [
            OracleLogin::default(),
            login(OracleEncryption::Requested),
            login(OracleEncryption::Required),
            login(OracleEncryption::Rejected),
        ] {
            let mut saved = oracle("NEW", &[(SERVICE_FIELD, "old"), (SID_FIELD, "OLD")]);

            saved.set_oracle_login(login);

            assert_eq!(saved.oracle_login(), login);
            assert_eq!(saved.database_to_open(), "NEW");
            assert_eq!(
                syncable_fields(&saved.details.additional_fields),
                saved.details.additional_fields
            );
        }
    }

    #[test]
    fn a_saved_form_changes_the_login_and_keeps_the_other_fields() {
        let other = ("oraclePDB", "SALES");
        let stored = oracle("OLD", &[(TYPE_FIELD, "sid"), (SID_FIELD, "OLD"), other]);
        let login = OracleLogin {
            names_sid: false,
            role: OracleRole::SysDba,
            encryption: OracleEncryption::Requested,
        };
        let mut form = oracle("orders.example.com", &[]);
        form.set_oracle_login(login);

        let saved = stored.with_form(form, None).unwrap();

        assert_eq!(saved.database_to_open(), "orders.example.com");
        assert_eq!(saved.oracle_login(), login);
        assert_eq!(
            saved.details.additional_fields.get(SID_FIELD).map(String::as_str),
            Some("OLD")
        );
        assert_eq!(
            saved.details.additional_fields.get(other.0).map(String::as_str),
            Some(other.1)
        );
    }

    #[test]
    fn another_engine_never_reads_the_fields() {
        let mut saved = oracle("app", &[(SERVICE_FIELD, "orders"), (ROLE_FIELD, "sysdba")]);
        saved.driver_id = "postgres".to_owned();
        let before = saved.clone();

        saved.set_oracle_login(OracleLogin {
            names_sid: true,
            role: OracleRole::SysDba,
            encryption: OracleEncryption::Required,
        });

        assert_eq!(saved, before);
        assert_eq!(saved.oracle_login(), OracleLogin::default());
        assert_eq!(saved.database_to_open(), "app");
    }
}
