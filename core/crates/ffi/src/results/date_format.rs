use tablepro_core::grid::DateFormat;

/// The core's `grid::DateFormat` by the number `tablepro_cursor_set_date_format` takes, so never renumber one.
#[repr(u8)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum GridDateFormat {
    #[default]
    Iso = 0,
    IsoDate = 1,
    UsLong = 2,
    UsShort = 3,
    EuLong = 4,
    EuShort = 5,
}

impl GridDateFormat {
    const ALL: [Self; 6] = [
        Self::Iso,
        Self::IsoDate,
        Self::UsLong,
        Self::UsShort,
        Self::EuLong,
        Self::EuShort,
    ];

    // A number no format has lays dates out as the core writes them.
    pub(crate) fn from_number(number: u32) -> Self {
        usize::try_from(number)
            .ok()
            .and_then(|index| Self::ALL.get(index).copied())
            .unwrap_or_default()
    }
}

impl From<GridDateFormat> for DateFormat {
    fn from(format: GridDateFormat) -> Self {
        match format {
            GridDateFormat::Iso => Self::Iso,
            GridDateFormat::IsoDate => Self::IsoDate,
            GridDateFormat::UsLong => Self::UsLong,
            GridDateFormat::UsShort => Self::UsShort,
            GridDateFormat::EuLong => Self::EuLong,
            GridDateFormat::EuShort => Self::EuShort,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_format_is_the_number_a_cursor_takes() {
        for (index, format) in GridDateFormat::ALL.iter().enumerate() {
            assert_eq!(*format as u8 as usize, index, "{format:?}");
            assert_eq!(GridDateFormat::from_number(index as u32), *format);
        }
        assert_eq!(GridDateFormat::from_number(6), GridDateFormat::Iso);
        assert_eq!(GridDateFormat::from_number(u32::MAX), GridDateFormat::Iso);
    }

    #[test]
    fn each_format_is_the_cores_own() {
        let core: Vec<DateFormat> = GridDateFormat::ALL.into_iter().map(DateFormat::from).collect();
        assert_eq!(core, DateFormat::ALL);
    }
}
