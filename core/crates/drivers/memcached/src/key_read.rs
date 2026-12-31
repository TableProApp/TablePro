use tablepro_core::keyspace::{KeyPage, KeyTtl, KeyWindow};
use tablepro_core::meta::KeyKind;
use tablepro_core::query_result::QueryResult;
use tablepro_core::value::Value;
use tablepro_core::{DriverError, StopRequest};

use crate::link::{Link, UNBOUNDED_LINES, send_stoppable};
use crate::protocol::{Command, Reply, VALUE_WINDOW_BYTES, is_valid_key, key_bytes};
use crate::reply_rows::{bytes_cell, integer_column, text_column};

/// One key's value, read with `gets` so the item comes with the flags
/// and the CAS unique. `None` when the key does not exist, or the name
/// is not one key.
///
/// A Memcached value is one opaque blob read whole, so there is no second
/// window: the first megabyte is shown and marked cut when the value is
/// longer. The text protocol has no per-key expiry read, so the tab shows
/// an unknown time to live.
pub(crate) async fn read_key(
    link: &mut Link,
    name: &str,
    _window: &KeyWindow,
    stop: &StopRequest,
) -> Result<Option<KeyPage>, DriverError> {
    let Some(key) = key_bytes(name).filter(|key| is_valid_key(key)) else {
        return Ok(None);
    };
    let command = Command::Get {
        keys: vec![key],
        with_cas: true,
    };
    let reply = send_stoppable(link, &command, UNBOUNDED_LINES, stop).await?;
    let Reply::Values(mut items) = reply else {
        return Err(DriverError::Protocol("a get replied with no values block".to_owned()));
    };
    let Some(item) = items.pop() else {
        return Ok(None);
    };
    let length = item.data.len() as u64;
    let cut = item.data.len() > VALUE_WINDOW_BYTES;
    let rows = QueryResult::new(
        [text_column("value"), integer_column("flags")],
        vec![vec![value_cell(item.data, cut), Value::Int(i64::from(item.flags))]],
    )
    .truncated(cut);
    Ok(Some(KeyPage {
        kind: KeyKind::String,
        type_name: "string".to_owned(),
        ttl: KeyTtl::Unknown,
        length: Some(length),
        rows,
        next: None,
    }))
}

/// The value cut at the window, with a character the cut split dropped so
/// a long text value still reads as text.
fn value_cell(mut bytes: Vec<u8>, cut: bool) -> Value {
    if cut {
        bytes.truncate(VALUE_WINDOW_BYTES);
        if let Err(error) = std::str::from_utf8(&bytes)
            && error.error_len().is_none()
        {
            bytes.truncate(error.valid_up_to());
        }
    }
    bytes_cell(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_value_is_not_cut() {
        assert_eq!(value_cell(b"hello".to_vec(), false), Value::Text("hello".to_owned()));
    }

    #[test]
    fn a_cut_value_drops_a_split_character() {
        let mut bytes = vec![b'a'; VALUE_WINDOW_BYTES - 1];
        bytes.extend_from_slice("é".as_bytes());
        let Value::Text(text) = value_cell(bytes, true) else {
            panic!("a text value read as bytes");
        };
        assert_eq!(text.len(), VALUE_WINDOW_BYTES - 1);
    }
}
