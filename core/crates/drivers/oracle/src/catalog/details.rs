use std::collections::HashMap;

use tablepro_core::meta::{ObjectKind, TableRef};
use tablepro_core::{
    DriverError, PartitionInfo, RoutineSummary, SchemaSummary, TableSummary, TriggerScope, TriggerSummary,
    TriggerTarget, TriggerTiming, Value,
};

use super::objects::trigger_statement;
use super::{Cells, relation_rows};
use crate::encode::{Bind, text};
use crate::errors::ends_connection;
use crate::server::{Relation, Server};
use crate::session::Session;

// An IN list holds no more than this (ORA-01795).
const MAX_LISTED: usize = 1_000;

// What another object made is left out, as in the list of objects.
const OWN_TABLE: &str = "t.nested = 'NO' AND t.secondary = 'N' AND (t.iot_type IS NULL OR t.iot_type = 'IOT') \
    AND NOT EXISTS (SELECT 1 FROM sys.all_mviews w WHERE w.owner = t.owner AND w.container_name = t.table_name)";

const TABLES_SQL: &str = "SELECT x.owner, x.name, x.kind, x.partitioned, \
        CASE x.kind WHEN 'MVIEW' THEN s.comments ELSE m.comments END \
    FROM ( \
        SELECT t.owner, t.table_name AS name, 'TABLE' AS kind, t.partitioned FROM sys.all_all_tables t \
        WHERE {own_table} AND t.owner IN ({owners}) \
        UNION ALL \
        SELECT v.owner, v.view_name, 'VIEW', 'NO' FROM sys.all_views v WHERE v.owner IN ({owners}) \
        UNION ALL \
        SELECT q.owner, q.mview_name, 'MVIEW', 'NO' FROM sys.all_mviews q WHERE q.owner IN ({owners}) \
    ) x \
    LEFT JOIN sys.all_tab_comments m ON m.owner = x.owner AND m.table_name = x.name \
    LEFT JOIN sys.all_mview_comments s ON x.kind = 'MVIEW' AND s.owner = x.owner AND s.mview_name = x.name \
    ORDER BY x.owner, x.name";

// TRIGGER_BODY leaves out when the trigger fires.
const TRIGGER_SOURCES_SQL: &str = "SELECT s.owner, s.name, s.text FROM sys.all_source s \
    WHERE s.type = 'TRIGGER' AND (s.owner, s.name) IN \
        (SELECT g.owner, g.trigger_name FROM sys.all_triggers g WHERE {scope}) \
    ORDER BY s.owner, s.name, s.line";

// An interval-partitioned table answers the most it may have.
const PARTITION_COUNTS_SQL: &str = "SELECT p.owner, p.table_name, p.partition_count FROM sys.all_part_tables p \
    WHERE p.interval IS NULL AND p.owner IN ({owners})";

const SCHEMAS_SQL: &str = "SELECT u.username, NVL(c.tables, 0) FROM sys.all_users u \
    LEFT JOIN (SELECT t.owner, COUNT(*) AS tables FROM sys.all_all_tables t WHERE {own_table} GROUP BY t.owner) c \
        ON c.owner = u.username \
    ORDER BY u.username";

// There is no ALL_SEGMENTS: another schema's take a grant on the DBA view.
const ALL_SIZES_SQL: &str = "SELECT s.owner, SUM(s.bytes) FROM sys.dba_segments s GROUP BY s.owner";
const OWN_SIZE_SQL: &str = "SELECT :1, NVL(SUM(s.bytes), 0) FROM sys.user_segments s";

// A packaged routine has no source apart from its package.
const ROUTINES_SQL: &str = "SELECT o.object_name, o.object_type, o.status FROM sys.all_objects o \
    WHERE o.owner = :1 AND o.object_type IN ('FUNCTION', 'PROCEDURE') AND o.generated = 'N' \
    ORDER BY o.object_type, o.object_name";

const TRIGGERS_SQL: &str = "SELECT g.owner, g.trigger_name, g.trigger_type, g.triggering_event, g.base_object_type, \
        g.table_owner, g.table_name, g.status, g.when_clause \
    FROM sys.all_triggers g WHERE {scope} ORDER BY g.table_name, g.trigger_name, g.owner";

const PARTITIONS_SQL: &str = "SELECT p.partition_name, p.partition_position, p.num_rows, p.subpartition_count \
    FROM sys.all_tab_partitions p WHERE p.table_owner = :1 AND p.table_name = :2 ORDER BY p.partition_position";

// One question for all of them, since asking for each partition's takes hundreds.
const SUBPARTITIONS_SQL: &str = "SELECT s.subpartition_name, s.subpartition_position, s.num_rows, s.partition_name \
    FROM sys.all_tab_subpartitions s WHERE s.table_owner = :1 AND s.table_name = :2 \
    ORDER BY s.partition_name, s.subpartition_position";

pub(crate) fn schema_summaries(session: &Session<'_>, server: &Server) -> Result<Vec<SchemaSummary>, DriverError> {
    let schemas = session.rows(&SCHEMAS_SQL.replace("{own_table}", OWN_TABLE), &[])?;
    // A schema with nothing stored has no segment, so it is missing from the whole list.
    let (sizes, unlisted) = match unless_refused(session.rows(ALL_SIZES_SQL, &[]))? {
        Some(sizes) => (sizes, Some(0)),
        None => (
            unless_refused(session.rows(OWN_SIZE_SQL, &[text(&server.user)]))?.unwrap_or_default(),
            None,
        ),
    };
    let sizes: HashMap<String, u64> = sizes
        .iter()
        .map(|row| Cells::new(row, "DBA_SEGMENTS"))
        .filter_map(|cells| Some((cells.text(0)?, count(&cells, 1)?)))
        .collect();
    schemas
        .iter()
        .map(|row| {
            let cells = Cells::new(row, "ALL_USERS");
            let name = cells.required_text(0)?;
            Ok(SchemaSummary {
                tables: count(&cells, 1).unwrap_or_default(),
                bytes: sizes.get(&name).copied().or(unlisted),
                name,
            })
        })
        .collect()
}

pub(crate) fn table_summaries(
    session: &Session<'_>,
    server: &Server,
    schemas: &[String],
) -> Result<Vec<TableSummary>, DriverError> {
    let current = [server.schema.clone()];
    let schemas = if schemas.is_empty() { &current } else { schemas };
    let mut tables = Vec::new();
    for owners in schemas.chunks(MAX_LISTED) {
        for row in session.rows(&for_owners(TABLES_SQL, owners), &binds(owners))? {
            tables.push(table_summary(&Cells::new(&row, "ALL_ALL_TABLES"))?);
        }
    }
    let mut partitioned: Vec<String> = tables
        .iter()
        .filter(|table| table.kind == ObjectKind::PartitionedTable)
        .map(|table| table.schema.clone())
        .collect();
    partitioned.dedup();
    for owners in partitioned.chunks(MAX_LISTED) {
        // Only a label on a row that is listed without it.
        let counts = unless_refused(session.rows(&for_owners(PARTITION_COUNTS_SQL, owners), &binds(owners)))?;
        add_partition_counts(&mut tables, &counts.unwrap_or_default());
    }
    Ok(tables)
}

fn for_owners(sql: &str, owners: &[String]) -> String {
    let markers: Vec<String> = (1..=owners.len()).map(|index| format!(":{index}")).collect();
    sql.replace("{own_table}", OWN_TABLE)
        .replace("{owners}", &markers.join(", "))
}

fn binds(owners: &[String]) -> Vec<Bind> {
    owners.iter().map(|owner| text(owner)).collect()
}

fn table_summary(cells: &Cells<'_>) -> Result<TableSummary, DriverError> {
    Ok(TableSummary {
        schema: cells.required_text(0)?,
        name: cells.required_text(1)?,
        kind: match cells.required_text(2)?.as_str() {
            "VIEW" => ObjectKind::View,
            "MVIEW" => ObjectKind::MaterializedView,
            _ if cells.yes(3) => ObjectKind::PartitionedTable,
            _ => ObjectKind::Table,
        },
        comment: cells.text(4),
        partitions: None,
    })
}

fn add_partition_counts(tables: &mut [TableSummary], counts: &[Vec<Value>]) {
    let counts: HashMap<(String, String), u64> = counts
        .iter()
        .map(|row| Cells::new(row, "ALL_PART_TABLES"))
        .filter_map(|cells| Some(((cells.text(0)?, cells.text(1)?), count(&cells, 2)?)))
        .collect();
    for table in tables {
        let key = (table.schema.clone(), table.name.clone());
        if let Some(count) = counts.get(&key) {
            table.partitions = Some(*count);
        }
    }
}

pub(crate) fn routines(session: &Session<'_>, schema: &str) -> Result<Vec<RoutineSummary>, DriverError> {
    session
        .rows(ROUTINES_SQL, &[text(schema)])?
        .iter()
        .map(|row| {
            let cells = Cells::new(row, "ALL_OBJECTS");
            Ok(RoutineSummary {
                schema: schema.to_owned(),
                name: cells.required_text(0)?,
                kind: match cells.is(1, "FUNCTION") {
                    true => ObjectKind::Function,
                    false => ObjectKind::Procedure,
                },
                valid: cells.is(2, "VALID"),
            })
        })
        .collect()
}

pub(crate) fn triggers(
    session: &Session<'_>,
    server: &Server,
    scope: &TriggerScope,
) -> Result<Vec<TriggerSummary>, DriverError> {
    let (condition, binds) = match scope {
        TriggerScope::OwnedBy(schema) => ("g.owner = :1", vec![text(schema)]),
        TriggerScope::OnTable(table) => {
            let relation = server.relation(table);
            (
                "g.table_owner = :1 AND g.table_name = :2",
                vec![text(&relation.owner), text(&relation.name)],
            )
        }
    };
    let mut triggers = session
        .rows(&TRIGGERS_SQL.replace("{scope}", condition), &binds)?
        .iter()
        .map(|row| trigger_summary(&Cells::new(row, "ALL_TRIGGERS")))
        .collect::<Result<Vec<_>, _>>()?;
    if triggers.is_empty() {
        return Ok(triggers);
    }
    let mut sources: HashMap<(String, String), String> = HashMap::new();
    for row in session.rows(&TRIGGER_SOURCES_SQL.replace("{scope}", condition), &binds)? {
        let cells = Cells::new(&row, "ALL_SOURCE");
        let source = sources
            .entry((cells.required_text(0)?, cells.required_text(1)?))
            .or_default();
        source.push_str(&cells.text(2).unwrap_or_default());
    }
    for trigger in &mut triggers {
        let source = sources.remove(&(trigger.schema.clone(), trigger.name.clone()));
        trigger.definition =
            source.map(|source| trigger_statement(&source, &trigger.schema, &trigger.name, trigger.enabled));
    }
    Ok(triggers)
}

fn trigger_summary(cells: &Cells<'_>) -> Result<TriggerSummary, DriverError> {
    let kind = cells.required_text(2)?;
    Ok(TriggerSummary {
        schema: cells.required_text(0)?,
        name: cells.required_text(1)?,
        target: match cells.text(6) {
            Some(table) => TriggerTarget::Table(TableRef::new(cells.text(5), table)),
            None if cells.is(4, "SCHEMA") => TriggerTarget::Schema,
            None => TriggerTarget::Database,
        },
        timing: timing(&kind),
        for_each_row: kind.contains("EACH ROW"),
        events: cells.text(3).unwrap_or_default().trim().to_owned(),
        enabled: cells.is(7, "ENABLED"),
        condition: cells.text(8).map(|condition| condition.trim().to_owned()),
        definition: None,
    })
}

fn timing(kind: &str) -> TriggerTiming {
    match kind {
        kind if kind.contains("INSTEAD OF") => TriggerTiming::InsteadOf,
        kind if kind.starts_with("COMPOUND") => TriggerTiming::Compound,
        kind if kind.starts_with("BEFORE") => TriggerTiming::Before,
        _ => TriggerTiming::After,
    }
}

pub(crate) fn partitions(session: &Session<'_>, relation: &Relation) -> Result<Vec<PartitionInfo>, DriverError> {
    let mut partitions = Vec::new();
    let mut divided = false;
    for row in relation_rows(session, PARTITIONS_SQL, relation)? {
        let cells = Cells::new(&row, "ALL_TAB_PARTITIONS");
        divided |= cells.int(3).is_some_and(|count| count > 0);
        partitions.push(partition(&cells)?);
    }
    if !divided {
        return Ok(partitions);
    }
    let mut children: HashMap<String, Vec<PartitionInfo>> = HashMap::new();
    for row in relation_rows(session, SUBPARTITIONS_SQL, relation)? {
        let cells = Cells::new(&row, "ALL_TAB_SUBPARTITIONS");
        children
            .entry(cells.required_text(3)?)
            .or_default()
            .push(partition(&cells)?);
    }
    for partition in &mut partitions {
        partition.subpartitions = children.remove(&partition.name).unwrap_or_default();
    }
    Ok(partitions)
}

fn partition(cells: &Cells<'_>) -> Result<PartitionInfo, DriverError> {
    Ok(PartitionInfo {
        name: cells.required_text(0)?,
        position: count(cells, 1).unwrap_or_default(),
        rows: count(cells, 2),
        subpartitions: Vec::new(),
    })
}

fn count(cells: &Cells<'_>, index: usize) -> Option<u64> {
    cells.int(index).and_then(|count| u64::try_from(count).ok())
}

// Nothing where the login may not read it, or the server can't answer.
fn unless_refused<T>(read: Result<T, DriverError>) -> Result<Option<T>, DriverError> {
    match read {
        Ok(answer) => Ok(Some(answer)),
        Err(error) if error == DriverError::Cancelled || ends_connection(&error) => Err(error),
        Err(_) => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(values: &[&str]) -> Vec<Value> {
        values
            .iter()
            .map(|text| match *text {
                "" => Value::Null,
                text => Value::Text(text.to_owned()),
            })
            .collect()
    }

    fn summary(schema: &str, name: &str, kind: &str, partitioned: &str) -> TableSummary {
        table_summary(&Cells::new(&texts(&[schema, name, kind, partitioned, ""]), "T")).unwrap()
    }

    #[test]
    fn a_table_is_known_by_what_it_is() {
        let kind = |kind, partitioned| summary("S", "T", kind, partitioned).kind;

        assert_eq!(kind("TABLE", "NO"), ObjectKind::Table);
        assert_eq!(kind("TABLE", "YES"), ObjectKind::PartitionedTable);
        assert_eq!(kind("VIEW", "NO"), ObjectKind::View);
        assert_eq!(kind("MVIEW", "NO"), ObjectKind::MaterializedView);
    }

    #[test]
    fn a_count_goes_to_the_table_of_its_own_schema() {
        let mut tables = [
            summary("A", "SALES", "TABLE", "YES"),
            summary("B", "SALES", "TABLE", "YES"),
        ];
        let counts = [vec![
            Value::Text("B".to_owned()),
            Value::Text("SALES".to_owned()),
            Value::Int(4),
        ]];

        add_partition_counts(&mut tables, &counts);

        assert_eq!(tables.map(|table| table.partitions), [None, Some(4)]);
    }

    #[test]
    fn many_schemas_are_asked_for_in_lists_the_server_takes() {
        let owners: Vec<String> = (0..2_500).map(|index| format!("S{index}")).collect();
        let sizes: Vec<usize> = owners.chunks(MAX_LISTED).map(<[String]>::len).collect();
        let sql = for_owners(PARTITION_COUNTS_SQL, &owners[..2]);

        assert_eq!(sizes, [1_000, 1_000, 500]);
        assert!(sql.ends_with("p.owner IN (:1, :2)"), "{sql}");
        assert!(!for_owners(TABLES_SQL, &owners[..1]).contains('{'));
    }

    #[test]
    fn a_trigger_says_when_it_fires_and_on_what() {
        let read = |row: &[&str]| trigger_summary(&Cells::new(&texts(row), "ALL_TRIGGERS")).unwrap();

        let row = read(&[
            "SHOP",
            "AUDIT",
            "BEFORE EACH ROW",
            "INSERT OR UPDATE",
            "TABLE",
            "STORE",
            "ORDERS",
            "DISABLED",
            "new.id > 0",
        ]);
        assert_eq!(
            (row.timing, row.for_each_row, row.enabled),
            (TriggerTiming::Before, true, false)
        );
        assert_eq!(
            row.target,
            TriggerTarget::Table(TableRef::new(Some("STORE".to_owned()), "ORDERS"))
        );
        assert_eq!(row.condition.as_deref(), Some("new.id > 0"));

        let logon = read(&[
            "SHOP",
            "ON_LOGON",
            "AFTER EVENT",
            "LOGON ",
            "DATABASE        ",
            "SYS",
            "",
            "ENABLED",
            "",
        ]);
        assert_eq!(
            (logon.target, logon.events.as_str()),
            (TriggerTarget::Database, "LOGON")
        );
        let ddl = read(&[
            "SHOP",
            "ON_DDL",
            "BEFORE EVENT",
            "CREATE",
            "SCHEMA",
            "SHOP",
            "",
            "ENABLED",
            "",
        ]);
        assert_eq!((ddl.target, ddl.timing), (TriggerTarget::Schema, TriggerTiming::Before));
        assert_eq!(timing("AFTER STATEMENT"), TriggerTiming::After);
        assert_eq!(timing("INSTEAD OF"), TriggerTiming::InsteadOf);
        assert_eq!(timing("COMPOUND"), TriggerTiming::Compound);
    }

    #[test]
    fn a_refused_read_is_a_blank_and_a_stopped_one_is_not() {
        assert_eq!(unless_refused::<()>(Err(DriverError::server("no grant"))), Ok(None));
        assert_eq!(
            unless_refused::<()>(Err(DriverError::Cancelled)),
            Err(DriverError::Cancelled)
        );
    }
}
