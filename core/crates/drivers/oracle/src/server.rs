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
    pub(crate) is_utf8: bool,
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
            is_utf8: cells.is(3, "AL32UTF8") || cells.is(3, "UTF8"),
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
