// The move marker (0054, Moving between providers): the first device that moves a record from iCloud to TablePro Sync
// writes it into the record as an inert reserved member the server never reads (0051, Move markers). It names the
// CloudKit copy the record moved from by a digest of that copy's archived system fields and of each member's JSON, so
// a later mover merges against that copy and tells a deletion made on iCloud after the move from a record that never
// was on iCloud. A pull takes it out of the record, so no store, base or patch ever holds it.

use std::collections::BTreeMap;

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::kind::Kind;
use crate::merge::{DRIVER_FIELDS, field_units};

pub const MEMBER: &str = "moved_from_icloud";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveMarker {
    // Hex SHA-256 of the copy's archived system fields.
    pub tag: String,
    // Hex SHA-256 of each top-level member's JSON text, as `serde_json` writes it with members in key order.
    pub fields: BTreeMap<String, String>,
    // Hex SHA-256 of each unit of a member that merges by units, a connection's driver fields (core ADR 0147). Builds
    // before 0147 write none and ignore the member, so they merge it whole.
    pub units: BTreeMap<String, Vec<String>>,
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn member_digest(value: &Value) -> String {
    digest(value.to_string().as_bytes())
}

// By entry id, so two copies that list the same entries in another order hold the same unit.
pub(crate) fn unit_digest(entries: &[&Value]) -> String {
    let mut sorted = entries.to_vec();
    sorted.sort_by_key(|entry| entry.get("id").and_then(Value::as_str));
    member_digest(&Value::Array(sorted.into_iter().cloned().collect()))
}

impl MoveMarker {
    // The CloudKit copy as a device's base holds it: its wire members and its archived system fields. A connection
    // without driver fields still gets its empty units, so its marker never reads as one from a build before them.
    pub fn of(kind: Kind, fields: &Value, system_fields: &[u8]) -> Self {
        let Value::Object(members) = fields else {
            return Self {
                tag: digest(system_fields),
                fields: BTreeMap::new(),
                units: BTreeMap::new(),
            };
        };
        let units = match kind {
            Kind::Connection => field_units(members.get(DRIVER_FIELDS))
                .map(|units| {
                    (
                        DRIVER_FIELDS.to_owned(),
                        units.iter().map(|unit| unit_digest(unit)).collect(),
                    )
                })
                .into_iter()
                .collect(),
            _ => BTreeMap::new(),
        };
        Self {
            tag: digest(system_fields),
            fields: members
                .iter()
                .map(|(name, value)| (name.clone(), member_digest(value)))
                .collect(),
            units,
        }
    }

    pub fn to_value(&self) -> Value {
        let fields: Map<String, Value> = self
            .fields
            .iter()
            .map(|(name, digest)| (name.clone(), Value::String(digest.clone())))
            .collect();
        let mut marker = serde_json::json!({"tag": self.tag, "fields": fields});
        if !self.units.is_empty() {
            marker["units"] = serde_json::json!(self.units);
        }
        marker
    }

    // A member of another shape reads as no marker. A unit list of another shape reads as none, so that member merges
    // whole, as a build before units merges it.
    pub fn parse(value: &Value) -> Option<Self> {
        let tag = value.get("tag")?.as_str()?.to_owned();
        let Value::Object(members) = value.get("fields")? else {
            return None;
        };
        let fields = members
            .iter()
            .map(|(name, digest)| Some((name.clone(), digest.as_str()?.to_owned())))
            .collect::<Option<BTreeMap<_, _>>>()?;
        let units = match value.get("units") {
            Some(Value::Object(units)) => Some(units),
            _ => None,
        };
        let units = units
            .into_iter()
            .flatten()
            .filter_map(|(name, digests)| {
                let digests = digests
                    .as_array()?
                    .iter()
                    .map(|digest| digest.as_str().map(str::to_owned))
                    .collect::<Option<Vec<_>>>()?;
                Some((name.clone(), digests))
            })
            .collect();
        Some(Self { tag, fields, units })
    }

    // The unit digests of `member` in the marked copy, None where the marker merges it whole.
    pub(crate) fn units_of(&self, member: &str, count: usize) -> Option<&[String]> {
        self.units
            .get(member)
            .map(Vec::as_slice)
            .filter(|digests| digests.len() == count)
    }

    // Whether `value` is the marked copy's value of `member`. A member the copy lacked matches only its absence.
    pub fn holds(&self, member: &str, value: Option<&Value>) -> bool {
        match (self.fields.get(member), value) {
            (Some(held), Some(value)) => *held == member_digest(value),
            (None, None) => true,
            _ => false,
        }
    }

    pub fn members(&self) -> impl Iterator<Item = &String> {
        self.fields.keys()
    }

    // Whether the copy with these archived system fields is the one the marker names.
    pub fn names(&self, system_fields: &[u8]) -> bool {
        self.tag == digest(system_fields)
    }
}

// Takes the marker out of a pulled record's fields. A member that does not parse goes too, and reads as no marker.
pub fn strip(fields: &mut Value) -> Option<MoveMarker> {
    let Value::Object(members) = fields else {
        return None;
    };
    members.remove(MEMBER).and_then(|marker| MoveMarker::parse(&marker))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_marker_reads_back_and_holds_each_member_of_the_copy_it_names() {
        let copy = json!({"name": "Prod", "sort_order": 1, "ssh_config": {"host": "h", "port": 22}});
        let marker = MoveMarker::of(Kind::Connection, &copy, b"system fields");

        let read = MoveMarker::parse(&marker.to_value()).unwrap();

        assert_eq!(read, marker);
        assert!(marker.holds("name", Some(&json!("Prod"))));
        assert!(marker.holds("ssh_config", Some(&json!({"port": 22, "host": "h"}))));
        assert!(!marker.holds("name", Some(&json!("Prod 2"))));
        assert!(!marker.holds("name", None));
        assert!(marker.holds("icon_name", None));
        assert!(!marker.holds("icon_name", Some(&json!("database"))));
        assert_eq!(marker.tag, hex::encode(Sha256::digest(b"system fields")));
        assert!(marker.names(b"system fields"));
        assert!(!marker.names(b"a later save"));
    }

    #[test]
    fn a_connection_s_marker_holds_its_driver_fields_by_unit_and_others_keep_the_earlier_shape() {
        let entry = |id: &str, value: &str| json!({"id": id, "value": value});
        let connection = json!({"name": "Sales", "additional_fields": [
            entry("duckdbMode", "local"),
            entry("duckdbFilePath", "/srv/a.duckdb"),
            entry("duckdbAllowFileAccess", "true"),
            entry("duckdbFileAccessPath", "/srv/a.duckdb"),
        ]});
        let reordered = json!([
            entry("duckdbFileAccessPath", "/srv/a.duckdb"),
            entry("duckdbAllowFileAccess", "true"),
        ]);
        let group = json!({"name": "Prod", "additional_fields": []});

        let marker = MoveMarker::of(Kind::Connection, &connection, b"tag");
        let other_kind = MoveMarker::of(Kind::Group, &group, b"tag");
        let not_a_list = MoveMarker::of(Kind::Connection, &json!({"additional_fields": "x"}), b"tag");

        let units = marker.units_of("additional_fields", 3).unwrap();
        let held = |value: &Value| unit_digest(&value.as_array().unwrap().iter().collect::<Vec<_>>());
        assert_eq!(units[0], held(&json!([entry("duckdbFilePath", "/srv/a.duckdb")])));
        assert_eq!(units[1], held(&reordered));
        assert_eq!(units[2], held(&json!([entry("duckdbMode", "local")])));
        assert_eq!(MoveMarker::parse(&marker.to_value()), Some(marker.clone()));
        assert!(other_kind.units.is_empty() && not_a_list.units.is_empty());
        assert!(matches!(other_kind.to_value(), Value::Object(marker) if marker.len() == 2));
        let mut odd = marker.to_value();
        odd["units"] = json!({"additional_fields": "not a list", "name": [1]});
        assert_eq!(MoveMarker::parse(&odd).map(|read| read.units.is_empty()), Some(true));
    }

    #[test]
    fn a_pull_strips_the_marker_and_one_of_another_shape_reads_as_none() {
        let marker = MoveMarker::of(Kind::Connection, &json!({"name": "Prod"}), b"tag");
        let mut marked = json!({"name": "Prod", "moved_from_icloud": marker.to_value()});
        let mut malformed = json!({"name": "Prod", "moved_from_icloud": "not a marker"});

        assert_eq!(strip(&mut marked), Some(marker));
        assert_eq!(marked, json!({"name": "Prod"}));
        assert_eq!(strip(&mut malformed), None);
        assert_eq!(malformed, json!({"name": "Prod"}));
    }
}
