use tablepro_core::meta::{EditorRefusal, ObjectDefinition, ObjectInfo, ObjectKind, ObjectScope, SchemaInfo};
use tablepro_core::sql_syntax::{SqlGrammar, holds_client_directive, qualify_created_name};
use tablepro_core::{DriverError, UnsupportedFeature};

use super::{Cells, dictionary_sql};
use crate::dialect::quote;
use crate::dump::{ViewText, view_definition};
use crate::encode::text;
use crate::server::{Relation, Server};
use crate::session::Session;

const SCHEMAS_SQL: &str = "SELECT username, oracle_maintained FROM {users} ORDER BY username";

// A nested table's storage, an index-organized table's overflow and the tables behind an index of another kind belong to
// the object that made them. So does an identity column's sequence, whose name Oracle generated.
const OBJECTS_SQL: &str = "SELECT o.owner, o.name, o.kind, o.parent FROM ( \
        SELECT t.owner, t.table_name AS name, 'TABLE' AS kind, NULL AS parent \
        FROM sys.all_all_tables t \
        WHERE t.nested = 'NO' AND t.secondary = 'N' AND (t.iot_type IS NULL OR t.iot_type = 'IOT') \
            AND NOT EXISTS ( \
                SELECT 1 FROM sys.all_mviews m WHERE m.owner = t.owner AND m.container_name = t.table_name) \
        UNION ALL \
        SELECT v.owner, v.view_name, 'VIEW', NULL FROM sys.all_views v \
        UNION ALL \
        SELECT b.owner, b.object_name, b.object_type, NULL FROM sys.all_objects b \
        WHERE b.object_type IN ('MATERIALIZED VIEW', 'SEQUENCE', 'FUNCTION', 'PROCEDURE') AND b.generated = 'N' \
        UNION ALL \
        SELECT g.owner, g.trigger_name, 'TRIGGER', g.table_name FROM sys.all_triggers g \
        WHERE g.table_name IS NOT NULL AND g.table_owner = g.owner \
    ) o WHERE {scope} ORDER BY o.owner, o.name, o.kind";

const SOURCE_SQL: &str = "SELECT text FROM sys.all_source WHERE owner = :1 AND name = :2 AND type = :3 ORDER BY line";

const TRIGGER_STATUS_SQL: &str = "SELECT status FROM sys.all_triggers WHERE owner = :1 AND trigger_name = :2";

pub(crate) const SEQUENCE_COLUMNS: &str = "min_value, max_value, increment_by, cycle_flag, order_flag, cache_size, \
    last_number";

pub(crate) fn schemas(session: &Session<'_>, server: &Server) -> Result<Vec<SchemaInfo>, DriverError> {
    session
        .rows(&dictionary_sql(SCHEMAS_SQL, server.info.major), &[])?
        .iter()
        .map(|row| {
            let cells = Cells::new(row, "ALL_USERS");
            let name = cells.required_text(0)?;
            Ok(SchemaInfo {
                is_default: name == server.schema,
                is_system: cells.yes(1),
                name,
            })
        })
        .collect()
}

pub(crate) fn objects(
    session: &Session<'_>,
    server: &Server,
    scope: &ObjectScope,
) -> Result<Vec<ObjectInfo>, DriverError> {
    const ONE_SCHEMA: &str = "o.owner = :1";
    const NOT_ORACLES: &str = "o.owner IN (SELECT username FROM {users} WHERE oracle_maintained = 'N')";
    let (condition, binds) = match scope {
        ObjectScope::DefaultSchema => (ONE_SCHEMA, vec![text(&server.schema)]),
        ObjectScope::Schema(schema) => (ONE_SCHEMA, vec![text(schema)]),
        ObjectScope::AllSchemas => (NOT_ORACLES, Vec::new()),
    };
    let sql = dictionary_sql(&OBJECTS_SQL.replace("{scope}", condition), server.info.major);
    session
        .rows(&sql, &binds)?
        .iter()
        .map(|row| {
            let cells = Cells::new(row, "ALL_OBJECTS");
            Ok(ObjectInfo {
                schema: cells.text(0),
                name: cells.required_text(1)?,
                kind: match cells.required_text(2)?.as_str() {
                    "VIEW" => ObjectKind::View,
                    "MATERIALIZED VIEW" => ObjectKind::MaterializedView,
                    "SEQUENCE" => ObjectKind::Sequence,
                    "FUNCTION" => ObjectKind::Function,
                    "PROCEDURE" => ObjectKind::Procedure,
                    "TRIGGER" => ObjectKind::Trigger,
                    _ => ObjectKind::Table,
                },
                parent_table: cells.text(3),
            })
        })
        .collect()
}

// A login sees all of its own tables, and another schema's only as far as a privilege reaches.
pub(crate) fn lists_every_table(
    session: &Session<'_>,
    server: &Server,
    scope: &ObjectScope,
) -> Result<bool, DriverError> {
    const SEES_ALL_SQL: &str = "SELECT 'Y' FROM sys.dual WHERE SYS_CONTEXT('USERENV', 'CURRENT_USER') = :1 \
        OR EXISTS (SELECT 1 FROM sys.session_privs WHERE privilege IN ('SELECT ANY TABLE', 'READ ANY TABLE'))";
    let owner = match scope {
        ObjectScope::DefaultSchema => server.schema.as_str(),
        ObjectScope::Schema(schema) => schema.as_str(),
        ObjectScope::AllSchemas => "",
    };
    Ok(!session.rows(SEES_ALL_SQL, &[text(owner)])?.is_empty())
}

pub(crate) fn object_definition(
    session: &Session<'_>,
    server: &Server,
    object: &ObjectInfo,
) -> Result<Option<ObjectDefinition>, DriverError> {
    let owner = server.owner(object.schema.as_deref());
    let sql = match object.kind {
        ObjectKind::Function => source(session, &owner, &object.name, "FUNCTION")?,
        ObjectKind::Procedure => source(session, &owner, &object.name, "PROCEDURE")?,
        ObjectKind::Trigger => trigger(session, &owner, &object.name)?,
        ObjectKind::Sequence => sequence(session, &owner, &object.name)?,
        ObjectKind::View | ObjectKind::MaterializedView => {
            let relation = Relation {
                owner,
                name: object.name.clone(),
            };
            let what = match object.kind {
                ObjectKind::MaterializedView => ViewText::Materialized,
                _ => ViewText::View,
            };
            match view_definition(session, server, &relation, what)? {
                Some(view) if view.splits_apart() => Some((view.editor_text(), Some(EditorRefusal::SplitsApart))),
                Some(view) => {
                    let loses = has_triggers(session, &relation)?.then_some(EditorRefusal::LosesTriggers);
                    Some((view.editor_text(), loses))
                }
                None => None,
            }
        }
        _ => {
            return Err(DriverError::Unsupported {
                feature: UnsupportedFeature::ObjectDefinitions,
            });
        }
    };
    Ok(sql.map(|(sql, refusal)| ObjectDefinition {
        sql,
        database: None,
        refusal,
    }))
}

// CREATE OR REPLACE VIEW drops the view's triggers.
fn has_triggers(session: &Session<'_>, view: &Relation) -> Result<bool, DriverError> {
    const TRIGGERS_SQL: &str = "SELECT 1 FROM sys.all_triggers \
        WHERE table_owner = :1 AND table_name = :2 AND ROWNUM = 1";
    let rows = session.rows(TRIGGERS_SQL, &[text(&view.owner), text(&view.name)])?;
    Ok(!rows.is_empty())
}

type Definition = Option<(String, Option<EditorRefusal>)>;

// Where the statement that made it named a schema, the server keeps blanks in its place.
pub(crate) fn without_padding(opening: &str, source: &str) -> String {
    let source = source.trim();
    source
        .split_at_checked(opening.len())
        .filter(|(words, rest)| words.eq_ignore_ascii_case(opening) && rest.starts_with(' '))
        .map_or_else(
            || source.to_owned(),
            |(words, rest)| format!("{words} {}", rest.trim_start_matches(' ')),
        )
}

fn source(session: &Session<'_>, owner: &str, name: &str, kind: &str) -> Result<Definition, DriverError> {
    let lines = session.rows(SOURCE_SQL, &[text(owner), text(name), text(kind)])?;
    if lines.is_empty() {
        return Ok(None);
    }
    // An empty line of the source is NULL.
    let text: String = lines
        .iter()
        .map(|line| Cells::new(line, "ALL_SOURCE").text(0).unwrap_or_default())
        .collect();
    let sql = created(kind, &text, owner);
    let refusal = holds_client_directive(&sql, SqlGrammar::Oracle).then_some(EditorRefusal::SplitsApart);
    Ok(Some((sql, refusal)))
}

fn created(kind: &str, source: &str, owner: &str) -> String {
    let body = format!("CREATE OR REPLACE {}", without_padding(kind, source));
    qualify_created_name(&body, SqlGrammar::Oracle, &quote(owner))
}

// The source says nothing of a trigger being off, and running it again would turn it on.
pub(super) fn trigger_statement(source: &str, owner: &str, name: &str, enabled: bool) -> String {
    turned(created("TRIGGER", source, owner), owner, name, enabled)
}

fn turned(mut sql: String, owner: &str, name: &str, enabled: bool) -> String {
    if !enabled {
        sql.push_str(&format!("\n/\nALTER TRIGGER {}.{} DISABLE;", quote(owner), quote(name)));
    }
    sql
}

fn trigger(session: &Session<'_>, owner: &str, name: &str) -> Result<Definition, DriverError> {
    let Some((sql, refusal)) = source(session, owner, name, "TRIGGER")? else {
        return Ok(None);
    };
    let status = session.rows(TRIGGER_STATUS_SQL, &[text(owner), text(name)])?;
    let disabled = status
        .first()
        .is_some_and(|row| Cells::new(row, "ALL_TRIGGERS").is(0, "DISABLED"));
    Ok(Some((turned(sql, owner, name, !disabled), refusal)))
}

fn sequence(session: &Session<'_>, owner: &str, name: &str) -> Result<Definition, DriverError> {
    let sql =
        format!("SELECT {SEQUENCE_COLUMNS} FROM sys.all_sequences WHERE sequence_owner = :1 AND sequence_name = :2");
    let rows = session.rows(&sql, &[text(owner), text(name)])?;
    let Some(row) = rows.first() else {
        return Ok(None);
    };
    let qualified = format!("{}.{}", quote(owner), quote(name));
    let statement = sequence_statement(&qualified, &Cells::new(row, "ALL_SEQUENCES"), 0)?;
    Ok(Some((format!("{statement};"), None)))
}

// `first` is where SEQUENCE_COLUMNS start in the row.
pub(crate) fn sequence_statement(qualified: &str, cells: &Cells<'_>, first: usize) -> Result<String, DriverError> {
    let number = |index: usize| cells.number(first + index);
    let flag = |index: usize, on: &'static str, off: &'static str| if cells.yes(first + index) { on } else { off };
    let cache = match cells.int(first + 5) {
        Some(size) if size > 1 => format!("CACHE {size}"),
        _ => "NOCACHE".to_owned(),
    };
    Ok(format!(
        "CREATE SEQUENCE {qualified} START WITH {} INCREMENT BY {} MINVALUE {} MAXVALUE {} {} {cache} {}",
        number(6)?,
        number(2)?,
        number(0)?,
        number(1)?,
        flag(3, "CYCLE", "NOCYCLE"),
        flag(4, "ORDER", "NOORDER"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_blanks_left_by_a_schema_do_not_come_back() {
        assert_eq!(
            without_padding("FUNCTION", "FUNCTION            twice(n NUMBER) RETURN NUMBER\n"),
            "FUNCTION twice(n NUMBER) RETURN NUMBER"
        );
        assert_eq!(
            without_padding("PACKAGE BODY", "package body  \"Pay\" as\nend;"),
            "package body \"Pay\" as\nend;"
        );
        assert_eq!(
            without_padding("PACKAGE BODY", "package\nbody pay as end;"),
            "package\nbody pay as end;"
        );
    }
}
