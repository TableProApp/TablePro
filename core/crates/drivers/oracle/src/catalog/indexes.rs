use tablepro_core::DriverError;
use tablepro_core::meta::{IndexInfo, IndexKey};

use super::{Cells, relation_rows};
use crate::dialect::{quote, string_literal};
use crate::fragment::one_expression;
use crate::server::Relation;
use crate::session::Session;

const INDEXES_SQL: &str = "SELECT i.index_name, i.uniqueness, i.index_type, i.visibility, i.ityp_owner, i.ityp_name, \
        i.parameters, k.constraint_name, k.constraint_type, k.validated, c.column_name, c.descend, e.column_expression, \
        c.column_position, (SELECT COUNT(*) FROM sys.all_cons_columns n \
            WHERE n.owner = k.owner AND n.constraint_name = k.constraint_name) AS constrained \
    FROM sys.all_indexes i \
    JOIN sys.all_ind_columns c ON c.index_owner = i.owner AND c.index_name = i.index_name \
    LEFT JOIN sys.all_ind_expressions e \
        ON e.index_owner = c.index_owner AND e.index_name = c.index_name AND e.column_position = c.column_position \
    LEFT JOIN sys.all_constraints k \
        ON k.owner = i.table_owner AND k.table_name = i.table_name AND k.index_name = i.index_name \
        AND k.constraint_type IN ('P', 'U') AND k.status = 'ENABLED' \
    WHERE i.table_owner = :1 AND i.table_name = :2 \
    ORDER BY i.index_name, k.constraint_name, c.column_position";

pub(crate) fn indexes(session: &Session<'_>, relation: &Relation) -> Result<Vec<IndexInfo>, DriverError> {
    let rows = relation_rows(session, INDEXES_SQL, relation)?;
    // One index can serve two constraints, each of which is dropped on its own.
    let mut indexes: Vec<((String, Option<String>), ReadIndex)> = Vec::new();
    for row in &rows {
        let cells = Cells::new(row, "ALL_INDEXES");
        if is_beyond_constraint(&cells) {
            continue;
        }
        let of = (cells.required_text(0)?, cells.text(7));
        let key = index_key(&cells)?;
        match indexes.last_mut() {
            Some((last, index)) if *last == of => index.keys.push(key),
            _ => indexes.push((of, ReadIndex::first(&cells, relation, key)?)),
        }
    }
    Ok(indexes.into_iter().map(|(_, index)| index.finish(relation)).collect())
}

// The index of a constraint starts with its columns and may have more, which make nothing unique.
fn is_beyond_constraint(cells: &Cells<'_>) -> bool {
    let constrained = cells.int(14).filter(|columns| *columns > 0);
    constrained.is_some_and(|columns| cells.int(13).is_some_and(|position| position > columns))
}

struct ReadIndex {
    name: String,
    keys: Vec<IndexKey>,
    unique: bool,
    primary: bool,
    constrained: bool,
    // What stands before and after the table and the keys. None for a kind this build cannot write.
    statement: Option<(String, String)>,
}

impl ReadIndex {
    fn first(cells: &Cells<'_>, relation: &Relation, key: IndexKey) -> Result<Self, DriverError> {
        let name = cells.required_text(0)?;
        let constraint = cells.text(7);
        let unique = cells.is(1, "UNIQUE");
        Ok(Self {
            keys: vec![key],
            unique: unique || cells.is(9, "VALIDATED"),
            primary: cells.is(8, "P"),
            constrained: constraint.is_some(),
            statement: statement(cells, relation, &name, unique),
            // The constraint is what a person drops, and its index goes with it.
            name: constraint.unwrap_or(name),
        })
    }

    fn finish(self, relation: &Relation) -> IndexInfo {
        // Its statement runs as it is when a table is copied to another server.
        let readable = self.keys.iter().all(|key| match key {
            IndexKey::Column { .. } => true,
            IndexKey::Expression { sql, .. } => one_expression(sql).is_some_and(|whole| whole == sql.as_str()),
        });
        let keys = keys_sql(&self.keys);
        let kind = if self.primary { "PRIMARY KEY" } else { "UNIQUE" };
        IndexInfo {
            definition: self
                .statement
                .filter(|_| readable && !self.constrained)
                .map(|(head, tail)| {
                    format!(
                        "{head} ON {}.{} ({keys}){tail}",
                        quote(&relation.owner),
                        quote(&relation.name)
                    )
                }),
            // Read or not, its name is the constraint's, and an index of that name may be another table's.
            constraint: self.constrained.then(|| {
                let columns = self.keys.iter().filter(|key| key.column_name().is_some());
                format!("{kind} ({})", keys_sql(columns))
            }),
            name: self.name,
            keys: self.keys,
            unique: self.unique,
            primary: self.primary,
            predicate: None,
        }
    }
}

fn statement(cells: &Cells<'_>, relation: &Relation, name: &str, unique: bool) -> Option<(String, String)> {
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
    Some((
        format!("CREATE {index} {}.{}", quote(&relation.owner), quote(name)),
        tail,
    ))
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
