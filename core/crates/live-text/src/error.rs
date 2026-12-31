use std::error::Error;
use std::fmt::{self, Display, Formatter};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextError {
    TooLong,
    Nul,
    CarriageReturn,
    LoneSurrogate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditError {
    /// The edits are out of order, overlap or leave the text.
    BadPosition,
    Text(TextError),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendError {
    /// The text is too long to go out. Show it: a part that only deletes may have gone out already, and then the others
    /// see the text without what comes next.
    TooLong,
    /// Our batches came back twice in a row. The text stays here (`Delivery::Stopped`).
    Stopped,
    /// See `Delivery::Split`.
    Split,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JoinError {
    /// The log is in a format from a newer app. Show the saved query without live editing.
    UnknownFormat,
    BadPosition,
    Text(TextError),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiveError {
    OutOfOrder {
        expected: u64,
    },
    /// See `Delivery::Split`.
    Split,
    /// `Applied::due` had cursor messages, and not each of them came back to `meet`.
    NotCompared,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadError {
    TooLarge,
    TooMany,
    Malformed { at: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateError {
    /// A newer app stored it. Keep it for that app: typing that never went out may be in it.
    UnknownFormat,
    Inconsistent,
    Text(TextError),
}

impl TextError {
    pub fn code(self) -> &'static str {
        match self {
            Self::TooLong => "live_text.too_long",
            Self::Nul => "live_text.nul",
            Self::CarriageReturn => "live_text.carriage_return",
            Self::LoneSurrogate => "live_text.lone_surrogate",
        }
    }
}

impl EditError {
    pub fn code(self) -> &'static str {
        match self {
            Self::BadPosition => "live_text.bad_position",
            Self::Text(error) => error.code(),
        }
    }
}

impl SendError {
    pub fn code(self) -> &'static str {
        match self {
            Self::TooLong => TextError::TooLong.code(),
            Self::Stopped => "live_text.stopped",
            Self::Split => ReceiveError::Split.code(),
        }
    }
}

impl JoinError {
    pub fn code(self) -> &'static str {
        match self {
            Self::UnknownFormat => "live_text.unknown_format",
            Self::BadPosition => "live_text.bad_position",
            Self::Text(error) => error.code(),
        }
    }
}

impl ReceiveError {
    pub fn code(self) -> &'static str {
        match self {
            Self::OutOfOrder { .. } => "live_text.out_of_order",
            Self::Split => "live_text.split",
            Self::NotCompared => "live_text.not_compared",
        }
    }
}

impl ReadError {
    pub fn code(self) -> &'static str {
        match self {
            Self::TooLarge => "live_text.too_large",
            Self::TooMany => "live_text.too_many",
            Self::Malformed { .. } => "live_text.malformed",
        }
    }
}

impl StateError {
    pub fn code(self) -> &'static str {
        match self {
            Self::UnknownFormat => JoinError::UnknownFormat.code(),
            Self::Inconsistent => "live_text.bad_state",
            Self::Text(error) => error.code(),
        }
    }
}

macro_rules! shown_by_code {
    ($($error:ty),*) => {
        $(
            impl Display for $error {
                fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
                    f.write_str(self.code())
                }
            }

            impl Error for $error {}
        )*
    };
}

shown_by_code!(
    TextError,
    EditError,
    SendError,
    JoinError,
    ReceiveError,
    ReadError,
    StateError
);

impl From<TextError> for EditError {
    fn from(error: TextError) -> Self {
        Self::Text(error)
    }
}

impl From<TextError> for JoinError {
    fn from(error: TextError) -> Self {
        Self::Text(error)
    }
}

impl From<TextError> for StateError {
    fn from(error: TextError) -> Self {
        Self::Text(error)
    }
}
