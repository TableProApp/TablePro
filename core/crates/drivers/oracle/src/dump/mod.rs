mod client_text;
mod dump_statements;
mod dump_values;
mod oracle_dump;

use std::collections::{HashMap, HashSet};

use tablepro_core::ddl::{BuildDdlError, ColumnDefinition, IdentityStyle};
use tablepro_core::dump::{
    DumpCatalog, DumpObject, DumpObjectKind, DumpScope, DumpSection, DumpSkip, DumpSkipReason, DumpStatement,
    DumpTable, TableScript,
};
use tablepro_core::meta::TableRef;
use tablepro_core::sql_syntax::{SqlGrammar, holds_client_directive, qualify_created_name};
use tablepro_core::{DriverError, UnsupportedFeature, Value};

use crate::catalog::{
    Cells, SEQUENCE_COLUMNS, TableIndex, column_definitions, dictionary_sql, sequence_statement, table_indexes,
    without_padding,
};
use crate::dialect::{OracleDialect, quote};
use crate::encode::{Bind, text};
use crate::fragment::one_expression;
use crate::server::{Relation, Server};
use crate::session::Session;

pub(crate) use client_text::read_object_script;
use client_text::safe_for_client;
use dump_statements::{
    Build, ColumnFacts, Constraint, MaterializedView, References, Rule, Temporary, View, ViewColumn, comment_on,
    create_table, generated_always, qualified, split_alterations,
};
pub(crate) use oracle_dump::OracleDump;

// `{owner}` in each query is what its owner has to be, and `{table}` its table. An identity's sequence comes with its column, and its name is one
// Oracle generated.
const SEQUENCES_SQL: &str = "SELECT s.sequence_owner, s.sequence_name, {columns} \
    FROM sys.all_sequences s \
    JOIN sys.all_objects o ON o.owner = s.sequence_owner AND o.object_name = s.sequence_name \
        AND o.object_type = 'SEQUENCE' AND o.generated = 'N' \
    WHERE s.sequence_owner {owner} ORDER BY s.sequence_owner, s.sequence_name";

const IDENTITIES_SQL: &str = "SELECT i.owner, i.table_name, i.column_name, {columns} \
    FROM {identities} i \
    JOIN sys.all_sequences s ON s.sequence_owner = i.owner AND s.sequence_name = i.sequence_name \
    WHERE i.owner {owner} AND i.table_name {table}";

// What 12.1.0.1 has instead of the sequence's name, which Oracle makes from the table's number.
const UNNAMED_IDENTITIES: &str = "(SELECT c.owner, c.table_name, c.column_name, \
        'ISEQ$$_' || o.object_id AS sequence_name \
    FROM sys.all_tab_identity_cols c \
    JOIN sys.all_objects o ON o.owner = c.owner AND o.object_name = c.table_name AND o.object_type = 'TABLE')";

// Text columns that compare by the session's settings, in a schema where a new column would compare another way. A LOB's
// collation is always this one.
const SESSION_COLLATED_SQL: &str = "SELECT c.owner, c.table_name, c.column_name FROM sys.all_users u \
    JOIN sys.all_tab_cols c ON c.owner = u.username \
    WHERE u.default_collation <> 'USING_NLS_COMP' AND c.collation = 'USING_NLS_COMP' \
        AND c.data_type NOT IN ('CLOB', 'NCLOB') AND c.owner {owner} AND c.table_name {table}";

// What another object makes is left out: the table a materialized view made for itself and its logs, a nested table's
// storage, an index-organized table's overflow and the tables behind an index of another kind.
const TABLES_SQL: &str = "SELECT t.owner, t.table_name, t.temporary, t.duration, t.table_type, \
        (SELECT MAX('Y') FROM sys.all_external_tables x WHERE x.owner = t.owner AND x.table_name = t.table_name), \
        (SELECT MAX('Y') FROM sys.all_nested_tables n \
            WHERE n.owner = t.owner AND n.parent_table_name = t.table_name), \
        m.comments, t.partitioned \
    FROM sys.all_all_tables t \
    LEFT JOIN sys.all_tab_comments m ON m.owner = t.owner AND m.table_name = t.table_name \
    WHERE t.nested = 'NO' AND t.secondary = 'N' AND (t.iot_type IS NULL OR t.iot_type = 'IOT') \
        AND (t.owner, t.table_name) NOT IN ( \
            SELECT v.owner, v.container_name FROM sys.all_mviews v WHERE {made} \
            UNION ALL SELECT l.log_owner, l.log_table FROM sys.all_mview_logs l \
            UNION ALL SELECT l.log_owner, 'RUPD$_' || SUBSTR(l.log_table, 7) FROM sys.all_mview_logs l) \
        AND t.owner {owner} AND t.table_name {table} \
    ORDER BY t.owner, t.table_name";

// A view's constraints are part of its text. The condition is a LONG, which a query may name only on its own.
const CONSTRAINTS_SQL: &str = "SELECT k.owner, k.table_name, k.constraint_name, k.constraint_type, k.status, \
        k.validated, k.deferrable, k.deferred, k.generated, c.column_name, k.delete_rule, k.r_owner, \
        k.r_constraint_name, k.search_condition \
    FROM sys.all_constraints k \
    LEFT JOIN sys.all_cons_columns c ON k.constraint_type <> 'C' AND c.owner = k.owner \
        AND c.constraint_name = k.constraint_name \
    WHERE k.constraint_type IN ('P', 'U', 'C', 'R') AND k.owner {owner} AND k.table_name {table} \
    ORDER BY k.owner, k.table_name, DECODE(k.constraint_type, 'P', 1, 'U', 2, 3), k.constraint_name, c.position";

// The keys the foreign keys point at, some in other schemas. Asking for each foreign key's in turn takes the server 40 ms
// a table.
const REFERENCED_KEYS_SQL: &str = "SELECT r.owner, r.constraint_name, r.table_name, c.column_name \
    FROM sys.all_constraints r \
    JOIN sys.all_cons_columns c ON c.owner = r.owner AND c.constraint_name = r.constraint_name \
    WHERE r.constraint_type IN ('P', 'U') AND (r.owner, r.constraint_name) IN ( \
        SELECT f.r_owner, f.r_constraint_name FROM sys.all_constraints f \
        WHERE f.constraint_type = 'R' AND f.owner {owner} AND f.table_name {table}) \
    ORDER BY r.owner, r.constraint_name, c.position";

const VIEWS_SQL: &str = "SELECT v.owner, v.view_name, {bequeath}, {unsupported}, m.comments, v.editioning_view, v.text \
    FROM sys.all_views v \
    LEFT JOIN sys.all_tab_comments m ON m.owner = v.owner AND m.table_name = v.view_name \
    WHERE v.owner {owner} ORDER BY v.owner, v.view_name";

const MATERIALIZED_VIEWS_SQL: &str = "SELECT v.owner, v.mview_name, v.container_name, v.refresh_mode, \
        v.refresh_method, v.rewrite_enabled, s.refresh_method, s.next, m.comments, v.build_mode, v.last_refresh_date, \
        v.query \
    FROM sys.all_mviews v \
    LEFT JOIN sys.all_snapshots s ON s.owner = v.owner AND s.name = v.mview_name \
    LEFT JOIN sys.all_mview_comments m ON m.owner = v.owner AND m.mview_name = v.mview_name \
    WHERE v.owner {owner} ORDER BY v.owner, v.mview_name";

const VIEW_COLUMNS_SQL: &str = "SELECT c.owner, c.table_name, c.column_name, c.hidden_column, m.comments \
    FROM sys.all_tab_cols c \
    JOIN (SELECT owner, view_name AS name FROM sys.all_views \
        UNION ALL SELECT owner, container_name FROM sys.all_mviews) v \
        ON v.owner = c.owner AND v.name = c.table_name \
    LEFT JOIN sys.all_col_comments m \
        ON m.owner = c.owner AND m.table_name = c.table_name AND m.column_name = c.column_name \
    WHERE {own_column} AND c.owner {owner} \
    ORDER BY c.owner, c.table_name, c.internal_column_id";

// A type that was changed has a row in ALL_OBJECTS for each version it had, the old ones with a version's name.
const SOURCES_SQL: &str = "SELECT o.owner, o.object_type, o.object_name, g.status, s.line, s.text \
    FROM sys.all_objects o \
    LEFT JOIN sys.all_source s ON s.owner = o.owner AND s.name = o.object_name AND s.type = o.object_type \
    LEFT JOIN sys.all_triggers g \
        ON o.object_type = 'TRIGGER' AND g.owner = o.owner AND g.trigger_name = o.object_name \
    WHERE o.object_type IN ('TYPE', 'TYPE BODY', 'FUNCTION', 'PROCEDURE', 'PACKAGE', 'PACKAGE BODY', 'TRIGGER') \
        AND o.generated = 'N' AND o.subobject_name IS NULL AND o.owner {owner} \
    ORDER BY o.owner, o.object_name, o.object_type, s.line";

// The index Oracle makes behind a materialized view comes back with it.
const MATERIALIZED_VIEW_INDEX: &str = "I_SNAP$_";
// So does the comment.
const MATERIALIZED_VIEW_COMMENT: &str = "snapshot table for snapshot ";

type TableKey = (String, String);

pub(crate) fn read_dump_catalog(
    session: &Session<'_>,
    server: &Server,
    dialect: &OracleDialect,
    scope: &DumpScope,
) -> Result<DumpCatalog, DriverError> {
    let mut read = CatalogRead {
        session,
        server,
        dialect,
        scope,
        table: None,
        catalog: DumpCatalog::default(),
    };
    let sources = read.sources()?;
    let mut later = read.programs(sources);
    read.sequences()?;
    let after = read.tables()?;
    read.catalog.objects.extend(after.in_order());
    let mut views = read.view_columns()?;
    read.catalog.objects.append(&mut later.routines);
    read.views(&mut views)?;
    read.materialized_views(&mut views)?;
    read.catalog.objects.append(&mut later.triggers);
    Ok(without_client_commands(read.catalog))
}

pub(crate) fn read_table_script(
    session: &Session<'_>,
    server: &Server,
    dialect: &OracleDialect,
    relation: Relation,
) -> Result<Option<TableScript>, DriverError> {
    let mut read = CatalogRead {
        session,
        server,
        dialect,
        scope: &DumpScope::Schema(relation.owner),
        table: Some(&relation.name),
        catalog: DumpCatalog::default(),
    };
    let after = read.tables()?;
    read.catalog.objects.extend(after.in_order());
    let catalog = without_client_commands(read.catalog);
    if !catalog.tables.is_empty() && !catalog.skipped.is_empty() {
        return Err(DriverError::Unsupported {
            feature: UnsupportedFeature::IncompleteTableScript,
        });
    }
    let (created, after): (Vec<_>, Vec<_>) = catalog
        .objects
        .into_iter()
        .partition(|object| object.kind == DumpObjectKind::Table);
    let (foreign_keys, after): (Vec<_>, Vec<_>) = after
        .into_iter()
        .partition(|object| object.kind == DumpObjectKind::ForeignKey);
    let statements = |objects: Vec<DumpObject>| objects.into_iter().flat_map(|object| object.statements).collect();
    Ok((!created.is_empty()).then(|| TableScript {
        create: statements(created),
        after_rows: statements(after),
        foreign_keys: statements(foreign_keys),
    }))
}

// Names and texts come from the server, and the file is read by someone else's SQL*Plus.
fn without_client_commands(mut catalog: DumpCatalog) -> DumpCatalog {
    let safe = |statements: &[DumpStatement]| statements.iter().map(safe_for_client).collect::<Option<Vec<_>>>();
    for mut object in std::mem::take(&mut catalog.objects) {
        // `None` where a statement can't be written, `Some(None)` where there are none.
        let without_rows = object
            .without_rows
            .as_deref()
            .map(safe)
            .map_or(Some(None), |safe| safe.map(Some));
        match (safe(&object.statements), without_rows) {
            (Some(statements), Some(without_rows)) => {
                object.statements = statements;
                object.without_rows = without_rows;
                catalog.objects.push(object);
            }
            _ => catalog.skipped.push(DumpSkip {
                kind: object.kind,
                schema: object.schema,
                name: object.name,
                reason: DumpSkipReason::SplitsApart,
            }),
        }
    }
    catalog
}

struct CatalogRead<'a> {
    session: &'a Session<'a>,
    server: &'a Server,
    dialect: &'a OracleDialect,
    scope: &'a DumpScope,
    table: Option<&'a str>,
    catalog: DumpCatalog,
}

// Each kind once every table's are in, so a foreign key finds the key it points at. An index that serves a constraint and
// would not come with it goes first.
#[derive(Default)]
struct AfterData {
    positions: Vec<DumpObject>,
    constraint_indexes: Vec<DumpObject>,
    constraints: Vec<DumpObject>,
    indexes: Vec<DumpObject>,
    foreign_keys: Vec<DumpObject>,
    comments: Vec<DumpObject>,
}

impl AfterData {
    fn in_order(self) -> impl Iterator<Item = DumpObject> {
        [
            self.positions,
            self.constraint_indexes,
            self.constraints,
            self.indexes,
            self.foreign_keys,
            self.comments,
        ]
        .into_iter()
        .flatten()
    }

    // A table's constraints and indexes, and what is left out of them.
    fn add_keys(
        &mut self,
        dialect: &OracleDialect,
        table: &Relation,
        constraints: &[&Constraint],
        indexes: &[TableIndex],
    ) -> Vec<DumpSkip> {
        let target = qualified(&table.owner, &table.name);
        let skip = |kind, name: &str, reason| DumpSkip {
            kind,
            schema: Some(table.owner.clone()),
            name: name.to_owned(),
            reason,
        };
        let mut skipped = Vec::new();
        let mut written = HashSet::new();
        for constraint in constraints {
            let (kind, group) = match &constraint.rule {
                // The login may not see the table it points at.
                Rule::ForeignKey(_, references) if references.columns.is_empty() => {
                    let reason = DumpSkipReason::NotReadable;
                    skipped.push(skip(DumpObjectKind::ForeignKey, &constraint.name, reason));
                    continue;
                }
                Rule::ForeignKey(..) => (DumpObjectKind::ForeignKey, &mut self.foreign_keys),
                _ => (DumpObjectKind::Constraint, &mut self.constraints),
            };
            let serving = constraint.index(indexes);
            // One that serves two constraints has to be there for the first of them.
            let separate = serving.filter(|index| {
                let same = |other: &TableIndex| other.owner == index.owner && other.name == index.name;
                let mut served = constraints
                    .iter()
                    .filter(|other| other.index(indexes).is_some_and(same));
                !served.all(|other| other.brings(index, &table.owner, indexes))
            });
            if separate.is_none() {
                written.extend(serving.map(TableIndex::qualified));
            }
            let index_name = separate.map(TableIndex::qualified);
            let add = constraint.add_to(dialect, &target, index_name.as_deref());
            let create = separate.map(|index| index_statement(index, table)).transpose();
            let (add, create) = match (add.ok_or(DumpSkipReason::SplitsApart), create) {
                (Ok(add), Ok(create)) => (add, create),
                (Err(reason), _) | (_, Err(reason)) => {
                    skipped.push(skip(kind, &constraint.name, reason));
                    continue;
                }
            };
            if let (Some(index), Some(create)) = (separate, create)
                && written.insert(index.qualified())
            {
                let object = after_data(DumpObjectKind::Index, table, &index.name, vec![create]);
                self.constraint_indexes.push(object);
            }
            group.push(after_data(kind, table, &constraint.name, vec![DumpStatement::new(add)]));
        }
        for index in indexes {
            if !written.insert(index.qualified()) {
                continue;
            }
            match index_statement(index, table) {
                Ok(create) => {
                    let object = after_data(DumpObjectKind::Index, table, &index.name, vec![create]);
                    self.indexes.push(object);
                }
                Err(reason) => skipped.push(skip(DumpObjectKind::Index, &index.name, reason)),
            }
        }
        skipped
    }
}

fn after_data(kind: DumpObjectKind, table: &Relation, name: &str, statements: Vec<DumpStatement>) -> DumpObject {
    DumpObject::new(
        kind,
        DumpSection::AfterData,
        Some(table.owner.clone()),
        name,
        statements,
    )
}

// In the order the file makes them where none names another.
#[derive(Default)]
struct LaterPrograms {
    routines: Vec<DumpObject>,
    triggers: Vec<DumpObject>,
}

struct Source {
    owner: String,
    kind: String,
    name: String,
    disabled: bool,
    lines: Vec<String>,
}

impl CatalogRead<'_> {
    fn rows(&self, sql: &str) -> Result<Vec<Vec<Value>>, DriverError> {
        let (owner, mut binds) = scope_condition(self.scope);
        binds.extend(self.table.map(text));
        let table = self.table.map_or("IS NOT NULL", |_| "= :2");
        let sql = sql.replace("{owner}", owner).replace("{table}", table);
        let sql = dictionary_sql(&sql, self.server.info.major);
        self.session.rows(&sql, &binds)
    }

    fn skip(&mut self, kind: DumpObjectKind, owner: &str, name: &str, reason: DumpSkipReason) {
        self.catalog.skipped.push(DumpSkip {
            kind,
            schema: Some(owner.to_owned()),
            name: name.to_owned(),
            reason,
        });
    }

    fn sequences(&mut self) -> Result<(), DriverError> {
        for row in self.rows(&SEQUENCES_SQL.replace("{columns}", SEQUENCE_COLUMNS))? {
            let cells = Cells::new(&row, "ALL_SEQUENCES");
            let (owner, name) = (cells.required_text(0)?, cells.required_text(1)?);
            let create = sequence_statement(&qualified(&owner, &name), &cells, 2)?;
            self.catalog.objects.push(DumpObject::new(
                DumpObjectKind::Sequence,
                DumpSection::BeforeData,
                Some(owner),
                name,
                vec![DumpStatement::new(create)],
            ));
        }
        Ok(())
    }

    // The options of each identity's sequence, which starts where it is now.
    fn identities(&self) -> Result<HashMap<TableKey, HashMap<String, String>>, DriverError> {
        let mut identities: HashMap<TableKey, HashMap<String, String>> = HashMap::new();
        let mut sql = IDENTITIES_SQL.replace("{columns}", SEQUENCE_COLUMNS);
        if self.server.info.major == 12 && !self.server.names_identity_sequences {
            sql = sql.replace("{identities}", UNNAMED_IDENTITIES);
        }
        for row in self.rows(&sql)? {
            let cells = Cells::new(&row, "ALL_TAB_IDENTITY_COLS");
            let create = sequence_statement("", &cells, 3)?;
            let options = create.trim_start_matches("CREATE SEQUENCE").trim_start().to_owned();
            identities
                .entry((cells.required_text(0)?, cells.required_text(1)?))
                .or_default()
                .insert(cells.required_text(2)?, options);
        }
        Ok(identities)
    }

    fn session_collated(&self) -> Result<HashMap<TableKey, HashSet<String>>, DriverError> {
        let mut columns: HashMap<TableKey, HashSet<String>> = HashMap::new();
        if !self.server.info.at_least(12, 2, 0) {
            return Ok(columns);
        }
        for row in self.rows(SESSION_COLLATED_SQL)? {
            let cells = Cells::new(&row, "ALL_TAB_COLS");
            columns
                .entry((cells.required_text(0)?, cells.required_text(1)?))
                .or_default()
                .insert(cells.required_text(2)?);
        }
        Ok(columns)
    }

    fn referenced_keys(&self) -> Result<HashMap<(String, String), References>, DriverError> {
        let mut keys: HashMap<(String, String), References> = HashMap::new();
        for row in self.rows(REFERENCED_KEYS_SQL)? {
            let cells = Cells::new(&row, "ALL_CONSTRAINTS");
            let owner = cells.required_text(0)?;
            let table = qualified(&owner, &cells.required_text(2)?);
            keys.entry((owner, cells.required_text(1)?))
                .or_insert_with(|| References {
                    table,
                    ..References::default()
                })
                .columns
                .push(cells.required_text(3)?);
        }
        Ok(keys)
    }

    fn constraints(&self) -> Result<HashMap<TableKey, Vec<Constraint>>, DriverError> {
        let referenced = self.referenced_keys()?;
        let mut tables: HashMap<TableKey, Vec<Constraint>> = HashMap::new();
        for row in self.rows(CONSTRAINTS_SQL)? {
            let cells = Cells::new(&row, "ALL_CONSTRAINTS");
            let table = tables
                .entry((cells.required_text(0)?, cells.required_text(1)?))
                .or_default();
            let name = cells.required_text(2)?;
            let column = cells.text(9);
            if let Some(Constraint {
                name: last,
                rule: Rule::PrimaryKey(columns) | Rule::Unique(columns) | Rule::ForeignKey(columns, _),
                ..
            }) = table.last_mut()
                && *last == name
            {
                columns.extend(column);
                continue;
            }
            let rule = match cells.required_text(3)?.as_str() {
                "R" => {
                    let key = (cells.required_text(11)?, cells.required_text(12)?);
                    let references = referenced.get(&key).cloned().unwrap_or_default();
                    let on_delete = cells.text(10);
                    Rule::ForeignKey(
                        column.into_iter().collect(),
                        References {
                            on_delete,
                            ..references
                        },
                    )
                }
                "P" => Rule::PrimaryKey(column.into_iter().collect()),
                "U" => Rule::Unique(column.into_iter().collect()),
                _ => Rule::Check(cells.required_text(13)?),
            };
            table.push(Constraint {
                name,
                generated_name: cells.is(8, "GENERATED NAME"),
                rule,
                disabled: cells.is(4, "DISABLED"),
                validated: cells.is(5, "VALIDATED"),
                deferrable: cells.is(6, "DEFERRABLE"),
                deferred: cells.is(7, "DEFERRED"),
            });
        }
        Ok(tables)
    }

    fn tables(&mut self) -> Result<AfterData, DriverError> {
        let mut identities = self.identities()?;
        let mut session_collated = self.session_collated()?;
        let mut constraints = self.constraints()?;
        let mut after = AfterData::default();
        // Asked for by its name, the table a materialized view was made on answers as the view, which has its text.
        let made = match self.table {
            Some(_) => "v.container_name IS NOT NULL",
            None => "v.build_mode <> 'PREBUILT'",
        };
        for row in self.rows(&TABLES_SQL.replace("{made}", made))? {
            let cells = Cells::new(&row, "ALL_ALL_TABLES");
            let key = (cells.required_text(0)?, cells.required_text(1)?);
            // An external table's rows are in files of the server. A table of objects, or with a table in a column, has
            // rows no INSERT here can write.
            let unsupported = cells.text(4).is_some() || cells.yes(5) || cells.yes(6);
            if unsupported {
                self.skip(DumpObjectKind::Table, &key.0, &key.1, DumpSkipReason::NotSupported);
                continue;
            }
            // Without its partitions a table takes rows the original refuses.
            let partitioned = cells.yes(8);
            if self.table.is_some() && partitioned {
                return Err(DriverError::Unsupported {
                    feature: UnsupportedFeature::PartitionedTableScript,
                });
            }
            let temporary = cells.yes(2).then(|| match cells.is(3, "SYS$SESSION") {
                true => Temporary::Session,
                false => Temporary::Transaction,
            });
            let own = constraints.remove(&key).unwrap_or_default();
            let facts = ColumnFacts {
                identity_options: identities.remove(&key).unwrap_or_default(),
                session_collated: session_collated.remove(&key).unwrap_or_default(),
                ..ColumnFacts::default()
            };
            let name = key.clone();
            let written = self.table(key, temporary, own, facts, cells.text(7), &mut after)?;
            if written && partitioned {
                let reason = DumpSkipReason::PartitioningNotCarried;
                self.skip(DumpObjectKind::Table, &name.0, &name.1, reason);
            }
        }
        Ok(after)
    }

    fn table(
        &mut self,
        (owner, name): TableKey,
        temporary: Option<Temporary>,
        constraints: Vec<Constraint>,
        facts: ColumnFacts,
        comment: Option<String>,
        after: &mut AfterData,
    ) -> Result<bool, DriverError> {
        let relation = Relation {
            owner: owner.clone(),
            name: name.clone(),
        };
        let table = TableRef::new(Some(owner.clone()), name.clone());
        let target = qualified(&owner, &name);
        let columns = column_definitions(self.session, self.server, &relation)?;
        let (inline, later): (Vec<_>, Vec<_>) = constraints
            .iter()
            .partition(|constraint| constraint.not_null_column().is_some());
        let facts = ColumnFacts {
            not_null: inline
                .iter()
                .filter_map(|constraint| {
                    let column = constraint.not_null_column()?.to_owned();
                    Some((column, constraint.chosen_name().map(str::to_owned)))
                })
                .collect(),
            ..facts
        };
        let create = match create_table(self.dialect, &table, temporary, &columns, &facts) {
            Ok(create) => Some(DumpStatement::new(create)),
            // A type or an expression that is more than one.
            Err(BuildDdlError::Refused { .. } | BuildDdlError::InvalidType { .. }) => None,
            Err(error) => {
                return Err(DriverError::Protocol(format!("{target} has no CREATE TABLE: {error}")));
            }
        };
        // Its rows, keys and indexes go with it.
        let Some(create) = create.filter(|create| safe_for_client(create).is_some()) else {
            self.skip(DumpObjectKind::Table, &owner, &name, DumpSkipReason::SplitsApart);
            return Ok(false);
        };
        self.catalog
            .objects
            .push(DumpObject::table(table.clone(), vec![create]));
        self.catalog.tables.push(DumpTable {
            rows: temporary.is_none(),
            ..DumpTable::new(table.clone())
        });

        let object = |kind, statements| after_data(kind, &relation, &name, statements);
        let always = columns
            .iter()
            .filter(|column| column.attributes.identity == IdentityStyle::GeneratedAlways);
        after.positions.extend(always.map(|column| {
            let restore = generated_always(&target, column.name());
            object(DumpObjectKind::SequenceValue, vec![DumpStatement::new(restore)])
        }));
        let indexes = table_indexes(self.session, &relation)?;
        let skipped = after.add_keys(self.dialect, &relation, &later, &indexes);
        self.catalog.skipped.extend(skipped);
        let comments = table_comments(&target, comment.as_deref(), &columns);
        if !comments.is_empty() {
            after.comments.push(object(DumpObjectKind::Comment, comments));
        }
        Ok(true)
    }

    fn view_columns(&self) -> Result<HashMap<TableKey, Vec<ViewColumn>>, DriverError> {
        let mut views: HashMap<TableKey, Vec<ViewColumn>> = HashMap::new();
        for row in self.rows(VIEW_COLUMNS_SQL)? {
            let cells = Cells::new(&row, "ALL_TAB_COLS");
            views
                .entry((cells.required_text(0)?, cells.required_text(1)?))
                .or_default()
                .push(view_column(&cells)?);
        }
        Ok(views)
    }

    fn views(&mut self, columns: &mut HashMap<TableKey, Vec<ViewColumn>>) -> Result<(), DriverError> {
        for row in self.rows(&views_sql(self.server))? {
            let cells = Cells::new(&row, "ALL_VIEWS");
            let (owner, name) = (cells.required_text(0)?, cells.required_text(1)?);
            let Some(text) = cells.text(6) else {
                self.skip(DumpObjectKind::View, &owner, &name, DumpSkipReason::NoDefinition);
                continue;
            };
            // A view of objects, or of documents it also writes, takes a clause its text does not have.
            if cells.yes(3) {
                self.skip(DumpObjectKind::View, &owner, &name, DumpSkipReason::NotSupported);
                continue;
            }
            let target = qualified(&owner, &name);
            let columns = columns.remove(&(owner.clone(), name.clone())).unwrap_or_default();
            let view = view(&cells, target.clone(), columns, text);
            let mut statements = vec![DumpStatement::new(view.create(true))];
            statements.extend(view_comments("TABLE", &target, cells.text(4), &view.columns));
            self.program(DumpObjectKind::View, owner, name, statements);
        }
        Ok(())
    }

    fn materialized_views(&mut self, columns: &mut HashMap<TableKey, Vec<ViewColumn>>) -> Result<(), DriverError> {
        for row in self.rows(MATERIALIZED_VIEWS_SQL)? {
            let cells = Cells::new(&row, "ALL_MVIEWS");
            let (owner, name, container) = (
                cells.required_text(0)?,
                cells.required_text(1)?,
                cells.required_text(2)?,
            );
            let Some(query) = cells.text(11) else {
                self.skip(
                    DumpObjectKind::MaterializedView,
                    &owner,
                    &name,
                    DumpSkipReason::NoDefinition,
                );
                continue;
            };
            let target = qualified(&owner, &name);
            let columns = columns.remove(&(owner.clone(), container.clone())).unwrap_or_default();
            let Some(view) = materialized_view(&cells, target.clone(), columns, query) else {
                self.skip(
                    DumpObjectKind::MaterializedView,
                    &owner,
                    &name,
                    DumpSkipReason::SplitsApart,
                );
                continue;
            };
            let relation = Relation {
                owner: owner.clone(),
                name: container,
            };
            // The table it was made on is in the file with its rows, indexes and comments.
            let prebuilt = view.build == Build::Prebuilt;
            let mut beside = Vec::new();
            for index in table_indexes(self.session, &relation)? {
                if prebuilt || index.constraint.is_some() || index.name.starts_with(MATERIALIZED_VIEW_INDEX) {
                    continue;
                }
                match index_statement(&index, &relation) {
                    Ok(create) => beside.push(create),
                    Err(reason) => self.skip(DumpObjectKind::Index, &owner, &index.name, reason),
                }
            }
            let columns = if prebuilt { &[] } else { view.columns.as_slice() };
            beside.extend(view_comments(
                "MATERIALIZED VIEW",
                &target,
                own_comment(&cells),
                columns,
            ));
            let built = |build: Build| {
                let view = MaterializedView { build, ..view.clone() };
                let mut statements = vec![DumpStatement::new(view.create())];
                statements.extend(beside.iter().cloned());
                statements
            };
            // One made to wait has its rows once it was refreshed.
            let refreshed = !cells.is_null(10);
            let (with_rows, without_rows) = match view.build {
                Build::Prebuilt => (Build::Prebuilt, Build::Prebuilt),
                Build::Deferred if !refreshed => (Build::Deferred, Build::Deferred),
                _ => (Build::Immediate, Build::Deferred),
            };
            let mut object = DumpObject::new(
                DumpObjectKind::MaterializedView,
                DumpSection::Programs,
                Some(owner),
                name,
                built(with_rows),
            );
            object.without_rows = Some(built(without_rows));
            self.catalog.objects.push(object);
        }
        Ok(())
    }

    fn program(&mut self, kind: DumpObjectKind, owner: String, name: String, statements: Vec<DumpStatement>) {
        self.catalog.objects.push(DumpObject::new(
            kind,
            DumpSection::Programs,
            Some(owner),
            name,
            statements,
        ));
    }

    fn sources(&self) -> Result<Vec<Source>, DriverError> {
        let mut sources: Vec<Source> = Vec::new();
        for row in self.rows(SOURCES_SQL)? {
            let cells = Cells::new(&row, "ALL_SOURCE");
            let (owner, kind, name) = (
                cells.required_text(0)?,
                cells.required_text(1)?,
                cells.required_text(2)?,
            );
            // An empty line of the source is NULL, and so is every line of an object with none to read.
            let line = cells.int(4).map(|_| cells.text(5).unwrap_or_default());
            match sources.last_mut() {
                Some(last) if last.owner == owner && last.kind == kind && last.name == name => last.lines.extend(line),
                _ => sources.push(Source {
                    disabled: cells.is(3, "DISABLED"),
                    lines: line.into_iter().collect(),
                    owner,
                    kind,
                    name,
                }),
            }
        }
        Ok(sources)
    }

    fn programs(&mut self, sources: Vec<Source>) -> LaterPrograms {
        let mut later = LaterPrograms::default();
        for source in sources {
            let kind = match source.kind.as_str() {
                "TYPE" | "TYPE BODY" => DumpObjectKind::Type,
                "PACKAGE" | "PACKAGE BODY" => DumpObjectKind::Package,
                "FUNCTION" => DumpObjectKind::Function,
                "PROCEDURE" => DumpObjectKind::Procedure,
                _ => DumpObjectKind::Trigger,
            };
            let statements = match source_statements(&source) {
                Ok(statements) => statements,
                Err(reason) => {
                    self.skip(kind, &source.owner, &source.name, reason);
                    continue;
                }
            };
            // A body goes after what it is the body of, which its own name would not tell apart from it.
            let name = match source.kind.ends_with(" BODY") {
                true => format!("{} body", source.name),
                false => source.name,
            };
            let object = |section: DumpSection| DumpObject::new(kind, section, Some(source.owner), name, statements);
            match source.kind.as_str() {
                "FUNCTION" | "PROCEDURE" => later.routines.push(object(DumpSection::Programs)),
                "TRIGGER" => later.triggers.push(object(DumpSection::Triggers)),
                // A table can have a column of the type, or an index on what the package computes.
                _ => self.catalog.objects.push(object(DumpSection::BeforeData)),
            }
        }
        later
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ViewText {
    View,
    Materialized,
    // For a file without the table it was made on, so it fills one of its own.
    MaterializedAlone,
}

pub(crate) struct ViewDefinition {
    pub(crate) sql: String,
    pub(crate) comments: Vec<DumpStatement>,
}

impl ViewDefinition {
    // Making a view again drops its comments, so its text for the editor puts them back.
    pub(crate) fn editor_text(&self) -> String {
        let mut text = self.sql.clone();
        let mut end = "\n/\n";
        for comment in &self.comments {
            text.push_str(end);
            text.push_str(&comment.sql);
            end = if comment.body { "\n/\n" } else { ";\n" };
        }
        if !self.comments.is_empty() {
            text.push_str(end.trim_end());
        }
        text
    }

    pub(crate) fn splits_apart(&self) -> bool {
        let comments = self.comments.iter().map(|comment| &comment.sql);
        std::iter::once(&self.sql)
            .chain(comments)
            .any(|sql| holds_client_directive(sql, SqlGrammar::Oracle))
    }
}

// The statement that makes one view again, or a materialized view with its rows.
pub(crate) fn view_definition(
    session: &Session<'_>,
    server: &Server,
    relation: &Relation,
    what: ViewText,
) -> Result<Option<ViewDefinition>, DriverError> {
    let read = |sql: &str, named: &str, name: &str| {
        let sql = sql.replace("{owner}", &format!("= :1 AND {named} = :2"));
        let sql = dictionary_sql(&sql, server.info.major);
        session.rows(&sql, &[text(&relation.owner), text(name)])
    };
    let columns = |table: &str| {
        read(VIEW_COLUMNS_SQL, "c.table_name", table)?
            .iter()
            .map(|row| view_column(&Cells::new(row, "ALL_TAB_COLS")))
            .collect::<Result<Vec<_>, _>>()
    };
    let target = qualified(&relation.owner, &relation.name);
    let rows = match what {
        ViewText::View => read(&views_sql(server), "v.view_name", &relation.name)?,
        _ => read(MATERIALIZED_VIEWS_SQL, "v.mview_name", &relation.name)?,
    };
    let Some(row) = rows.first() else {
        return Ok(None);
    };
    if what != ViewText::View {
        let cells = Cells::new(row, "ALL_MVIEWS");
        let Some(query) = cells.text(11) else {
            return Ok(None);
        };
        let columns = columns(&cells.required_text(2)?)?;
        let comments = view_comments("MATERIALIZED VIEW", &target, own_comment(&cells), &columns);
        return Ok(materialized_view(&cells, target, columns, query).map(|mut view| {
            if what == ViewText::MaterializedAlone && view.build == Build::Prebuilt {
                view.build = Build::Immediate;
            }
            ViewDefinition {
                sql: view.create(),
                comments,
            }
        }));
    }
    let cells = Cells::new(row, "ALL_VIEWS");
    // Its text says nothing of the objects or documents it gives.
    if cells.yes(3) {
        return Err(DriverError::Unsupported {
            feature: UnsupportedFeature::ObjectDefinitions,
        });
    }
    let Some(text) = cells.text(6) else {
        return Ok(None);
    };
    let columns = columns(&relation.name)?;
    Ok(Some(ViewDefinition {
        comments: view_comments("TABLE", &target, cells.text(4), &columns),
        sql: view(&cells, target, columns, text).create(false),
    }))
}

fn view(cells: &Cells<'_>, name: String, columns: Vec<ViewColumn>, text: String) -> View {
    View {
        name,
        columns,
        invoker: cells.is(2, "CURRENT_USER"),
        editioning: cells.yes(5),
        text,
    }
}

fn view_column(cells: &Cells<'_>) -> Result<ViewColumn, DriverError> {
    Ok(ViewColumn {
        name: cells.required_text(2)?,
        invisible: cells.yes(3),
        comment: cells.text(4),
    })
}

// `None` where the time of its next refresh is more than one expression.
fn materialized_view(
    cells: &Cells<'_>,
    name: String,
    columns: Vec<ViewColumn>,
    query: String,
) -> Option<MaterializedView> {
    let next = match cells.text(7) {
        Some(next) => Some(one_expression(next.trim())?.into_owned()),
        None => None,
    };
    Some(MaterializedView {
        name,
        columns,
        build: match cells.text(9).as_deref() {
            Some("DEFERRED") => Build::Deferred,
            Some("PREBUILT") => Build::Prebuilt,
            _ => Build::Immediate,
        },
        mode: cells.text(3).unwrap_or_default(),
        method: cells.text(4).unwrap_or_default(),
        rewrites: cells.yes(5),
        by_rowid: cells.is(6, "ROWID"),
        next,
        query,
    })
}

fn scope_condition(scope: &DumpScope) -> (&'static str, Vec<Bind>) {
    match scope {
        DumpScope::Schema(schema) => ("= :1", vec![text(schema)]),
        DumpScope::Database => (
            "IN (SELECT username FROM {users} WHERE oracle_maintained = 'N')",
            Vec::new(),
        ),
    }
}

fn views_sql(server: &Server) -> String {
    let of_documents = match server.info.at_least(23, 4, 0) {
        true => {
            " OR EXISTS (SELECT 1 FROM sys.all_json_duality_views d \
             WHERE d.view_owner = v.owner AND d.view_name = v.view_name)"
        }
        false => "",
    };
    let unsupported = format!("CASE WHEN v.view_type IS NOT NULL{of_documents} THEN 'Y' END");
    VIEWS_SQL.replace("{unsupported}", &unsupported)
}

fn index_statement(index: &TableIndex, relation: &Relation) -> Result<DumpStatement, DumpSkipReason> {
    let create = DumpStatement::new(index.create(relation).ok_or(DumpSkipReason::NotSupported)?);
    match safe_for_client(&create) {
        Some(_) => Ok(create),
        None => Err(DumpSkipReason::SplitsApart),
    }
}

fn table_comments(target: &str, comment: Option<&str>, columns: &[ColumnDefinition]) -> Vec<DumpStatement> {
    let of_columns = columns
        .iter()
        .filter_map(|column| Some((column.name(), column.info.comment.as_deref()?)))
        .map(|(column, comment)| comment_on(&format!("COLUMN {target}.{}", quote(column)), comment));
    comment
        .map(|comment| comment_on(&format!("TABLE {target}"), comment))
        .into_iter()
        .chain(of_columns)
        .collect()
}

fn own_comment(materialized: &Cells<'_>) -> Option<String> {
    let comment = materialized.text(8);
    comment.filter(|comment| !comment.starts_with(MATERIALIZED_VIEW_COMMENT))
}

fn view_comments(kind: &str, target: &str, own: Option<String>, columns: &[ViewColumn]) -> Vec<DumpStatement> {
    let own = own.map(|comment| comment_on(&format!("{kind} {target}"), &comment));
    own.into_iter().chain(column_comments(target, columns)).collect()
}

fn column_comments(target: &str, columns: &[ViewColumn]) -> Vec<DumpStatement> {
    columns
        .iter()
        .filter_map(|column| Some((&column.name, column.comment.as_deref()?)))
        .map(|(column, comment)| comment_on(&format!("COLUMN {target}.{}", quote(column)), comment))
        .collect()
}

fn source_statements(source: &Source) -> Result<Vec<DumpStatement>, DumpSkipReason> {
    if source.lines.is_empty() {
        return Err(DumpSkipReason::NoDefinition);
    }
    let owner = quote(&source.owner);
    let texts = match source.kind.as_str() {
        "TYPE" => split_alterations(&source.lines),
        _ => vec![source.lines.concat()],
    };
    let mut statements = Vec::new();
    for (position, text) in texts.iter().enumerate() {
        let sql = match position {
            0 => format!("CREATE OR REPLACE {}", without_padding(&source.kind, text)),
            _ => without_padding("ALTER TYPE", text),
        };
        statements.push(DumpStatement {
            sql: qualify_created_name(&sql, SqlGrammar::Oracle, &owner),
            // SQL*Plus reads ALTER TYPE as SQL, up to its `;`.
            body: position == 0,
        });
    }
    if source.disabled {
        statements.push(DumpStatement::new(format!(
            "ALTER TRIGGER {} DISABLE",
            qualified(&source.owner, &source.name)
        )));
    }
    Ok(statements)
}

#[cfg(test)]
mod tests {
    use tablepro_core::sql_syntax::script::{LexicalSettings, ScriptPlan};

    use super::*;
    use crate::catalog::index_rows::{orders, read, row};

    fn source(kind: &str, lines: &[&str]) -> Source {
        Source {
            owner: "SHOP".to_owned(),
            kind: kind.to_owned(),
            name: "T".to_owned(),
            disabled: false,
            lines: lines.iter().map(|line| (*line).to_owned()).collect(),
        }
    }

    fn sql(source: &Source) -> Vec<String> {
        source_statements(source)
            .unwrap()
            .into_iter()
            .map(|statement| statement.sql)
            .collect()
    }

    #[test]
    fn a_views_text_puts_its_comments_back() {
        let view = |sql: &str, comments: &[&str]| ViewDefinition {
            sql: sql.to_owned(),
            comments: comments.iter().map(|comment| comment_on("TABLE v", comment)).collect(),
        };
        let statements = |view: &ViewDefinition| {
            let text = view.editor_text();
            let settings = LexicalSettings::default_for(SqlGrammar::Oracle);
            let plan = ScriptPlan::build(&text, SqlGrammar::Oracle, settings);
            let statements = plan
                .statements()
                .iter()
                .map(|statement| statement.text(&text).to_owned());
            statements.collect::<Vec<_>>()
        };

        let commented = view("CREATE VIEW v AS\nSELECT 1 a FROM dual -- one", &["it's", "a\nb", "c"]);
        let sent = statements(&commented);
        assert_eq!(sent[0], "CREATE VIEW v AS\nSELECT 1 a FROM dual");
        let comments = commented.comments.iter().map(|comment| comment.sql.clone());
        assert_eq!(sent[1..], comments.collect::<Vec<_>>());
        assert!(!commented.splits_apart());

        assert_eq!(
            view("CREATE VIEW v AS SELECT 1 a FROM dual", &[]).editor_text(),
            "CREATE VIEW v AS SELECT 1 a FROM dual"
        );
        assert!(view("CREATE VIEW v AS\nSELECT 1 a\n/\nFROM dual", &[]).splits_apart());
    }

    fn unique(name: &str, columns: &[&str]) -> Constraint {
        Constraint {
            name: name.to_owned(),
            generated_name: false,
            rule: Rule::Unique(columns.iter().map(|column| (*column).to_owned()).collect()),
            disabled: false,
            validated: true,
            deferrable: false,
            deferred: false,
        }
    }

    fn keys(constraints: &[Constraint], rows: &[Vec<Value>]) -> Vec<String> {
        let mut after = AfterData::default();
        let constraints: Vec<_> = constraints.iter().collect();
        let skipped = after.add_keys(&OracleDialect::new(19), &orders(), &constraints, &read(rows));
        assert_eq!(skipped, []);
        after
            .in_order()
            .flat_map(|object| object.statements)
            .map(|statement| statement.sql.replace("\"SHOP\".\"ORDERS\"", "t").replace('"', ""))
            .collect()
    }

    #[test]
    fn an_index_someone_made_for_a_constraint_is_made_before_it() {
        let written = keys(
            &[unique("UC", &["A"])],
            &[
                row("SHOP", "IX", false, Some(("UC", 1)), "A"),
                row("SHOP", "IX", false, Some(("UC", 1)), "B"),
                row("SHOP", "UC", true, None, "B"),
            ],
        );

        assert_eq!(
            written,
            [
                "CREATE INDEX SHOP.IX ON t (A, B)",
                "ALTER TABLE t ADD CONSTRAINT UC UNIQUE (A) USING INDEX SHOP.IX",
                "CREATE UNIQUE INDEX SHOP.UC ON t (B)",
            ]
        );
    }

    #[test]
    fn an_index_that_comes_with_its_constraint_is_not_written() {
        let own = [row("SHOP", "UC", true, Some(("UC", 1)), "A")];
        assert_eq!(
            keys(&[unique("UC", &["A"])], &own),
            ["ALTER TABLE t ADD CONSTRAINT UC UNIQUE (A)"]
        );

        let elsewhere = [row("AUDIT", "UC", true, Some(("UC", 1)), "A")];
        let plain = [row("SHOP", "UC", false, Some(("UC", 1)), "A")];
        for (rows, first) in [
            (elsewhere, "CREATE UNIQUE INDEX AUDIT.UC ON t (A)"),
            (plain, "CREATE INDEX SHOP.UC ON t (A)"),
        ] {
            assert_eq!(keys(&[unique("UC", &["A"])], &rows)[0], first);
        }
    }

    #[test]
    fn an_index_of_two_constraints_is_there_for_the_first() {
        let written = keys(
            &[unique("A1", &["B", "A"]), unique("U2", &["A", "B"])],
            &[
                row("SHOP", "U2", true, Some(("A1", 2)), "A"),
                row("SHOP", "U2", true, Some(("A1", 2)), "B"),
                row("SHOP", "U2", true, Some(("U2", 2)), "A"),
                row("SHOP", "U2", true, Some(("U2", 2)), "B"),
            ],
        );

        assert_eq!(
            written,
            [
                "CREATE UNIQUE INDEX SHOP.U2 ON t (A, B)",
                "ALTER TABLE t ADD CONSTRAINT A1 UNIQUE (B, A) USING INDEX SHOP.U2",
                "ALTER TABLE t ADD CONSTRAINT U2 UNIQUE (A, B) USING INDEX SHOP.U2",
            ]
        );
    }

    #[test]
    fn a_schema_is_bound_and_a_database_leaves_out_oracles_own_users() {
        assert_eq!(scope_condition(&DumpScope::Schema("SHOP".to_owned())).0, "= :1");
        let (condition, binds) = scope_condition(&DumpScope::Database);
        assert!(condition.contains("oracle_maintained = 'N'") && binds.is_empty());
        for query in [
            SEQUENCES_SQL,
            IDENTITIES_SQL,
            TABLES_SQL,
            CONSTRAINTS_SQL,
            REFERENCED_KEYS_SQL,
            VIEWS_SQL,
            MATERIALIZED_VIEWS_SQL,
            VIEW_COLUMNS_SQL,
            SOURCES_SQL,
        ] {
            assert_eq!(query.matches("{owner}").count(), 1, "a bind is given once: {query}");
        }
        for query in [IDENTITIES_SQL, TABLES_SQL, CONSTRAINTS_SQL, REFERENCED_KEYS_SQL] {
            assert_eq!(query.matches("{table}").count(), 1, "a bind is given once: {query}");
        }
    }

    #[test]
    fn a_disabled_trigger_is_made_in_its_schema_and_turned_off() {
        let trigger = Source {
            disabled: true,
            ..source(
                "TRIGGER",
                &["trigger t before insert on orders\n", "begin null; end;\n"],
            )
        };

        assert_eq!(
            sql(&trigger),
            [
                "CREATE OR REPLACE trigger \"SHOP\".t before insert on \"SHOP\".orders\nbegin null; end;",
                "ALTER TRIGGER \"SHOP\".\"T\" DISABLE",
            ]
        );
    }

    #[test]
    fn a_changed_type_is_made_and_then_changed() {
        assert_eq!(
            sql(&source(
                "TYPE",
                &[
                    "type t as object (a number)\n",
                    " alter type t add attribute (b number) cascade"
                ]
            )),
            [
                "CREATE OR REPLACE type \"SHOP\".t as object (a number)",
                "alter type \"SHOP\".t add attribute (b number) cascade",
            ]
        );
    }

    #[test]
    fn a_change_of_a_type_is_checked_as_sql() {
        let changed = |change: &str| {
            let statements = source_statements(&source("TYPE", &["type t as object (a number)\n", change])).unwrap();
            safe_for_client(&statements[1]).map(|statement| (statement.sql, statement.body))
        };

        assert_eq!(
            changed("alter type t add attribute (\n\nb number)"),
            Some(("alter type \"SHOP\".t add attribute (\nb number)".to_owned(), false))
        );
        for change in ["alter type t compile;\nHOST id", "Alter\ttype t compile;\nHOST id"] {
            assert_eq!(changed(change), None, "{change}");
        }
    }

    #[test]
    fn a_unit_no_file_can_carry_is_left_out_with_its_reason() {
        assert_eq!(
            source_statements(&source("FUNCTION", &[])),
            Err(DumpSkipReason::NoDefinition)
        );
        let split = source_statements(&source(
            "PROCEDURE",
            &["procedure t is\n", "begin a := 4\n", "/\n", "2; end;"],
        ));
        let object = |name: &str, statements: Vec<DumpStatement>| {
            DumpObject::new(DumpObjectKind::Procedure, DumpSection::Programs, None, name, statements)
        };
        let mut only_with_rows = object("rows", vec![DumpStatement::new("SELECT '\n/\n'")]);
        only_with_rows.without_rows = Some(vec![DumpStatement::new("SELECT 1")]);

        let catalog = without_client_commands(DumpCatalog {
            objects: vec![
                object("split", split.unwrap()),
                only_with_rows,
                object("kept", vec![DumpStatement::new("SELECT 1")]),
            ],
            ..DumpCatalog::default()
        });

        let skipped: Vec<_> = catalog
            .skipped
            .iter()
            .map(|skip| (skip.name.as_str(), skip.reason))
            .collect();
        assert_eq!(
            skipped,
            [
                ("split", DumpSkipReason::SplitsApart),
                ("rows", DumpSkipReason::SplitsApart)
            ]
        );
        assert_eq!(catalog.objects.len(), 1);
    }
}
