use tablepro_core::meta::{IndexInfo, IndexKey};
use tablepro_core::{DriverError, Value};

use super::{Cells, relation_rows};
use crate::dialect::{quote, string_literal};
use crate::fragment::one_expression;
use crate::server::Relation;
use crate::session::Session;

// 11.2 leaves INDEX_OWNER empty.
const INDEXES_SQL: &str = "SELECT i.index_name, i.uniqueness, i.index_type, i.visibility, i.ityp_owner, i.ityp_name, \
        i.parameters, k.constraint_name, k.constraint_type, k.validated, c.column_name, c.descend, e.column_expression, \
        i.owner, (SELECT COUNT(*) FROM sys.all_cons_columns n \
            WHERE n.owner = k.owner AND n.constraint_name = k.constraint_name) AS constrained, i.generated \
    FROM sys.all_indexes i \
    JOIN sys.all_ind_columns c ON c.index_owner = i.owner AND c.index_name = i.index_name \
    LEFT JOIN sys.all_ind_expressions e \
        ON e.index_owner = c.index_owner AND e.index_name = c.index_name AND e.column_position = c.column_position \
    LEFT JOIN sys.all_constraints k \
        ON k.owner = i.table_owner AND k.table_name = i.table_name AND k.index_name = i.index_name \
        AND (k.index_owner IS NULL OR k.index_owner = i.owner) \
        AND k.constraint_type IN ('P', 'U') AND k.status = 'ENABLED' \
    WHERE i.table_owner = :1 AND i.table_name = :2 \
    ORDER BY i.index_name, i.owner, k.constraint_name, c.column_position";

pub(crate) fn indexes(session: &Session<'_>, relation: &Relation) -> Result<Vec<IndexInfo>, DriverError> {
    let indexes = table_indexes(session, relation)?;
    Ok(indexes.into_iter().map(|index| index.info(relation)).collect())
}

// One index can serve two constraints, each of which is dropped on its own. It comes once for each.
pub(crate) fn table_indexes(session: &Session<'_>, relation: &Relation) -> Result<Vec<TableIndex>, DriverError> {
    by_index(&relation_rows(session, INDEXES_SQL, relation)?)
}

fn by_index(rows: &[Vec<Value>]) -> Result<Vec<TableIndex>, DriverError> {
    let mut indexes: Vec<TableIndex> = Vec::new();
    for row in rows {
        let cells = Cells::new(row, "ALL_INDEXES");
        let (owner, name, constraint) = (cells.required_text(13)?, cells.required_text(0)?, cells.text(7));
        let key = index_key(&cells)?;
        match indexes.last_mut() {
            Some(last) if last.owner == owner && last.name == name && last.constraint == constraint => {
                last.keys.push(key);
            }
            _ => indexes.push(TableIndex::first(&cells, owner, name, constraint, key)),
        }
    }
    Ok(indexes)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TableIndex {
    pub(crate) owner: String,
    pub(crate) name: String,
    pub(crate) constraint: Option<String>,
    keys: Vec<IndexKey>,
    // How many of the keys are the constraint's. It may have more, which make nothing unique.
    constrained: usize,
    unique: bool,
    primary: bool,
    validated: bool,
    generated_name: bool,
    // The kind Oracle makes for a constraint, or the table itself where that is an index.
    ordinary: bool,
    is_table: bool,
    // What stands before the name and after the keys. None for a kind this build cannot write.
    statement: Option<(&'static str, String)>,
}

impl TableIndex {
    fn first(cells: &Cells<'_>, owner: String, name: String, constraint: Option<String>, key: IndexKey) -> Self {
        let unique = cells.is(1, "UNIQUE");
        Self {
            owner,
            name,
            keys: vec![key],
            constrained: cells
                .int(14)
                .and_then(|columns| usize::try_from(columns).ok())
                .unwrap_or_default(),
            unique,
            primary: cells.is(8, "P"),
            validated: cells.is(9, "VALIDATED"),
            generated_name: cells.yes(15),
            ordinary: cells.is(2, "NORMAL") && !cells.is(3, "INVISIBLE"),
            is_table: cells.text(2).is_some_and(|kind| kind.starts_with("IOT")),
            statement: statement(cells, unique),
            constraint,
        }
    }

    // Its statement runs as it is when a table is copied to another server.
    pub(crate) fn create(&self, relation: &Relation) -> Option<String> {
        let readable = self.keys.iter().all(|key| match key {
            IndexKey::Column { .. } => true,
            IndexKey::Expression { sql, .. } => one_expression(sql).is_some_and(|whole| whole == sql.as_str()),
        });
        let (head, tail) = self.statement.as_ref().filter(|_| readable)?;
        Some(format!(
            "CREATE {head} {} ON {}.{} ({}){tail}",
            self.qualified(),
            quote(&relation.owner),
            quote(&relation.name),
            keys_sql(&self.keys)
        ))
    }

    pub(crate) fn qualified(&self) -> String {
        format!("{}.{}", quote(&self.owner), quote(&self.name))
    }

    // On 11.2 an index in another schema may only share the name of the one the constraint has.
    pub(crate) fn can_serve(&self, constraint: &str, columns: &[String]) -> bool {
        let leading = self.keys.iter().take(columns.len());
        self.constraint.as_deref() == Some(constraint)
            && self.keys.len() >= columns.len()
            && leading
                .filter_map(IndexKey::column_name)
                .all(|key| columns.iter().any(|column| column == key))
    }

    // Whether the constraint, added alone, makes an index just like this one.
    pub(crate) fn comes_with(&self, table_owner: &str, constraint: &str, columns: &[String], deferrable: bool) -> bool {
        let named_after_it = self.generated_name || (self.name == constraint && self.owner == table_owner);
        let same_keys = self.keys.len() == columns.len()
            && self
                .keys
                .iter()
                .zip(columns)
                .all(|(key, column)| matches!(key, IndexKey::Column { name, descending: false } if name == column));
        self.is_table || (self.ordinary && named_after_it && same_keys && self.unique != deferrable)
    }

    fn info(mut self, relation: &Relation) -> IndexInfo {
        let definition = match self.constraint {
            None => self.create(relation),
            Some(_) => None,
        };
        if self.constrained > 0 {
            self.keys.truncate(self.constrained);
        }
        let kind = if self.primary { "PRIMARY KEY" } else { "UNIQUE" };
        IndexInfo {
            definition,
            // Read or not, its name is the constraint's, and an index of that name may be another table's.
            constraint: self.constraint.is_some().then(|| {
                let columns = self.keys.iter().filter(|key| key.column_name().is_some());
                format!("{kind} ({})", keys_sql(columns))
            }),
            schema: (self.owner != relation.owner).then_some(self.owner),
            // The constraint is what a person drops, and its index goes with it.
            name: self.constraint.unwrap_or(self.name),
            keys: self.keys,
            unique: self.unique || self.validated,
            primary: self.primary,
            predicate: None,
        }
    }
}

fn statement(cells: &Cells<'_>, unique: bool) -> Option<(&'static str, String)> {
    let kind = cells.text(2)?;
    let index = match (unique, kind.as_str()) {
        (true, _) => "UNIQUE INDEX",
        (_, "BITMAP" | "FUNCTION-BASED BITMAP") => "BITMAP INDEX",
        (_, "NORMAL" | "NORMAL/REV" | "FUNCTION-BASED NORMAL" | "FUNCTION-BASED NORMAL/REV" | "DOMAIN") => "INDEX",
        _ => return None,
    };
    let mut tail = String::new();
    if kind == "DOMAIN" {
        let (owner, indextype) = (quote(&cells.text(4)?), quote(&cells.text(5)?));
        tail.push_str(&format!(" INDEXTYPE IS {owner}.{indextype}"));
        if let Some(parameters) = cells.text(6) {
            tail.push_str(&format!(" PARAMETERS ({})", string_literal(&parameters)));
        }
    }
    if kind.ends_with("/REV") {
        tail.push_str(" REVERSE");
    }
    if cells.is(3, "INVISIBLE") {
        tail.push_str(" INVISIBLE");
    }
    Some((index, tail))
}

fn index_key(cells: &Cells<'_>) -> Result<IndexKey, DriverError> {
    let descending = cells.is(11, "DESC");
    let Some(expression) = cells.text(12) else {
        return Ok(IndexKey::Column {
            name: cells.required_text(10)?,
            descending,
        });
    };
    // A column in descending order is kept as an expression that is only its name.
    let name = expression
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .filter(|name| !name.contains('"'));
    Ok(match name {
        Some(name) => IndexKey::Column {
            name: name.to_owned(),
            descending,
        },
        None => IndexKey::Expression {
            sql: expression,
            descending,
        },
    })
}

pub(crate) fn keys_sql<'a>(keys: impl IntoIterator<Item = &'a IndexKey>) -> String {
    keys.into_iter()
        .map(|key| {
            let direction = if key.descending() { " DESC" } else { "" };
            match key {
                IndexKey::Column { name, .. } => format!("{}{direction}", quote(name)),
                IndexKey::Expression { sql, .. } => format!("{sql}{direction}"),
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn row(
        owner: &str,
        name: &str,
        unique: bool,
        constraint: Option<(&str, i64)>,
        column: &str,
    ) -> Vec<Value> {
        let text = |text: &str| Value::Text(text.to_owned());
        let given = |value: &str| constraint.map_or(Value::Null, |_| text(value));
        vec![
            text(name),
            text(if unique { "UNIQUE" } else { "NONUNIQUE" }),
            text("NORMAL"),
            text("VISIBLE"),
            Value::Null,
            Value::Null,
            Value::Null,
            constraint.map_or(Value::Null, |(name, _)| text(name)),
            given("U"),
            given("VALIDATED"),
            text(column),
            text("ASC"),
            Value::Null,
            text(owner),
            Value::Int(constraint.map_or(0, |(_, columns)| columns)),
            text("N"),
        ]
    }

    pub(crate) fn read(rows: &[Vec<Value>]) -> Vec<TableIndex> {
        by_index(rows).unwrap()
    }

    pub(crate) fn orders() -> Relation {
        Relation {
            owner: "SHOP".to_owned(),
            name: "ORDERS".to_owned(),
        }
    }

    #[test]
    fn an_index_of_another_schema_says_so() {
        let indexes = read(&[
            row("AUDIT", "IX", false, None, "A"),
            row("AUDIT", "IX", false, None, "B"),
            row("SHOP", "IX", true, None, "C"),
        ]);

        let infos: Vec<_> = indexes.into_iter().map(|index| index.info(&orders())).collect();

        assert_eq!(infos.len(), 2);
        assert_eq!(infos[0].schema.as_deref(), Some("AUDIT"));
        assert_eq!(
            infos[0].definition.as_deref(),
            Some("CREATE INDEX \"AUDIT\".\"IX\" ON \"SHOP\".\"ORDERS\" (\"A\", \"B\")")
        );
        assert_eq!(infos[1].schema, None);
    }

    #[test]
    fn an_index_that_serves_a_constraint_is_shown_as_the_constraint() {
        let indexes = read(&[
            row("SHOP", "IX", false, Some(("UC", 1)), "A"),
            row("SHOP", "IX", false, Some(("UC", 1)), "B"),
        ]);

        assert_eq!(
            indexes[0].create(&orders()).as_deref(),
            Some("CREATE INDEX \"SHOP\".\"IX\" ON \"SHOP\".\"ORDERS\" (\"A\", \"B\")")
        );
        let info = indexes.into_iter().next().unwrap().info(&orders());
        assert_eq!((info.name.as_str(), info.unique), ("UC", true));
        assert_eq!(info.key_columns(), ["A"]);
        assert_eq!(info.constraint.as_deref(), Some("UNIQUE (\"A\")"));
        assert_eq!(info.definition, None);
    }
}
