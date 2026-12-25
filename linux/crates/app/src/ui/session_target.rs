//! A session as the target of a window action, so a tree row or a toast
//! names the session it acts on rather than the one in front.

use gtk4::glib;
use gtk4::prelude::*;
use tablepro_session::SessionKey;
use uuid::Uuid;

const SAVED: &str = "saved:";
const SAVED_IN: &str = "saved-in:";
const FILE: &str = "file:";

/// `saved:<uuid>`, `saved-in:<uuid>/<database>` or `file:<uri>`. A uuid
/// holds no `/`, so the database after it may hold any.
pub(crate) fn to_variant(key: &SessionKey) -> glib::Variant {
    match key {
        SessionKey::Saved(id) => format!("{SAVED}{id}"),
        SessionKey::SavedIn { id, database } => format!("{SAVED_IN}{id}/{database}"),
        SessionKey::File(uri) => format!("{FILE}{uri}"),
    }
    .to_variant()
}

/// `None` for a target no session key spells.
pub(crate) fn from_variant(value: &glib::Variant) -> Option<SessionKey> {
    parse(value.str()?)
}

// A session and the client a menu item named, which the item opens and no other.
pub(crate) fn with_client(key: &SessionKey, client: &str) -> glib::Variant {
    with_arg(key, client)
}

pub(crate) fn client_from_variant(value: &glib::Variant) -> Option<(SessionKey, String)> {
    arg_from_variant(value)
}

// A session and one of its server's databases, for opening a database row.
pub(crate) fn with_database(key: &SessionKey, database: &str) -> glib::Variant {
    with_arg(key, database)
}

pub(crate) fn database_from_variant(value: &glib::Variant) -> Option<(SessionKey, String)> {
    arg_from_variant(value)
}

fn with_arg(key: &SessionKey, arg: &str) -> glib::Variant {
    let key = to_variant(key).str().unwrap_or_default().to_owned();
    (key, arg.to_owned()).to_variant()
}

fn arg_from_variant(value: &glib::Variant) -> Option<(SessionKey, String)> {
    let (key, arg) = value.get::<(String, String)>()?;
    Some((parse(&key)?, arg))
}

fn parse(text: &str) -> Option<SessionKey> {
    if let Some(id) = text.strip_prefix(SAVED) {
        return Uuid::parse_str(id).ok().map(SessionKey::Saved);
    }
    if let Some(rest) = text.strip_prefix(SAVED_IN) {
        let (id, database) = rest.split_once('/')?;
        return Uuid::parse_str(id).ok().map(|id| SessionKey::SavedIn {
            id,
            database: database.to_owned(),
        });
    }
    text.strip_prefix(FILE)
        .filter(|uri| glib::Uri::peek_scheme(uri).is_some())
        .map(|uri| SessionKey::File(uri.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_round_trips() {
        let keys = [
            SessionKey::Saved(Uuid::new_v4()),
            SessionKey::SavedIn {
                id: Uuid::new_v4(),
                database: "sales/2026".to_owned(),
            },
            SessionKey::File("file:///home/u/R%26D/sales.db".to_owned()),
            SessionKey::File("file:///srv/caf%C3%A9.sqlite3".to_owned()),
        ];

        for key in keys {
            assert_eq!(from_variant(&to_variant(&key)), Some(key.clone()));
            assert_eq!(
                client_from_variant(&with_client(&key, "psql")),
                Some((key, "psql".to_owned()))
            );
        }
    }

    #[test]
    fn the_target_is_a_string() {
        let id = Uuid::new_v4();

        let target = to_variant(&SessionKey::Saved(id));

        assert_eq!(target.str(), Some(format!("saved:{id}").as_str()));
        assert_eq!(
            to_variant(&SessionKey::File("file:///srv/app.db".to_owned())).str(),
            Some("file:file:///srv/app.db")
        );
    }

    #[test]
    fn what_is_not_a_key_names_no_session() {
        for text in [
            "",
            "saved:",
            "saved:not-a-uuid",
            "file:",
            "table:users",
            "file:///srv/app.db",
        ] {
            assert_eq!(from_variant(&text.to_variant()), None, "{text}");
        }
        assert_eq!(from_variant(&7u32.to_variant()), None);
    }
}
