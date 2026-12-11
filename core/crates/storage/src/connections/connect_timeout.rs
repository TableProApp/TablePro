use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::time::Duration;

use super::SavedConnection;

/// The field the Mac keeps a connection's connect timeout in, which sync and the connections file carry as a setting.
pub const CONNECT_TIMEOUT_FIELD: &str = "connectTimeoutSeconds";

/// The seconds a connect timeout takes, as the Mac's form takes them.
pub const CONNECT_TIMEOUT_SECS: RangeInclusive<u32> = 1..=600;

impl SavedConnection {
    /// How long connecting may take here, `None` for the core's own limits.
    pub fn connect_timeout_secs(&self) -> Option<u32> {
        connect_timeout_in(&self.details.additional_fields)
    }

    pub fn connect_timeout(&self) -> Option<Duration> {
        self.connect_timeout_secs()
            .map(|seconds| Duration::from_secs(u64::from(seconds)))
    }

    pub fn set_connect_timeout_secs(&mut self, seconds: Option<u32>) {
        set_connect_timeout_in(&mut self.details.additional_fields, seconds);
    }
}

/// A value out of range counts as none, as the Mac reads it.
pub fn connect_timeout_in(fields: &BTreeMap<String, String>) -> Option<u32> {
    fields
        .get(CONNECT_TIMEOUT_FIELD)
        .and_then(|text| text.trim().parse::<u32>().ok())
        .filter(|seconds| CONNECT_TIMEOUT_SECS.contains(seconds))
}

/// A value out of range clears it, as the Mac's setter does.
pub fn set_connect_timeout_in(fields: &mut BTreeMap<String, String>, seconds: Option<u32>) {
    match seconds.filter(|seconds| CONNECT_TIMEOUT_SECS.contains(seconds)) {
        Some(seconds) => {
            fields.insert(CONNECT_TIMEOUT_FIELD.to_owned(), seconds.to_string());
        }
        None => {
            fields.remove(CONNECT_TIMEOUT_FIELD);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::connections::field_trust::{portable_fields, syncable_fields};

    fn connection(field: Option<&str>) -> SavedConnection {
        let mut details = crate::connections::ConnectionDetails::default();
        if let Some(field) = field {
            details
                .additional_fields
                .insert(CONNECT_TIMEOUT_FIELD.to_owned(), field.to_owned());
        }
        SavedConnection {
            id: uuid::Uuid::new_v4(),
            name: "shop".to_owned(),
            driver_id: "postgres".to_owned(),
            host: "db".to_owned(),
            port: 5432,
            database: "shop".to_owned(),
            username: "ann".to_owned(),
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
    fn a_timeout_in_range_is_read_and_anything_else_counts_as_none() {
        assert_eq!(connection(Some("45")).connect_timeout_secs(), Some(45));
        assert_eq!(connection(Some("45")).connect_timeout(), Some(Duration::from_secs(45)));
        for field in ["0", "601", "-3", "soon", ""] {
            assert_eq!(connection(Some(field)).connect_timeout_secs(), None, "{field}");
        }
        assert_eq!(connection(None).connect_timeout_secs(), None);
    }

    #[test]
    fn setting_one_out_of_range_clears_it() {
        let mut saved = connection(Some("45"));

        saved.set_connect_timeout_secs(Some(600));
        let kept = saved.details.additional_fields.get(CONNECT_TIMEOUT_FIELD).cloned();
        saved.set_connect_timeout_secs(Some(601));

        assert_eq!(kept.as_deref(), Some("600"));
        assert!(!saved.details.additional_fields.contains_key(CONNECT_TIMEOUT_FIELD));
    }

    #[test]
    fn sync_and_the_connections_file_carry_it() {
        let fields = BTreeMap::from([(CONNECT_TIMEOUT_FIELD.to_owned(), "45".to_owned())]);

        assert_eq!(syncable_fields(&fields), fields);
        assert_eq!(portable_fields(&fields, false), fields);
    }
}
