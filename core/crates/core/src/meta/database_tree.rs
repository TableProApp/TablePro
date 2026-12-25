use std::collections::BTreeSet;

use super::SchemaInfo;

/// The databases to list beside a connection's own, where its catalog
/// describes one database at a time: the user's first and the server's
/// after, each by name.
///
/// `own` names the connection's database when `databases` marks none as
/// the default. The server's own databases are listed when `show_system`,
/// and every one of `open` always is, whether or not the server lists it.
/// Names are matched exactly, since a server can hold two that differ
/// only by case.
pub fn databases_beside(
    databases: &[SchemaInfo],
    own: Option<&str>,
    open: &BTreeSet<String>,
    show_system: bool,
) -> Vec<SchemaInfo> {
    let marked = databases.iter().any(|database| database.is_default);
    let is_own = |database: &SchemaInfo| match marked {
        true => database.is_default,
        false => own == Some(database.name.as_str()),
    };
    let mut beside: Vec<SchemaInfo> = databases
        .iter()
        .filter(|database| !is_own(database))
        .filter(|database| show_system || !database.is_system || open.contains(&database.name))
        .cloned()
        .collect();
    let listed: BTreeSet<&str> = beside.iter().map(|database| database.name.as_str()).collect();
    let unlisted: Vec<SchemaInfo> = open
        .iter()
        .filter(|name| !listed.contains(name.as_str()))
        .map(|name| SchemaInfo {
            name: name.clone(),
            is_default: false,
            is_system: false,
        })
        .collect();
    beside.extend(unlisted);
    beside.sort_by_cached_key(|database| (database.is_system, database.name.to_lowercase(), database.name.clone()));
    beside
}

#[cfg(test)]
mod tests {
    use super::*;

    fn database(name: &str, is_default: bool, is_system: bool) -> SchemaInfo {
        SchemaInfo {
            name: name.to_owned(),
            is_default,
            is_system,
        }
    }

    fn open(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    fn names(databases: &[SchemaInfo]) -> Vec<&str> {
        databases.iter().map(|database| database.name.as_str()).collect()
    }

    #[test]
    fn the_servers_own_databases_are_listed_when_asked_for_or_open() {
        let databases = [
            database("template1", false, true),
            database("app", true, false),
            database("zebra", false, false),
            database("Alpha", false, false),
            database("msdb", false, true),
        ];

        let hidden = databases_beside(&databases, Some("app"), &open(&["msdb"]), false);
        let shown = databases_beside(&databases, Some("app"), &open(&["msdb"]), true);

        assert_eq!(names(&hidden), ["Alpha", "zebra", "msdb"]);
        assert_eq!(names(&shown), ["Alpha", "zebra", "msdb", "template1"]);
    }

    #[test]
    fn the_connections_own_is_the_one_the_server_marks_else_the_one_it_was_given() {
        let marked = [database("Shop", true, false), database("shop", false, false)];
        let unmarked = [database("Shop", false, false), database("shop", false, false)];

        assert_eq!(
            names(&databases_beside(&marked, Some("shop"), &open(&[]), false)),
            ["shop"]
        );
        assert_eq!(
            names(&databases_beside(&unmarked, Some("shop"), &open(&[]), false)),
            ["Shop"]
        );
        assert_eq!(
            names(&databases_beside(&unmarked, None, &open(&[]), false)),
            ["Shop", "shop"]
        );
    }

    #[test]
    fn an_open_database_the_server_does_not_list_keeps_its_place() {
        let databases = [database("app", true, false), database("zebra", false, false)];

        assert_eq!(
            names(&databases_beside(&databases, None, &open(&["reports"]), false)),
            ["reports", "zebra"]
        );
        assert_eq!(
            names(&databases_beside(&[], Some("app"), &open(&["reports"]), false)),
            ["reports"]
        );
    }
}
