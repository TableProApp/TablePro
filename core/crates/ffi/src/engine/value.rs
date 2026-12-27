use tablepro_core::app_sql::{AppParameter, AppValue, AppValueKind};

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum EngineValue {
    Null,
    Text { text: String },
    Bytes { bytes: Vec<u8> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum EngineValueKind {
    Text,
    Number,
    Boolean,
}

// `type_name` is the type of the column the value meets, as the engine names it, and counts before `kind`, which is
// what the person said it is. With neither, text that reads as a number is one.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineParameter {
    pub value: EngineValue,
    #[uniffi(default = None)]
    pub kind: Option<EngineValueKind>,
    #[uniffi(default = None)]
    pub type_name: Option<String>,
}

impl From<EngineValue> for AppValue {
    fn from(value: EngineValue) -> Self {
        match value {
            EngineValue::Null => Self::Null,
            EngineValue::Text { text } => Self::Text(text),
            EngineValue::Bytes { bytes } => Self::Bytes(bytes),
        }
    }
}

impl From<AppValue> for EngineValue {
    fn from(value: AppValue) -> Self {
        match value {
            AppValue::Null => Self::Null,
            AppValue::Text(text) => Self::Text { text },
            AppValue::Bytes(bytes) => Self::Bytes { bytes },
        }
    }
}

impl From<EngineParameter> for AppParameter {
    fn from(parameter: EngineParameter) -> Self {
        Self {
            value: parameter.value.into(),
            kind: parameter.kind.map(|kind| match kind {
                EngineValueKind::Text => AppValueKind::Text,
                EngineValueKind::Number => AppValueKind::Number,
                EngineValueKind::Boolean => AppValueKind::Boolean,
            }),
            type_name: parameter.type_name,
        }
    }
}
