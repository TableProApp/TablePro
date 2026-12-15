use tablepro_process::ToolFamily;

use super::{CliEngine, CliFlavour, CliRefusal, CliTarget, check_cli};

impl CliEngine {
    // The names a lookup tries, first choice first, each with the flavour its plan is checked as until the client's
    // `--version` says otherwise.
    pub fn clients(self) -> &'static [(&'static str, CliFlavour)] {
        match self {
            Self::Postgres => &[("psql", CliFlavour::Unidentified)],
            Self::MySql => &[("mysql", CliFlavour::MySql), ("mariadb", CliFlavour::MariaDb)],
            Self::MariaDb => &[("mariadb", CliFlavour::MariaDb), ("mysql", CliFlavour::MySql)],
            Self::Sqlite => &[("sqlite3", CliFlavour::Unidentified)],
            Self::Redis => &[("redis-cli", CliFlavour::Unidentified)],
            Self::MongoDb => &[("mongosh", CliFlavour::Unidentified)],
            // The single binary ClickHouse ships runs the client as `clickhouse client`.
            Self::ClickHouse => &[
                ("clickhouse-client", CliFlavour::Unidentified),
                ("clickhouse", CliFlavour::Unidentified),
            ],
            Self::SqlServer => &[("sqlcmd", CliFlavour::GoSqlcmd)],
            Self::Oracle => &[("sqlplus", CliFlavour::Unidentified)],
        }
    }

    pub fn tool_family(self) -> ToolFamily {
        match self {
            Self::Postgres => ToolFamily::Postgres,
            Self::MySql | Self::MariaDb => ToolFamily::MySql,
            Self::Sqlite => ToolFamily::Sqlite,
            Self::MongoDb => ToolFamily::Mongo,
            Self::Redis | Self::ClickHouse | Self::SqlServer | Self::Oracle => ToolFamily::Other,
        }
    }

    // Whether the client's `--version` decides its flavour: two families share `mysql`, two builds share `sqlcmd`.
    pub fn probes_version(self) -> bool {
        matches!(self, Self::MySql | Self::MariaDb | Self::SqlServer)
    }
}

// Only a client whose plan takes the target: a lookup searches every name on PATH before an installer's folder, so a
// refusing one listed at all could win.
pub fn offered_clients(target: &CliTarget) -> Vec<&'static str> {
    target
        .engine
        .clients()
        .iter()
        .filter(|(_, flavour)| check_cli(target, *flavour).is_ok())
        .map(|(name, _)| *name)
        .collect()
}

// The first client's refusal when none takes the target, as an offer then lists none.
pub fn refused_by_every_client(target: &CliTarget) -> Option<CliRefusal> {
    let mut first = None;
    for (_, flavour) in target.engine.clients() {
        match check_cli(target, *flavour) {
            Ok(()) => return None,
            Err(refused) => {
                first.get_or_insert(refused);
            }
        }
    }
    first
}

// Whether two names start one client, so an open that names it finds either.
pub fn same_client(name: &str, other: &str) -> bool {
    const CLICKHOUSE: [&str; 2] = ["clickhouse-client", "clickhouse"];
    name == other || (CLICKHOUSE.contains(&name) && CLICKHOUSE.contains(&other))
}

// The flavour a client's name is checked as before its `--version` is read.
pub fn flavour_named(name: &str) -> CliFlavour {
    [
        CliEngine::Postgres,
        CliEngine::MySql,
        CliEngine::Sqlite,
        CliEngine::Redis,
        CliEngine::MongoDb,
        CliEngine::ClickHouse,
        CliEngine::SqlServer,
        CliEngine::Oracle,
    ]
    .into_iter()
    .flat_map(CliEngine::clients)
    .find(|(client, _)| *client == name)
    .map_or(CliFlavour::Unidentified, |(_, flavour)| *flavour)
}
