use std::fmt;

use tablepro_core::meta::TableRef;
use tablepro_core::{DriverError, ServerInfo};

use crate::catalog::Cells;
use crate::session::Session;

// What the login learned about the server, which no later call changes.
#[derive(Debug, Clone)]
pub(crate) struct Server {
    pub(crate) info: ServerInfo,
    // The schema a name without one resolves in.
    pub(crate) schema: String,
    pub(crate) user: String,
    // Whether ALL_TAB_IDENTITY_COLS says which sequence an identity has.
    pub(crate) names_identity_sequences: bool,
    pub(crate) characters: CharacterSet,
}

// How many bytes the database keeps a character in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CharacterSet {
    Utf8,
    // One for ASCII, and two or more for the rest.
    Wide,
    Single,
}

impl CharacterSet {
    // A set is named by its language, the bits of its widest character and its own name, as ZHS16GBK is.
    fn named(name: &str) -> Self {
        let bits = name.trim_start_matches(|c: char| !c.is_ascii_digit());
        let bits = bits.split(|c: char| !c.is_ascii_digit()).next().unwrap_or_default();
        match name {
            "AL32UTF8" | "UTF8" => Self::Utf8,
            _ if bits.parse::<u32>().is_ok_and(|bits| bits > 8) => Self::Wide,
            _ => Self::Single,
        }
    }

    pub(crate) fn bytes_in(self, text: &str) -> usize {
        match self {
            Self::Utf8 => text.len(),
            Self::Wide => text.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum(),
            Self::Single => text.chars().count(),
        }
    }
}

const FIRST_WITH_IDENTITY_SEQUENCES: Version = Version {
    major: 12,
    minor: 1,
    patch: 0,
    component: 2,
    platform: 0,
};

const IDENTITY_SQL: &str = "SELECT SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA'), SYS_CONTEXT('USERENV', 'SESSION_USER'), \
    (SELECT MIN(banner) FROM sys.v_$version WHERE banner LIKE 'Oracle%'), \
    (SELECT value FROM sys.nls_database_parameters WHERE parameter = 'NLS_CHARACTERSET') FROM sys.dual";

impl Server {
    pub(crate) fn read(session: &Session<'_>) -> Result<Self, DriverError> {
        let version = session.version()?;
        let rows = session.rows(IDENTITY_SQL, &[])?;
        let row = rows.first().map(Vec::as_slice).unwrap_or_default();
        let cells = Cells::new(row, "USERENV");
        let release = version.to_string();
        let banner = cells.text(2).unwrap_or_else(|| release.clone());
        Ok(Self {
            info: ServerInfo::new("Oracle Database", banner, version.major, version.minor, version.patch)
                .with_release(release),
            schema: cells.required_text(0)?,
            user: cells.required_text(1)?,
            names_identity_sequences: version >= FIRST_WITH_IDENTITY_SEQUENCES,
            characters: CharacterSet::named(&cells.text(3).unwrap_or_default()),
        })
    }

    pub(crate) fn relation(&self, table: &TableRef) -> Relation {
        Relation {
            owner: self.owner(table.schema.as_deref()),
            name: table.name.clone(),
        }
    }

    pub(crate) fn owner(&self, schema: Option<&str>) -> String {
        schema
            .filter(|schema| !schema.is_empty())
            .unwrap_or(&self.schema)
            .to_owned()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Version {
    pub(crate) major: u32,
    pub(crate) minor: u32,
    pub(crate) patch: u32,
    pub(crate) component: u32,
    pub(crate) platform: u32,
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            major,
            minor,
            patch,
            component,
            platform,
        } = self;
        write!(f, "{major}.{minor}.{patch}.{component}.{platform}")
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Relation {
    pub(crate) owner: String,
    pub(crate) name: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_character_takes_the_bytes_its_set_gives_it() {
        for (set, bytes) in [
            ("AL32UTF8", 7),
            ("ZHS16GBK", 5),
            ("JA16SJISTILDE", 5),
            ("ZHT32EUC", 5),
            ("WE8MSWIN1252", 3),
            ("US7ASCII", 3),
            ("", 3),
        ] {
            assert_eq!(CharacterSet::named(set).bytes_in("a名字"), bytes, "{set}");
        }
    }

    #[test]
    fn a_release_is_compared_part_by_part() {
        let names = |[major, minor, patch, component]: [u32; 4]| {
            let release = Version {
                major,
                minor,
                patch,
                component,
                platform: 0,
            };
            release >= FIRST_WITH_IDENTITY_SEQUENCES
        };

        assert!(!names([11, 2, 0, 4]) && !names([12, 1, 0, 1]));
        assert!(names([12, 1, 0, 2]) && names([12, 2, 0, 1]) && names([19, 0, 0, 0]));
    }
}
