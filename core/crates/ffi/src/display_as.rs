use tablepro_core::display_as::{
    DisplayAsEntry, MAX_EMBEDDED_JSON_BYTES, TimestampUnit, all_uuid_forms, detect_timestamp_unit,
    extract_embedded_json, format_unix_timestamp, parse_unix_timestamp, parse_uuid_text, uuid_from_swapped_time,
};

/// A labelled Display As output entry exposed over FFI.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DisplayAsEntryRecord {
    pub label: String,
    pub value: String,
}

/// Supported Unix epoch units exposed over FFI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TimestampUnitTag {
    Seconds,
    Milliseconds,
    Microseconds,
    Nanoseconds,
}

impl From<DisplayAsEntry> for DisplayAsEntryRecord {
    fn from(entry: DisplayAsEntry) -> Self {
        Self {
            label: entry.label,
            value: entry.value,
        }
    }
}

impl From<TimestampUnitTag> for TimestampUnit {
    fn from(tag: TimestampUnitTag) -> Self {
        match tag {
            TimestampUnitTag::Seconds => Self::Seconds,
            TimestampUnitTag::Milliseconds => Self::Milliseconds,
            TimestampUnitTag::Microseconds => Self::Microseconds,
            TimestampUnitTag::Nanoseconds => Self::Nanoseconds,
        }
    }
}

impl From<TimestampUnit> for TimestampUnitTag {
    fn from(unit: TimestampUnit) -> Self {
        match unit {
            TimestampUnit::Seconds => Self::Seconds,
            TimestampUnit::Milliseconds => Self::Milliseconds,
            TimestampUnit::Microseconds => Self::Microseconds,
            TimestampUnit::Nanoseconds => Self::Nanoseconds,
        }
    }
}

/// Formats UUID forms from text (hyphenated, compact, braced, or URN). Empty if not a UUID.
#[uniffi::export]
pub fn display_as_uuid_text(text: String) -> Vec<DisplayAsEntryRecord> {
    parse_uuid_text(&text)
        .map(|bytes| all_uuid_forms(&bytes).into_iter().map(Into::into).collect())
        .unwrap_or_default()
}

/// Formats UUID forms from 16 raw bytes. When `swapped_time` is true, interprets bytes in MySQL
/// `UUID_TO_BIN(u, 1)` order. Empty if `bytes.len() != 16`.
#[uniffi::export]
pub fn display_as_uuid_bytes(bytes: Vec<u8>, swapped_time: bool) -> Vec<DisplayAsEntryRecord> {
    let canonical = if swapped_time {
        uuid_from_swapped_time(&bytes)
    } else {
        bytes.try_into().ok()
    };
    canonical
        .map(|array| all_uuid_forms(&array).into_iter().map(Into::into).collect())
        .unwrap_or_default()
}

/// Guesses a Unix timestamp's unit from an integer string.
#[uniffi::export]
pub fn display_as_detect_timestamp_unit(text: String) -> Option<TimestampUnitTag> {
    parse_unix_timestamp(&text)
        .and_then(detect_timestamp_unit)
        .map(Into::into)
}

/// Formats an integer Unix timestamp string as ISO-8601 UTC in the requested unit.
#[uniffi::export]
pub fn display_as_unix_timestamp(text: String, unit: TimestampUnitTag) -> Option<String> {
    parse_unix_timestamp(&text).and_then(|value| format_unix_timestamp(value, unit.into()))
}

/// Finds and pretty-prints JSON embedded in text (whole object/array, escaped JSON string, or prose).
#[uniffi::export]
pub fn display_as_embedded_json(text: String) -> Option<String> {
    extract_embedded_json(&text, MAX_EMBEDDED_JSON_BYTES)
}
