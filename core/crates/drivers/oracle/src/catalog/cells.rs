use tablepro_core::DriverError;
use tablepro_core::value::Value;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Cells<'a> {
    values: &'a [Value],
    view: &'static str,
}

impl<'a> Cells<'a> {
    pub(crate) fn new(values: &'a [Value], view: &'static str) -> Self {
        Self { values, view }
    }

    pub(crate) fn text(&self, index: usize) -> Option<String> {
        match self.values.get(index) {
            Some(Value::Text(text)) => Some(text.clone()),
            _ => None,
        }
    }

    pub(crate) fn required_text(&self, index: usize) -> Result<String, DriverError> {
        self.text(index).ok_or_else(|| DriverError::Decode {
            column: format!("{} column {index}", self.view),
            detail: format!("expected text, read {:?}", self.values.get(index)),
        })
    }

    pub(crate) fn int(&self, index: usize) -> Option<i64> {
        match self.values.get(index) {
            Some(Value::Int(integer)) => Some(*integer),
            Some(Value::Decimal(decimal)) => match decimal.to_scaled_i128() {
                Some((mantissa, 0)) => i64::try_from(mantissa).ok(),
                _ => None,
            },
            _ => None,
        }
    }

    // Digits as they stand: a sequence's bounds have more than an i64 holds.
    pub(crate) fn number(&self, index: usize) -> Result<String, DriverError> {
        match self.values.get(index) {
            Some(Value::Int(integer)) => Ok(integer.to_string()),
            Some(Value::Decimal(decimal)) => Ok(decimal.to_string()),
            other => Err(DriverError::Decode {
                column: format!("{} column {index}", self.view),
                detail: format!("expected a number, read {other:?}"),
            }),
        }
    }

    pub(crate) fn is_null(&self, index: usize) -> bool {
        matches!(self.values.get(index), None | Some(Value::Null))
    }

    // The views answer YES or NO, Y or N, and some a word of their own.
    pub(crate) fn is(&self, index: usize, word: &str) -> bool {
        matches!(self.values.get(index), Some(Value::Text(text)) if text.trim_end() == word)
    }

    pub(crate) fn yes(&self, index: usize) -> bool {
        self.is(index, "YES") || self.is(index, "Y")
    }
}
