use super::packet::{IdKind, JdwpError, Reader};
#[cfg(test)]
use crate::debugger::unit::type_name;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Method {
    pub(super) id: u64,
    pub(super) name: String,
    pub(super) signature: String,
}

impl Method {
    pub(super) fn read_list(mut reader: Reader<'_>) -> Result<Vec<Self>, JdwpError> {
        let least = reader.sizes.method + 12;
        (0..reader.count(least)?)
            .map(|_| {
                let method = Self {
                    id: reader.id(IdKind::Method)?,
                    name: reader.string()?,
                    signature: reader.string()?,
                };
                let _modifiers = reader.i32()?;
                Ok(method)
            })
            .collect()
    }

    #[cfg(test)]
    pub(super) fn argument_types(&self) -> Vec<String> {
        let (_, arguments) = self.signature.split_once('(').unwrap_or_default();
        let (arguments, _) = arguments.split_once(')').unwrap_or_default();
        arguments.split_inclusive(';').map(type_name).collect()
    }
}

// Oracle's code index is the source line, and lines are still read through the table.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct LineTable {
    // By code index.
    entries: Vec<(i64, u32)>,
}

impl LineTable {
    pub(super) fn read(mut reader: Reader<'_>) -> Result<Self, JdwpError> {
        let _start = reader.i64()?;
        let _end = reader.i64()?;
        let mut entries = (0..reader.count(12)?)
            .map(|_| {
                let index = reader.i64()?;
                let line = u32::try_from(reader.i32()?).map_err(|_| JdwpError::Malformed)?;
                Ok((index, line))
            })
            .collect::<Result<Vec<_>, _>>()?;
        entries.sort_unstable();
        Ok(Self { entries })
    }

    pub(super) fn first_index(&self) -> Option<i64> {
        self.entries.first().map(|(index, _)| *index)
    }

    pub(super) fn covers(&self, line: u32) -> bool {
        self.entries.iter().any(|(_, start)| *start <= line) && self.entries.iter().any(|(_, end)| *end >= line)
    }

    // The code index of `line`, or of the next one after it that has code.
    pub(super) fn at_or_after(&self, line: u32) -> Option<(i64, u32)> {
        self.entries
            .iter()
            .copied()
            .filter(|(_, code)| *code >= line)
            .min_by_key(|(index, code)| (*code, *index))
    }

    pub(super) fn line_at(&self, index: i64) -> Option<u32> {
        self.entries
            .iter()
            .rev()
            .find(|(start, _)| *start <= index)
            .map(|(_, line)| *line)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Slot {
    start: i64,
    length: i32,
    pub(super) name: String,
    pub(super) signature: String,
    pub(super) slot: i32,
    pub(super) is_argument: bool,
}

impl Slot {
    pub(super) fn read_table(mut reader: Reader<'_>) -> Result<Vec<Self>, JdwpError> {
        let arguments = reader.i32()?;
        (0..reader.count(24)?)
            .map(|_| {
                let start = reader.i64()?;
                let (name, signature) = (reader.string()?, reader.string()?);
                let (length, slot) = (reader.i32()?, reader.i32()?);
                if length < 0 || slot < 0 || start.checked_add(i64::from(length)).is_none() {
                    return Err(JdwpError::Malformed);
                }
                Ok(Self {
                    start,
                    length,
                    name,
                    signature,
                    slot,
                    is_argument: slot < arguments,
                })
            })
            .collect()
    }

    // The engine keeps slots of its own, `_return` for one. A loop index lives only as long as its loop.
    pub(super) fn is_visible_at(&self, index: i64) -> bool {
        let lines = i64::from(self.length.max(1));
        !self.name.starts_with('_') && self.start <= index && index < self.start.saturating_add(lines)
    }
}

const STATIC: i32 = 0x0008;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Field {
    pub(super) id: u64,
    pub(super) name: String,
    pub(super) signature: String,
    pub(super) is_static: bool,
}

impl Field {
    pub(super) fn read_list(mut reader: Reader<'_>) -> Result<Vec<Self>, JdwpError> {
        let least = reader.sizes.field + 12;
        (0..reader.count(least)?)
            .map(|_| {
                Ok(Self {
                    id: reader.id(IdKind::Field)?,
                    name: reader.string()?,
                    signature: reader.string()?,
                    is_static: reader.i32()? & STATIC != 0,
                })
            })
            .collect()
    }
}

// How a PL/SQL value is wrapped. A scalar's `_value` is a string with its text, null for NULL. A record has a field
// for each member. A collection keeps its elements in `_values`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ValueShape {
    Scalar { value: u64 },
    Record { members: Vec<Field> },
    Collection { values: u64 },
    Opaque,
}

impl ValueShape {
    pub(super) fn of(fields: &[Field]) -> Self {
        let named = |name: &str| {
            fields
                .iter()
                .find(|field| !field.is_static && field.name == name)
                .map(|field| field.id)
        };
        if let Some(value) = named("_value") {
            return Self::Scalar { value };
        }
        if let Some(values) = named("_values") {
            return Self::Collection { values };
        }
        let members: Vec<Field> = fields
            .iter()
            .filter(|field| !field.is_static && !field.name.starts_with('_'))
            .cloned()
            .collect();
        match members.is_empty() {
            true => Self::Opaque,
            false => Self::Record { members },
        }
    }
}

#[cfg(test)]
#[path = "class_info_tests.rs"]
mod tests;
