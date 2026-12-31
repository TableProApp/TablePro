use std::collections::HashSet;

use tablepro_core::keyspace::{KeyListing, KeyScan};
use tablepro_core::meta::{KeyKind, ObjectInfo, ObjectKind};
use tablepro_core::{DriverError, StopRequest};

use crate::link::{Link, send_stoppable};
use crate::protocol::{Command, Reply, ServerErrorKind, is_valid_key, key_text, percent_decode};

/// The keys `scan` asks for, read with `lru_crawler metadump`, which
/// walks every item without holding the server, or `stats cachedump` on
/// a server too old for the crawler or started with it off.
///
/// Memcached matches no pattern on the server, so the glob is applied
/// here. A `cachedump` listing is a per-slab sample the server caps, so
/// it is never reported complete.
pub(crate) async fn scan_keys(link: &mut Link, scan: &KeyScan, stop: &StopRequest) -> Result<KeyListing, DriverError> {
    let limit = scan.limit.get();
    let (mut names, mut complete) = match metadump(link, limit, stop).await {
        Ok(found) => found,
        // A server without the crawler refuses metadump; one still busy
        // crawling, or one that wants a login, is the user's to see.
        Err(DriverError::Server(diagnostics)) if !is_busy(&diagnostics) => cachedump(link, limit, stop).await?,
        Err(error) => return Err(error),
    };
    if let Some(pattern) = &scan.pattern {
        names.retain(|name| glob_matches(pattern, &String::from_utf8_lossy(name)));
    }
    if names.len() > limit {
        names.truncate(limit);
        complete = false;
    }
    let keys = names
        .into_iter()
        .map(|name| ObjectInfo {
            schema: None,
            name: key_text(&name),
            kind: ObjectKind::Key(KeyKind::String),
            parent_table: None,
        })
        .collect();
    Ok(KeyListing { keys, complete })
}

async fn metadump(link: &mut Link, limit: usize, stop: &StopRequest) -> Result<(Vec<Vec<u8>>, bool), DriverError> {
    let command = Command::Metadump {
        selector: "all".to_owned(),
    };
    let Reply::Lines { lines, truncated } = send_stoppable(link, &command, limit, stop).await? else {
        return Ok((Vec::new(), true));
    };
    let mut names = Vec::new();
    for line in &lines {
        if let Some(key) = metadump_key(line) {
            names.push(key);
        }
    }
    Ok((names, !truncated))
}

async fn cachedump(link: &mut Link, limit: usize, stop: &StopRequest) -> Result<(Vec<Vec<u8>>, bool), DriverError> {
    let items = Command::Stats {
        arguments: vec!["items".to_owned()],
    };
    let Reply::Lines { lines, .. } = send_stoppable(link, &items, usize::MAX, stop).await? else {
        return Ok((Vec::new(), false));
    };
    let mut names = Vec::new();
    let mut seen: HashSet<Vec<u8>> = HashSet::new();
    for slab in slab_classes(&lines) {
        let dump = Command::Stats {
            arguments: vec!["cachedump".to_owned(), slab.to_string(), "0".to_owned()],
        };
        let Reply::Lines { lines, .. } = send_stoppable(link, &dump, limit, stop).await? else {
            continue;
        };
        for line in &lines {
            if let Some(key) = cachedump_key(line)
                && seen.insert(key.clone())
            {
                names.push(key);
            }
        }
        if names.len() >= limit {
            names.truncate(limit);
            break;
        }
    }
    // A cachedump is a per-slab sample, so it is never the whole keyspace.
    Ok((names, false))
}

fn is_busy(diagnostics: &tablepro_core::ServerDiagnostics) -> bool {
    diagnostics.message.starts_with(ServerErrorKind::Busy.code())
}

/// One line of `lru_crawler metadump`: `key=a%3A1 exp=-1 la=... cls=1
/// size=71 flags=5`. The key is URL-encoded. A key that holds a space or
/// a control character, which only the binary protocol can store, is left
/// out, since a text command could not carry it.
pub(crate) fn metadump_key(line: &str) -> Option<Vec<u8>> {
    let encoded = line.split(' ').find_map(|part| part.strip_prefix("key="))?;
    let key = percent_decode(encoded)?;
    is_valid_key(&key).then_some(key)
}

/// One line of `stats cachedump`: `ITEM user:42 [5 b; 1793500167 s]`.
pub(crate) fn cachedump_key(line: &str) -> Option<Vec<u8>> {
    let rest = line.strip_prefix("ITEM ")?;
    let open = rest.rfind('[')?;
    let key = rest[..open].trim();
    (!key.is_empty() && is_valid_key(key.as_bytes())).then(|| key.as_bytes().to_vec())
}

/// The slab classes `stats items` reports as holding items.
pub(crate) fn slab_classes(lines: &[String]) -> Vec<u32> {
    let mut classes: Vec<u32> = Vec::new();
    for line in lines {
        let mut parts = line.splitn(3, ' ');
        if parts.next() != Some("STAT") {
            continue;
        }
        let Some(name) = parts.next() else { continue };
        let count = parts.next().and_then(|value| value.parse::<u64>().ok()).unwrap_or(0);
        // `items:<class>:number <count>`.
        let mut fields = name.split(':');
        if fields.next() == Some("items")
            && let Some(id) = fields.next().and_then(|id| id.parse::<u32>().ok())
            && fields.next() == Some("number")
            && count > 0
            && !classes.contains(&id)
        {
            classes.push(id);
        }
    }
    classes.sort_unstable();
    classes
}

/// Whether `key` matches the glob `pattern`: `*` any run, `?` one
/// character, `[...]` a set, and `\` an escape, as the key search builds
/// them.
pub(crate) fn glob_matches(pattern: &str, key: &str) -> bool {
    glob(&pattern.chars().collect::<Vec<_>>(), &key.chars().collect::<Vec<_>>())
}

fn glob(pattern: &[char], key: &[char]) -> bool {
    match pattern.split_first() {
        None => key.is_empty(),
        Some(('*', rest)) => (0..=key.len()).any(|skip| glob(rest, &key[skip..])),
        Some(('?', rest)) => !key.is_empty() && glob(rest, &key[1..]),
        Some(('[', rest)) => match (key.split_first(), class(rest)) {
            (Some((head, key_rest)), Some((set, negate, after))) => {
                set.contains(head) != negate && glob(after, key_rest)
            }
            _ => false,
        },
        Some(('\\', rest)) => match (rest.split_first(), key.split_first()) {
            (Some((escaped, pattern_rest)), Some((head, key_rest))) if escaped == head => glob(pattern_rest, key_rest),
            _ => false,
        },
        Some((literal, rest)) => match key.split_first() {
            Some((head, key_rest)) if head == literal => glob(rest, key_rest),
            _ => false,
        },
    }
}

// The members of a `[...]` set, whether it is negated, and the pattern past the closing bracket.
fn class(pattern: &[char]) -> Option<(Vec<char>, bool, &[char])> {
    let (negate, mut rest) = match pattern.split_first() {
        Some(('^', rest)) => (true, rest),
        _ => (false, pattern),
    };
    let mut set = Vec::new();
    loop {
        match rest.split_first() {
            Some((']', after)) if !set.is_empty() => return Some((set, negate, after)),
            Some((member, after)) => {
                set.push(*member);
                rest = after;
            }
            None => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_metadump_line_decodes_its_key() {
        assert_eq!(
            metadump_key("key=user%3A1 exp=-1 cls=1 size=5 flags=0").as_deref(),
            Some(&b"user:1"[..])
        );
        assert_eq!(metadump_key("key=has%20space exp=-1"), None);
        assert_eq!(metadump_key("no key here"), None);
    }

    #[test]
    fn a_cachedump_line_takes_the_key_between_item_and_the_bracket() {
        assert_eq!(
            cachedump_key("ITEM user:42 [5 b; 1793500167 s]").as_deref(),
            Some(&b"user:42"[..])
        );
        assert_eq!(cachedump_key("END"), None);
    }

    #[test]
    fn stats_items_names_each_slab_with_items() {
        let lines = vec![
            "STAT items:1:number 3".to_owned(),
            "STAT items:1:age 60".to_owned(),
            "STAT items:5:number 0".to_owned(),
            "STAT items:7:number 2".to_owned(),
        ];

        assert_eq!(slab_classes(&lines), vec![1, 7]);
    }

    #[test]
    fn a_glob_matches_wildcards_and_sets() {
        assert!(glob_matches("user:*", "user:42"));
        assert!(!glob_matches("user:*", "order:42"));
        assert!(glob_matches("h?llo", "hello"));
        assert!(!glob_matches("h?llo", "hllo"));
        assert!(glob_matches("ab[cd]", "abc"));
        assert!(!glob_matches("ab[cd]", "abe"));
        assert!(glob_matches("ab[^x]", "aby"));
        assert!(glob_matches(r"a\*b", "a*b"));
        assert!(!glob_matches(r"a\*b", "axb"));
        assert!(glob_matches("*", "anything"));
    }
}
