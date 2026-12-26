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

    /// Whether every word is in `name`, in any case: a connection the
    /// window opened that no saved connection describes has only that.
    pub(crate) fn matches_name(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        self.terms.iter().all(|term| name.contains(term.as_str()))
    }

    /// Whether every word is in the connection's name, where it
    /// connects, its driver or that `engine`'s name, its group's label or
    /// one of its tags' names, in any case. `tags` is the list's, to read
    /// the names of `saved`'s from.
    pub(crate) fn matches(
        &self,
        saved: &SavedConnection,
        engine: &str,
        group: Option<&str>,
        tags: &[ConnectionTag],
    ) -> bool {
        let fields = fields(saved, engine, group, tags);
        self.terms.iter().all(|term| contained(term, &fields))
    }

    /// `matches`, with a word also found where it abbreviates the name, the
    /// `engine`'s name or a tag, as "pdb" does "Production DB". A host or a
    /// path is not read this way: a few letters in order turn up there by
    /// accident.
    pub(crate) fn matches_abbreviated(
        &self,
        saved: &SavedConnection,
        engine: &str,
        group: Option<&str>,
        tags: &[ConnectionTag],
    ) -> bool {
        let fields = fields(saved, engine, group, tags);
        self.terms.iter().all(|term| {
            contained(term, &fields)
                || abbreviates(term, &saved.name)
                || abbreviates(term, engine)
                || tags_of(saved, tags).any(|tag| abbreviates(term, tag))
        })
    }
}

fn tags_of<'a>(saved: &'a SavedConnection, tags: &'a [ConnectionTag]) -> impl Iterator<Item = &'a str> {
    tags.iter()
        .filter(|tag| saved.tags.contains(&tag.id))
        .map(|tag| tag.name.as_str())
}

fn fields(saved: &SavedConnection, engine: &str, group: Option<&str>, tags: &[ConnectionTag]) -> Vec<String> {
    [
        Some(saved.name.as_str()),
        Some(saved.host.as_str()),
        Some(saved.database_to_open()),
        Some(saved.username.as_str()),
        Some(saved.driver_id.as_str()),
        Some(engine),
        group,
    ]
    .into_iter()
    .flatten()
    .chain(tags_of(saved, tags))
    .map(str::to_lowercase)
    .collect()
}

fn contained(term: &str, fields: &[String]) -> bool {
    fields.iter().any(|field| field.contains(term))
}

/// Whether `term`, in lower case, starts at the start of a word of `name`
/// and its other letters follow in order, anywhere after.
fn abbreviates(term: &str, name: &str) -> bool {
    let mut wanted = term.chars().peekable();
    let mut started = false;
    let mut previous: Option<char> = None;
    for letter in name.chars() {
        let starts_word = letter.is_alphanumeric()
            && previous.is_none_or(|previous| {
                !previous.is_alphanumeric() || (previous.is_lowercase() && letter.is_uppercase())
            });
        previous = Some(letter);
        if (started || starts_word) && wanted.peek().is_some_and(|next| letter.to_lowercase().eq([*next])) {
            started = true;
            wanted.next();
        }
    }
    started && wanted.peek().is_none()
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

        assert!(ConnectionSearch::new("acme clients").matches(&acme, "PostgreSQL", path, &[]));
        assert!(ConnectionSearch::new("clients").matches(&acme, "PostgreSQL", path, &[]));
        assert!(!ConnectionSearch::new("clients").matches(&acme, "PostgreSQL", None, &[]));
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

        assert!(search.matches(&acme, "PostgreSQL", CLIENTS, &tags));
        assert!(search.matches(&globex, "PostgreSQL", CLIENTS, &tags));
        assert!(!search.matches(&dev, "PostgreSQL", CLIENTS, &tags));
    }

    #[test]
    fn a_tag_the_connection_does_not_carry_matches_nothing() {
        let production = tag("production");
        let untagged = saved("acme", &[]);

        assert!(!ConnectionSearch::new("production").matches(&untagged, "PostgreSQL", CLIENTS, &[production]));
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
            ("PostgreSQL", true),
            ("db.acme", true),
            ("acme staging", false),
            ("", true),
            ("   ", true),
        ] {
            assert_eq!(
                ConnectionSearch::new(text).matches(&acme, "PostgreSQL", CLIENTS, &tags),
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
    fn a_word_abbreviates_a_name_an_engine_or_a_tag() {
        let production = tag("production");
        let tags = [production.clone()];
        let database = saved("Orders DB", &[&production]);
        let path = Some("Clients / Acme");

        for (text, shown) in [
            ("odb", true),
            ("pg", true),
            ("psql", true),
            ("prdn", true),
            ("clients odb", true),
            ("orders", true),
            ("rdb", false),
            ("bdo", false),
            ("clt", false),
            ("dae", false),
            ("dpy", false),
            ("odb staging", false),
        ] {
            assert_eq!(
                ConnectionSearch::new(text).matches_abbreviated(&database, "PostgreSQL", path, &tags),
                shown,
                "{text:?}"
            );
        }
        assert!(!ConnectionSearch::new("odb").matches(&database, "PostgreSQL", path, &tags));
        assert!(!ConnectionSearch::new("odb").matches_name("Orders DB"));
    }

    #[test]
    fn a_capital_after_a_small_letter_starts_a_word() {
        assert!(abbreviates("hs", "ClickHouse"));
        assert!(!abbreviates("hs", "clickhouse"));
        assert!(!abbreviates("", "ClickHouse"));
    }
}
