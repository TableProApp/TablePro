use tablepro_core::DriverError;
use tablepro_core::ddl::{PrimaryKeyConstraint, TableDefinition, TablePartitioning};
use tablepro_core::meta::{EngineRowId, RowCountEstimate, RowIdentity, TableEstimate, TableInfo, TableRef};

use super::{Cells, column_definitions, foreign_keys, inbound_foreign_keys, indexes, relation_rows, unseen_parts};
use crate::dialect::quote;
use crate::errors::oracle_number;
use crate::server::{Relation, Server};
use crate::session::Session;

const PRIMARY_KEY_SQL: &str = "SELECT p.constraint_name, pc.column_name, p.generated \
    FROM sys.all_constraints p \
    JOIN sys.all_cons_columns pc ON pc.owner = p.owner AND pc.constraint_name = p.constraint_name \
    WHERE p.owner = :1 AND p.table_name = :2 AND p.constraint_type = 'P' \
    ORDER BY pc.position";

const PARTITIONING_SQL: &str = "SELECT p.partitioning_type, k.column_name, p.interval \
    FROM sys.all_part_tables p \
    JOIN sys.all_part_key_columns k \
        ON k.owner = p.owner AND k.name = p.table_name AND k.object_type = 'TABLE' \
    WHERE p.owner = :1 AND p.table_name = :2 \
    ORDER BY k.column_position";

// A materialized view keeps its rows in a table of its name, and Oracle refuses to change them.
const EDITABLE_TABLE_SQL: &str = "SELECT t.table_name FROM sys.all_all_tables t \
    WHERE t.owner = :1 AND t.table_name = :2 \
        AND NOT EXISTS ( \
            SELECT 1 FROM sys.all_external_tables x WHERE x.owner = t.owner AND x.table_name = t.table_name) \
        AND NOT EXISTS ( \
            SELECT 1 FROM sys.all_mviews m WHERE m.owner = t.owner AND m.container_name = t.table_name)";

const REQUIRED_COLUMNS_SQL: &str = "SELECT column_name FROM sys.all_tab_cols \
    WHERE owner = :1 AND table_name = :2 AND nullable = 'N'";

const ESTIMATE_SQL: &str = "SELECT num_rows FROM sys.all_all_tables WHERE owner = :1 AND table_name = :2";

const COMMENT_SQL: &str = "SELECT comments FROM sys.all_tab_comments \
    WHERE owner = :1 AND table_name = :2 AND comments IS NOT NULL";

// The segments of the table, of its large values and of its indexes.
const SIZES_SQL: &str = "WITH r AS (SELECT :1 AS owner, :2 AS name FROM sys.dual) \
    SELECT SUM(CASE WHEN x.part = 'DATA' THEN s.bytes END), \
        SUM(CASE WHEN x.part = 'INDEX' THEN s.bytes END) \
    FROM ( \
        SELECT r.owner, r.name AS segment, 'DATA' AS part FROM r \
        UNION ALL \
        SELECT l.owner, l.segment_name, 'DATA' FROM sys.all_lobs l JOIN r ON l.owner = r.owner AND l.table_name = r.name \
        UNION ALL \
        SELECT i.owner, i.index_name, 'INDEX' FROM sys.all_indexes i \
        JOIN r ON i.table_owner = r.owner AND i.table_name = r.name \
    ) x JOIN {segments} s ON s.owner = x.owner AND s.segment_name = x.segment";

pub(crate) fn table_definition(
    session: &Session<'_>,
    server: &Server,
    table: &TableRef,
) -> Result<TableDefinition, DriverError> {
    let relation = server.relation(table);
    Ok(TableDefinition {
        table: table.clone(),
        columns: column_definitions(session, server, &relation)?,
        primary_key: primary_key(session, &relation)?,
        indexes: indexes(session, &relation)?,
        foreign_keys: foreign_keys(session, &relation)?,
        inbound_foreign_keys: inbound_foreign_keys(session, &relation)?,
        source: None,
        options: None,
        partitioning: partitioning(session, &relation)?,
        unseen: unseen_parts(session, &relation)?,
    })
}

fn primary_key(session: &Session<'_>, relation: &Relation) -> Result<Option<PrimaryKeyConstraint>, DriverError> {
    let mut constraint: Option<PrimaryKeyConstraint> = None;
    for row in &relation_rows(session, PRIMARY_KEY_SQL, relation)? {
        let cells = Cells::new(row, "ALL_CONSTRAINTS");
        let column = cells.required_text(1)?;
        match &mut constraint {
            Some(constraint) => constraint.columns.push(column),
            None => {
                constraint = Some(PrimaryKeyConstraint {
                    name: cells.text(0),
                    columns: vec![column],
                });
            }
        }
    }
    Ok(constraint)
}

fn partitioning(session: &Session<'_>, relation: &Relation) -> Result<Option<TablePartitioning>, DriverError> {
    let rows = relation_rows(session, PARTITIONING_SQL, relation)?;
    let Some(first) = rows.first().map(|row| Cells::new(row, "ALL_PART_TABLES")) else {
        return Ok(None);
    };
    let columns = rows
        .iter()
        .map(|row| Ok(quote(&Cells::new(row, "ALL_PART_KEY_COLUMNS").required_text(1)?)))
        .collect::<Result<Vec<_>, DriverError>>()?;
    let interval = first
        .text(2)
        .map(|interval| format!(" INTERVAL ({interval})"))
        .unwrap_or_default();
    Ok(Some(TablePartitioning::Parts {
        scheme: format!("{} ({}){interval}", first.required_text(0)?, columns.join(", ")),
    }))
}

pub(crate) fn row_identity(session: &Session<'_>, relation: &Relation) -> Result<RowIdentity, DriverError> {
    if relation_rows(session, EDITABLE_TABLE_SQL, relation)?.is_empty() {
        return Ok(RowIdentity::Unordered);
    }
    let mut keys = indexes(session, relation)?;
    keys.retain(|index| index.can_identify_rows());
    if let Some(primary) = keys.iter().find(|index| index.primary) {
        return Ok(RowIdentity::UniqueKey {
            columns: primary.key_columns(),
        });
    }
    let required = relation_rows(session, REQUIRED_COLUMNS_SQL, relation)?
        .iter()
        .filter_map(|row| Cells::new(row, "ALL_TAB_COLS").text(0))
        .collect::<Vec<_>>();
    let key = keys
        .iter()
        .map(|index| index.key_columns())
        .find(|columns| columns.iter().all(|column| required.contains(column)));
    Ok(match key {
        Some(columns) => RowIdentity::UniqueKey { columns },
        None => RowIdentity::EngineRowId(EngineRowId::OracleRowid),
    })
}

pub(crate) fn table_estimate(session: &Session<'_>, relation: &Relation) -> Result<TableEstimate, DriverError> {
    let rows = relation_rows(session, ESTIMATE_SQL, relation)?;
    // NULL until statistics are gathered.
    let counted = rows.first().and_then(|row| Cells::new(row, "ALL_ALL_TABLES").int(0));
    Ok(TableEstimate {
        rows: match counted.and_then(|rows| u64::try_from(rows).ok()) {
            Some(rows) => RowCountEstimate::Approximate(rows),
            None => RowCountEstimate::Unknown,
        },
        heap_blocks: None,
    })
}

pub(crate) fn table_info(
    session: &Session<'_>,
    server: &Server,
    relation: &Relation,
) -> Result<TableInfo, DriverError> {
    let comment = relation_rows(session, COMMENT_SQL, relation)?
        .first()
        .and_then(|row| Cells::new(row, "ALL_TAB_COMMENTS").text(0));
    Ok(sizes(session, server, relation)?.with_comment(comment))
}

// There is no ALL_SEGMENTS: another schema's take a grant on the DBA view.
fn sizes(session: &Session<'_>, server: &Server, relation: &Relation) -> Result<TableInfo, DriverError> {
    let segments = match relation.owner == server.user {
        true => format!(
            "(SELECT {} AS owner, segment_name, bytes FROM sys.user_segments)",
            crate::dialect::string_literal(&relation.owner)
        ),
        false => "sys.dba_segments".to_owned(),
    };
    let rows = match relation_rows(session, &SIZES_SQL.replace("{segments}", &segments), relation) {
        Err(error) if matches!(oracle_number(&error), Some(942 | 1031 | 41900)) => return Ok(TableInfo::default()),
        rows => rows?,
    };
    let Some(cells) = rows.first().map(|row| Cells::new(row, "USER_SEGMENTS")) else {
        return Ok(TableInfo::default());
    };
    let bytes = |index: usize| cells.int(index).and_then(|bytes| u64::try_from(bytes).ok());
    let (data, index) = (bytes(0), bytes(1));
    Ok(TableInfo {
        comment: None,
        data_bytes: data,
        index_bytes: index,
        total_bytes: data
            .or(index)
            .map(|_| data.unwrap_or_default().saturating_add(index.unwrap_or_default())),
    })
}
