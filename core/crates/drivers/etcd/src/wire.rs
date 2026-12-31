//! The etcd v3 gRPC-gateway speaks JSON with keys and values base64
//! encoded. These are the few messages the driver sends and reads, and
//! the key-range arithmetic etcd uses in place of a glob.

use serde::{Deserialize, Serialize};

/// Keys and values cross the gateway as base64 strings.
pub(crate) mod b64 {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserialize as _, Deserializer, Serializer};

    pub(crate) fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD.encode(bytes))
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(deserializer)?;
        STANDARD.decode(text.as_bytes()).map_err(serde::de::Error::custom)
    }
}

/// The same for a field that may be absent, as `value` is when a range
/// asked only for keys.
pub(crate) mod b64_opt {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserialize as _, Deserializer, Serializer};

    pub(crate) fn serialize<S: Serializer>(bytes: &Option<Vec<u8>>, serializer: S) -> Result<S::Ok, S::Error> {
        match bytes {
            Some(bytes) => serializer.serialize_str(&STANDARD.encode(bytes)),
            None => serializer.serialize_none(),
        }
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Vec<u8>>, D::Error> {
        let text = Option::<String>::deserialize(deserializer)?;
        text.map(|text| STANDARD.decode(text.as_bytes()))
            .transpose()
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct RangeRequest {
    #[serde(with = "b64")]
    pub key: Vec<u8>,
    #[serde(
        rename = "range_end",
        skip_serializing_if = "Option::is_none",
        serialize_with = "b64_opt::serialize"
    )]
    pub range_end: Option<Vec<u8>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<i64>,
    #[serde(rename = "keys_only", skip_serializing_if = "Option::is_none")]
    pub keys_only: Option<bool>,
    #[serde(rename = "count_only", skip_serializing_if = "Option::is_none")]
    pub count_only: Option<bool>,
}

impl RangeRequest {
    pub(crate) fn single(key: Vec<u8>) -> Self {
        Self {
            key,
            range_end: None,
            limit: None,
            keys_only: None,
            count_only: None,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct KeyValue {
    #[serde(with = "b64")]
    pub key: Vec<u8>,
    #[serde(default, deserialize_with = "b64_opt::deserialize")]
    pub value: Option<Vec<u8>>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(rename = "create_revision", default)]
    pub create_revision: Option<String>,
    #[serde(rename = "mod_revision", default)]
    pub mod_revision: Option<String>,
    #[serde(default)]
    pub lease: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct RangeResponse {
    #[serde(default)]
    pub kvs: Vec<KeyValue>,
    #[serde(default)]
    pub count: Option<String>,
    #[serde(default)]
    pub more: bool,
}

#[derive(Debug, Serialize)]
pub(crate) struct PutRequest {
    #[serde(with = "b64")]
    pub key: Vec<u8>,
    #[serde(with = "b64")]
    pub value: Vec<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lease: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct DeleteRequest {
    #[serde(with = "b64")]
    pub key: Vec<u8>,
    #[serde(
        rename = "range_end",
        skip_serializing_if = "Option::is_none",
        serialize_with = "b64_opt::serialize"
    )]
    pub range_end: Option<Vec<u8>>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct DeleteResponse {
    #[serde(default)]
    pub deleted: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct StatusResponse {
    #[serde(default)]
    pub version: Option<String>,
    #[serde(rename = "dbSize", default)]
    pub db_size: Option<String>,
    #[serde(default)]
    pub leader: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct AuthRequest<'a> {
    pub name: &'a str,
    pub password: &'a str,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct AuthResponse {
    #[serde(default)]
    pub token: Option<String>,
}

/// The exclusive end of the range that holds every key starting with
/// `prefix`: the prefix with its last byte below 0xff raised by one. A
/// prefix of all 0xff, or the empty prefix, ranges to the end of the
/// keyspace, which etcd writes as a single zero byte.
pub(crate) fn range_end_for_prefix(prefix: &[u8]) -> Vec<u8> {
    let mut end = prefix.to_vec();
    while let Some(last) = end.last_mut() {
        if *last < 0xff {
            *last += 1;
            return end;
        }
        end.pop();
    }
    vec![0]
}

/// The key and range end that cover the whole keyspace.
pub(crate) fn all_keys() -> (Vec<u8>, Vec<u8>) {
    (vec![0], vec![0])
}

/// The smallest key greater than `key`, for the next page of a range.
pub(crate) fn next_key(key: &[u8]) -> Vec<u8> {
    let mut next = key.to_vec();
    next.push(0);
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prefix_ranges_up_to_the_next_key() {
        assert_eq!(range_end_for_prefix(b"user/"), b"user0".to_vec());
        assert_eq!(range_end_for_prefix(b"ab\xff"), b"ac".to_vec());
        assert_eq!(range_end_for_prefix(b"\xff\xff"), vec![0]);
        assert_eq!(range_end_for_prefix(b""), vec![0]);
    }

    #[test]
    fn the_whole_keyspace_is_a_zero_byte_range() {
        assert_eq!(all_keys(), (vec![0], vec![0]));
    }

    #[test]
    fn a_range_request_encodes_its_key_as_base64() {
        let request = RangeRequest {
            range_end: Some(range_end_for_prefix(b"k")),
            limit: Some(10),
            keys_only: Some(true),
            ..RangeRequest::single(b"k".to_vec())
        };

        let json = serde_json::to_value(&request).unwrap();
        assert_eq!(json["key"], "aw=="); // base64 of "k"
        assert_eq!(json["range_end"], "bA=="); // base64 of "l"
        assert_eq!(json["limit"], 10);
        assert_eq!(json["keys_only"], true);
        assert!(json.get("count_only").is_none());
    }

    #[test]
    fn a_range_response_decodes_base64_keys_and_values() {
        let response: RangeResponse = serde_json::from_str(
            r#"{"kvs":[{"key":"aw==","value":"dg==","mod_revision":"7"}],"count":"1","more":false}"#,
        )
        .unwrap();

        assert_eq!(response.kvs.len(), 1);
        assert_eq!(response.kvs[0].key, b"k");
        assert_eq!(response.kvs[0].value.as_deref(), Some(&b"v"[..]));
        assert_eq!(response.kvs[0].mod_revision.as_deref(), Some("7"));
        assert_eq!(response.count.as_deref(), Some("1"));
        assert!(!response.more);
    }
}
