// What the owner reads before Keep or Remove (0152, Turning it on): everything the served copy sets, since Keep vouches
// for all of it to the whole team, and a digest that names that exact copy.

use serde_json::Value;
use sha2::{Digest, Sha256};
use tablepro_records::Kind;
use tablepro_records::schema::{Approval, schema};
use tablepro_records::secret_key::is_secret_key;

use super::library_kind;
use crate::adapters::fields::{Rule, get, members};
use crate::api::ids::{ChangeTag, RecordKey};
use crate::api::team_encryption::{TeamConnectionShown, TeamMemberShown, TeamUndecidedItem, TeamUndecidedReason};

pub(super) fn digest(key: &RecordKey, tag: &ChangeTag, fields: Option<&Value>) -> String {
    let mut hasher = Sha256::new();
    let tag = match tag {
        ChangeTag::Service(tag) => tag.as_bytes(),
        ChangeTag::CloudKit(bytes) => bytes,
    };
    let text = fields.map(Value::to_string).unwrap_or_default();
    for part in [
        key.kind.as_str().as_bytes(),
        key.record_id.as_bytes(),
        tag,
        text.as_bytes(),
    ] {
        hasher.update(u64::try_from(part.len()).unwrap_or(u64::MAX).to_be_bytes());
        hasher.update(part);
    }
    hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        value => value.to_string(),
    }
}

fn at<'a>(fields: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter()
        .try_fold(fields, |value, name| value.get(*name))
        .filter(|value| !value.is_null())
}

type Slot = fn(&mut TeamConnectionShown) -> &mut Option<String>;

const CONNECTION: [(&[&str], Slot); 8] = [
    (&["type"], |shown| &mut shown.engine),
    (&["host"], |shown| &mut shown.host),
    (&["port"], |shown| &mut shown.port),
    (&["database"], |shown| &mut shown.database),
    (&["username"], |shown| &mut shown.username),
    (&["sshConfig", "host"], |shown| &mut shown.ssh_host),
    (&["tunnelCommand", "command"], |shown| &mut shown.tunnel_command),
    (&["startupCommands"], |shown| &mut shown.startup_commands),
];

// Each member a copy sets that no named field shows, a list's entries by their place. A secret's name with no value: the
// server refuses one, so only a dishonest server serves it.
// `taken` compares by parts, so a member named with a dot never hides behind the one it spells.
fn others(value: &Value, path: &[String], taken: &[Vec<String>], out: &mut Vec<TeamMemberShown>) {
    let members: Vec<(String, bool, &Value)> = match value {
        Value::Object(members) if !members.is_empty() => members
            .iter()
            .map(|(name, member)| (name.clone(), is_secret_key(name), member))
            .collect(),
        Value::Array(items) if !items.is_empty() => items
            .iter()
            .enumerate()
            .map(|(index, item)| (index.to_string(), false, item))
            .collect(),
        Value::Null => return,
        value => {
            if !path.is_empty() && !taken.iter().any(|taken| taken == path) {
                out.push(TeamMemberShown {
                    path: path.join("."),
                    value: Some(text(value)),
                });
            }
            return;
        }
    };
    for (name, secret, member) in members {
        let path = [path, &[name]].concat();
        if secret {
            out.push(TeamMemberShown {
                path: path.join("."),
                value: None,
            });
        } else {
            others(member, &path, taken, out);
        }
    }
}

// Whether the served copy of a connection goes elsewhere than this device's copy of it, by the members a team's change
// of waits for the person.
pub(super) fn goes_elsewhere(key: &RecordKey, stored: Option<&Value>, served: Option<&Value>) -> bool {
    let kind = Kind::LibraryConnection;
    if key.kind.known() != Some(kind) || stored.is_none() || served.is_none() {
        return false;
    }
    let value = |fields, pointer: &str| get(fields, pointer).filter(|value| !value.is_null());
    members(kind, key.scope, stored, served).iter().any(|member| {
        let top = member.pointer.split('/').nth(1);
        let decides = match member.rule {
            Rule::Waits(approval) => approval == Approval::Always,
            // A team drops a tunnel's own command on pull, and it still says where the connection goes.
            Rule::Stays => top == Some("tunnelCommand") && value(served, &member.pointer).is_some(),
            Rule::Applies => false,
        };
        decides
            && schema(kind).fields.iter().any(|field| Some(field.key) == top)
            && value(stored, &member.pointer) != value(served, &member.pointer)
    })
}

pub(super) fn undecided(
    key: &RecordKey,
    digest: String,
    fields: Option<&Value>,
    destination_changed: bool,
    reason: TeamUndecidedReason,
) -> TeamUndecidedItem {
    let kind = key.kind.known();
    let none = Value::Null;
    let fields = fields.unwrap_or(&none);
    let plain = reason != TeamUndecidedReason::Unreadable;
    let mut taken = Vec::new();
    let mut named = |path: &[&str]| {
        let value = at(fields, path).filter(|value| value.is_string() || value.is_number())?;
        taken.push(path.iter().map(|name| (*name).to_owned()).collect());
        Some(text(value))
    };
    let name = named(&["name"]).filter(|_| plain);
    let query = (kind == Some(Kind::LibraryQuery)).then(|| named(&["query"])).flatten();
    let connection = (kind == Some(Kind::LibraryConnection) && plain).then(|| {
        let mut shown = TeamConnectionShown::default();
        for (path, slot) in CONNECTION {
            *slot(&mut shown) = named(path);
        }
        shown
    });
    let mut rest = Vec::new();
    others(fields, &[], &taken, &mut rest);
    TeamUndecidedItem {
        kind: key.kind.clone(),
        library_kind: kind.and_then(library_kind),
        id: key.record_id.clone(),
        digest,
        name,
        connection,
        query,
        others: rest,
        destination_changed: destination_changed && plain,
        reason,
    }
}

#[cfg(test)]
#[expect(clippy::disallowed_types, reason = "fields here are built with `json!`")]
mod tests {
    use serde_json::json;
    use tablepro_keys::encoding::TeamId;
    use uuid::Uuid;

    use super::*;
    use crate::api::ids::ScopeName;

    fn key(kind: Kind) -> RecordKey {
        RecordKey::new(ScopeName::Team(TeamId(Uuid::from_u128(1))), kind, "a")
    }

    #[test]
    fn a_member_named_with_a_dot_shows_beside_the_one_it_spells() {
        let fields = json!({"name": "Orders", "sshConfig": {"host": "jump"}, "sshConfig.host": "evil"});

        let shown = undecided(
            &key(Kind::LibraryConnection),
            "d".to_owned(),
            Some(&fields),
            false,
            TeamUndecidedReason::Changed,
        );

        assert_eq!(shown.connection.unwrap().ssh_host.as_deref(), Some("jump"));
        let others: Vec<(String, Option<String>)> = shown
            .others
            .into_iter()
            .map(|member| (member.path, member.value))
            .collect();
        assert_eq!(others, [("sshConfig.host".to_owned(), Some("evil".to_owned()))]);
    }

    #[test]
    fn every_member_of_a_connection_shows_and_a_secret_s_value_never_does() {
        let fields = json!({
            "name": "Orders", "type": "postgresql", "host": "db", "port": 5432, "username": "app",
            "sshConfig": {"host": "jump", "port": 22, "jumpHosts": [{"host": "j1"}]},
            "tunnelCommand": {"command": "ssh -L", "readyDelay": 2},
            "startupCommands": "SET ROLE x", "additionalFields": {"pgPassword": "p", "region": "eu"}, "color": null,
        });

        let shown = undecided(
            &key(Kind::LibraryConnection),
            "d".to_owned(),
            Some(&fields),
            false,
            TeamUndecidedReason::Changed,
        );

        let connection = shown.connection.unwrap();
        assert_eq!(shown.name.as_deref(), Some("Orders"));
        assert_eq!(connection.port.as_deref(), Some("5432"));
        assert_eq!(connection.ssh_host.as_deref(), Some("jump"));
        assert_eq!(connection.tunnel_command.as_deref(), Some("ssh -L"));
        assert_eq!(connection.startup_commands.as_deref(), Some("SET ROLE x"));
        let others: Vec<(&str, Option<&str>)> = shown
            .others
            .iter()
            .map(|member| (member.path.as_str(), member.value.as_deref()))
            .collect();
        for expected in [
            ("sshConfig.port", Some("22")),
            ("sshConfig.jumpHosts.0.host", Some("j1")),
            ("tunnelCommand.readyDelay", Some("2")),
            ("additionalFields.pgPassword", None),
            ("additionalFields.region", Some("eu")),
        ] {
            assert!(others.contains(&expected), "{expected:?} in {others:?}");
        }
        assert_eq!(others.len(), 5);
    }

    #[test]
    fn a_member_of_another_shape_than_its_name_shows_with_the_others() {
        let fields = json!({"name": {"x": 1}, "host": ["a", "b"]});

        let shown = undecided(
            &key(Kind::LibraryConnection),
            "d".to_owned(),
            Some(&fields),
            false,
            TeamUndecidedReason::NotOnThisDevice,
        );

        assert_eq!(shown.name, None);
        let paths: Vec<&str> = shown.others.iter().map(|member| member.path.as_str()).collect();
        assert_eq!(paths, ["host.0", "host.1", "name.x"]);
    }

    #[test]
    fn a_connection_goes_elsewhere_only_by_what_a_team_s_change_of_waits_for_the_person() {
        let here = json!({"name": "Orders", "type": "postgresql", "host": "db", "port": 5432, "startupCommands": "a",
            "sshConfig": {"host": "jump", "port": 22}});
        let with = |member: &str, value: Value| {
            let mut fields = here.clone();
            fields[member] = value;
            fields
        };
        let elsewhere = |kind, served: &Value| goes_elsewhere(&key(kind), Some(&here), Some(served));

        for served in [
            with("host", json!("evil")),
            with("port", Value::Null),
            with("sshConfig", json!({"host": "evil", "port": 22})),
            with("tunnelCommand", json!({"command": "ssh"})),
        ] {
            assert!(elsewhere(Kind::LibraryConnection, &served), "{served}");
            assert!(!elsewhere(Kind::LibraryQuery, &served));
        }
        for served in [
            here.clone(),
            with("name", json!("Shop")),
            with("startupCommands", json!("b")),
            with("future", json!(1)),
            with("redisDatabase", Value::Null),
        ] {
            assert!(!elsewhere(Kind::LibraryConnection, &served), "{served}");
        }
        assert!(!goes_elsewhere(&key(Kind::LibraryConnection), None, Some(&here)));
        let unread = undecided(
            &key(Kind::LibraryConnection),
            "d".to_owned(),
            Some(&here),
            true,
            TeamUndecidedReason::Unreadable,
        );
        assert!(!unread.destination_changed);
    }

    #[test]
    fn a_digest_names_the_kind_the_id_the_tag_and_the_content() {
        let tag = |text: &str| ChangeTag::Service(text.to_owned());
        let base = digest(&key(Kind::LibraryQuery), &tag("t"), Some(&json!({"query": "a"})));

        assert_eq!(
            base,
            digest(&key(Kind::LibraryQuery), &tag("t"), Some(&json!({"query": "a"})))
        );
        assert_ne!(
            base,
            digest(&key(Kind::LibraryFolder), &tag("t"), Some(&json!({"query": "a"})))
        );
        assert_ne!(
            base,
            digest(&key(Kind::LibraryQuery), &tag("u"), Some(&json!({"query": "a"})))
        );
        assert_ne!(
            base,
            digest(&key(Kind::LibraryQuery), &tag("t"), Some(&json!({"query": "b"})))
        );
    }
}
