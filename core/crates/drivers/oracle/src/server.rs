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
}

const IDENTITY_SQL: &str = "SELECT SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA'), SYS_CONTEXT('USERENV', 'SESSION_USER'), \
    (SELECT MIN(banner) FROM sys.v_$version WHERE banner LIKE 'Oracle%') FROM sys.dual";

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
