//! What the picker's search matches a saved connection against.

use tablepro_storage::{ConnectionTag, SavedConnection};

/// The words typed into the picker's search, each of which a connection
/// has to hold somewhere for it to show. Empty shows every connection.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ConnectionSearch {
    terms: Vec<String>,
}

impl ConnectionSearch {
    pub(crate) fn new(text: &str) -> Self {
        Self {
            terms: text.split_whitespace().map(str::to_lowercase).collect(),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    /// Whether every word matches `name` as an ordered subsequence in any
    /// case: a connection the window opened that no saved connection describes
    /// has only that.
    pub(crate) fn matches_name(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        self.terms.iter().all(|term| matches_fuzzy(term, &name))
    }

    /// Whether every word matches the connection's name, driver, or one of its
    /// tags' names by ordered subsequence, or where it connects or its group's
    /// path by contiguous substring, in any case. `tags` is the list's, to read
    /// the names of `saved`'s from.
    pub(crate) fn matches(&self, saved: &SavedConnection, group: Option<&str>, tags: &[ConnectionTag]) -> bool {
        if self.terms.is_empty() {
            return true;
        }
        // Names, drivers, and tags are short labels where abbreviations like "fw" or "pdb" help.
        // Hosts, file-backed database paths, usernames, and group paths stay substring-only so short
        // queries do not match incidental letters or open whole groups.
        let mut fuzzy_fields: Vec<String> = [saved.name.as_str(), saved.driver_id.as_str()]
            .into_iter()
            .map(str::to_lowercase)
            .collect();
        fuzzy_fields.extend(
            tags.iter()
                .filter(|tag| saved.tags.contains(&tag.id))
                .map(|tag| tag.name.as_str().to_lowercase()),
        );
        let substring_fields: Vec<String> = [
            Some(saved.host.as_str()),
            Some(saved.database.as_str()),
            Some(saved.username.as_str()),
            group,
        ]
        .into_iter()
        .flatten()
        .map(str::to_lowercase)
        .collect();
        self.terms.iter().all(|term| {
            fuzzy_fields.iter().any(|field| matches_fuzzy(term, field))
                || substring_fields.iter().any(|field| field.contains(term.as_str()))
        })
    }
}

fn matches_fuzzy(term: &str, candidate: &str) -> bool {
    if candidate.contains(term) {
        return true;
    }
    let mut needle = term.chars();
    let Some(mut wanted) = needle.next() else {
        return true;
    };
    for ch in candidate.chars() {
        if ch == wanted {
            match needle.next() {
                Some(next) => wanted = next,
                None => return true,
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use tablepro_storage::{ConnectionColor, ConnectionTagName};
    use uuid::Uuid;

    use super::*;

    const CLIENTS: Option<&str> = Some("Clients");

    #[test]
    fn a_word_of_a_nested_groups_path_finds_its_connections() {
        let acme = saved("acme-prod", &[]);
        let path = Some("Clients / Acme");

        assert!(ConnectionSearch::new("acme clients").matches(&acme, path, &[]));
        assert!(ConnectionSearch::new("clients").matches(&acme, path, &[]));
        assert!(!ConnectionSearch::new("clients").matches(&acme, None, &[]));
    }

    fn tag(name: &str) -> ConnectionTag {
        ConnectionTag::new(ConnectionTagName::new(name).expect("a tag name"), ConnectionColor::Red)
    }

    fn saved(name: &str, tags: &[&ConnectionTag]) -> SavedConnection {
        SavedConnection {
            id: Uuid::new_v4(),
            name: name.to_owned(),
            driver_id: "postgres".to_owned(),
            host: "db.acme.example".to_owned(),
            port: 5432,
            database: "orders".to_owned(),
            username: "deploy".to_owned(),
            tls: tablepro_core::TlsConfig::verify_full(),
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
            tags: tags.iter().map(|tag| tag.id).collect(),
            icon: None,
            options: Default::default(),
            details: Default::default(),
            device: Default::default(),
            unknown: Default::default(),
        }
    }

    #[test]
    fn a_tag_name_finds_every_connection_that_has_it() {
        let (production, staging) = (tag("production"), tag("staging"));
        let tags = [production.clone(), staging.clone()];
        let acme = saved("acme-prod", &[&production]);
        let globex = saved("globex-prod", &[&production, &staging]);
        let dev = saved("acme-dev", &[&staging]);

        let search = ConnectionSearch::new("Production");

        assert!(search.matches(&acme, CLIENTS, &tags));
        assert!(search.matches(&globex, CLIENTS, &tags));
        assert!(!search.matches(&dev, CLIENTS, &tags));
    }

    #[test]
    fn a_tag_the_connection_does_not_carry_matches_nothing() {
        let production = tag("production");
        let untagged = saved("acme", &[]);

        assert!(!ConnectionSearch::new("production").matches(&untagged, CLIENTS, &[production]));
    }

    #[test]
    fn each_word_has_to_match_some_field() {
        let production = tag("production");
        let tags = [production.clone()];
        let acme = saved("acme-prod", &[&production]);

        for (text, shown) in [
            ("acme production", true),
            ("ORDERS deploy", true),
            ("clients postgres", true),
            ("db.acme", true),
            ("acme staging", false),
            ("", true),
            ("   ", true),
        ] {
            assert_eq!(
                ConnectionSearch::new(text).matches(&acme, CLIENTS, &tags),
                shown,
                "{text:?}"
            );
        }
        assert!(ConnectionSearch::new(" \t ").is_empty());
        assert!(ConnectionSearch::new("SALES db").matches_name("sales.db"));
        assert!(!ConnectionSearch::new("sales crm").matches_name("sales.db"));
        assert_eq!(ConnectionSearch::new("a  B"), ConnectionSearch::new("A b"));
    }

    #[test]
    fn names_drivers_and_tags_match_as_subsequences() {
        let production = tag("production");
        let tags = [production.clone()];
        let firewall = saved("firewall", &[]);
        let prod_db = saved("Production DB", &[&production]);

        assert!(ConnectionSearch::new("fw").matches(&firewall, None, &tags));
        assert!(ConnectionSearch::new("pdb").matches(&prod_db, None, &tags));
        assert!(ConnectionSearch::new("pdb").matches_name("Production DB"));
        assert!(!ConnectionSearch::new("bp").matches_name("Production DB"));
        assert!(ConnectionSearch::new("pg").matches(&prod_db, None, &tags));
        assert!(ConnectionSearch::new("prdn").matches(&prod_db, None, &tags));
        assert!(!ConnectionSearch::new("bp").matches(&prod_db, None, &tags));
    }

    #[test]
    fn group_path_substring_combines_with_fuzzy_name() {
        let prod_db = saved("Production DB", &[]);
        let path = Some("Clients / Acme");

        assert!(ConnectionSearch::new("clients pdb").matches(&prod_db, path, &[]));
        assert!(!ConnectionSearch::new("clt").matches(&prod_db, path, &[]));
        assert!(!ConnectionSearch::new("pn").matches(&saved("orders", &[]), Some("Production"), &[]));
    }

    #[test]
    fn hosts_database_paths_and_usernames_stay_substring_only() {
        let mut file = saved("Fixture", &[]);
        file.database = "/var/folders/5n/5t77mfb93jd70000gn/T/TableProUITests/c6da0d7486/seeded-0.sqlite".to_owned();

        assert!(!ConnectionSearch::new("Ledger").matches(&file, None, &[]));
        assert!(!ConnectionSearch::new("dae").matches(&file, None, &[]));
        assert!(!ConnectionSearch::new("dpy").matches(&file, None, &[]));
        assert!(ConnectionSearch::new("seeded-0").matches(&file, None, &[]));
        assert!(ConnectionSearch::new("db.acme").matches(&file, None, &[]));
        assert!(ConnectionSearch::new("deploy").matches(&file, None, &[]));
    }
}
