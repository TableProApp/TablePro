use tablepro_core::keyspace::{KeyListing, KeyScan};
use tablepro_core::meta::{KeyKind, ObjectInfo, ObjectKind};
use tablepro_core::{DriverError, StopRequest};

use crate::client::KafkaClient;

/// The topics `scan` asks for, each listed as a stream key. Kafka has no
/// server-side glob over topic names, so the cluster lists them all and
/// the pattern is matched here.
pub(crate) async fn list_topics(
    client: &KafkaClient,
    scan: &KeyScan,
    stop: &StopRequest,
) -> Result<KeyListing, DriverError> {
    if stop.is_requested() {
        return Err(crate::connection::stopped(stop));
    }
    let mut topics = client.list_topics().await?;
    topics.sort_by(|a, b| a.name.cmp(&b.name));
    let limit = scan.limit.get();
    let mut keys = Vec::new();
    let mut matched = 0_usize;
    for topic in topics {
        if topic.name.is_empty() || !matches_pattern(scan.pattern.as_deref(), &topic.name) {
            continue;
        }
        matched += 1;
        if keys.len() < limit {
            keys.push(ObjectInfo {
                schema: None,
                name: topic.name,
                kind: ObjectKind::Key(KeyKind::Stream),
                parent_table: None,
            });
        }
    }
    Ok(KeyListing {
        keys,
        complete: matched <= limit,
    })
}

/// A name against a Redis-style glob, `*` and `?` only. A `None` pattern
/// matches every name. Character classes are not handled yet.
fn matches_pattern(pattern: Option<&str>, name: &str) -> bool {
    let Some(pattern) = pattern else {
        return true;
    };
    glob(pattern.as_bytes(), name.as_bytes())
}

fn glob(pattern: &[u8], name: &[u8]) -> bool {
    match pattern.first() {
        None => name.is_empty(),
        Some(b'*') => glob(&pattern[1..], name) || (!name.is_empty() && glob(pattern, &name[1..])),
        Some(b'\\') => match (pattern.get(1), name.first()) {
            (Some(&escaped), Some(&first)) if escaped == first => glob(&pattern[2..], &name[1..]),
            _ => false,
        },
        Some(&b'?') => !name.is_empty() && glob(&pattern[1..], &name[1..]),
        Some(&first) => name.first() == Some(&first) && glob(&pattern[1..], &name[1..]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_none_pattern_matches_every_topic() {
        assert!(matches_pattern(None, "orders"));
    }

    #[test]
    fn a_glob_matches_its_wildcards() {
        assert!(matches_pattern(Some("order*"), "orders"));
        assert!(matches_pattern(Some("*orders*"), "prod.orders.v2"));
        assert!(!matches_pattern(Some("order?"), "orders.v2"));
        assert!(matches_pattern(Some(r"a\*b"), "a*b"));
        assert!(!matches_pattern(Some(r"a\*b"), "axb"));
    }
}
