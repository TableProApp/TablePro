use tablepro_storage::field_trust::{FieldTrust, field_trust};

// Whether a connection's additional field names where it goes, a host, an endpoint or a database file, so an app that
// declares none of the macOS drivers' fields still names such a value as a destination, without a URL's userinfo.
#[uniffi::export]
pub fn connection_field_names_destination(key: String) -> bool {
    field_trust(&key) == Some(FieldTrust::Destination)
}

#[cfg(test)]
mod tests {
    use super::connection_field_names_destination;

    #[test]
    fn a_host_list_an_endpoint_and_a_file_name_a_destination() {
        for key in [
            "mongoHosts",
            "databaseUrl",
            "awsEndpointUrl",
            "duckdbFilePath",
            "mongoParam_proxyHost",
        ] {
            assert!(connection_field_names_destination(key.to_owned()), "{key}");
        }
    }

    #[test]
    fn a_setting_a_credential_a_secret_and_an_unknown_field_do_not() {
        for key in ["libsqlMode", "entraAccount", "duckdbToken", "zoneHint"] {
            assert!(!connection_field_names_destination(key.to_owned()), "{key}");
        }
    }
}
