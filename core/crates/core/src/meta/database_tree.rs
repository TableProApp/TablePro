use std::collections::{BTreeSet, HashMap};

use super::SchemaInfo;

/// One database entry displayed under a connection whose catalog describes
/// only one database at a time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatabaseTreeEntry {
    pub name: String,
    pub is_default: bool,
    pub is_system: bool,
    pub is_open: bool,
}

/// Filter and order a server's databases for the sidebar tree.
///
/// Matches `active_database` and `open_databases` by exact name (matching
/// `other_databases.rs` and `SessionKey::SavedIn`, so databases that differ
/// only by case on PostgreSQL stay distinct). The active database and any
/// database in `open_databases` stay visible even when `is_system` is true
/// and `show_system` is false. Ordering places the active database first,
/// then user databases, then system databases, sorted case-insensitively
/// with an exact-name tie-breaker.
pub fn order_database_tree(
    databases: &[SchemaInfo],
    active_database: &str,
    open_databases: &BTreeSet<String>,
    show_system: bool,
) -> Vec<DatabaseTreeEntry> {
    let mut seen: HashMap<&str, usize> = HashMap::new();
    let mut entries: Vec<DatabaseTreeEntry> = Vec::new();
    for database in databases {
        let is_default = if active_database.is_empty() {
            database.is_default
        } else {
            database.name == active_database
        };
        let is_open = is_default || open_databases.contains(&database.name);
        if let Some(&index) = seen.get(database.name.as_str()) {
            let entry = &mut entries[index];
            entry.is_default |= is_default;
            entry.is_system |= database.is_system;
            entry.is_open |= is_open;
            continue;
        }
        seen.insert(database.name.as_str(), entries.len());
        entries.push(DatabaseTreeEntry {
            name: database.name.clone(),
            is_default,
            is_system: database.is_system,
            is_open,
        });
    }
    entries.retain(|entry| show_system || !entry.is_system || entry.is_default || entry.is_open);
    entries.sort_by(|left, right| {
        (!left.is_default)
            .cmp(&(!right.is_default))
            .then_with(|| left.is_system.cmp(&right.is_system))
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
            .then_with(|| left.name.cmp(&right.name))
    });
    entries
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    fn db(name: &str, is_default: bool, is_system: bool) -> SchemaInfo {
        SchemaInfo {
            name: name.to_owned(),
            is_default,
            is_system,
        }
    }

    fn entry(name: &str, is_default: bool, is_system: bool, is_open: bool) -> DatabaseTreeEntry {
        DatabaseTreeEntry {
            name: name.to_owned(),
            is_default,
            is_system,
            is_open,
        }
    }

    fn open(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn hides_system_databases_unless_requested_active_or_open() {
        let databases = [
            db("template0", false, true),
            db("template1", false, true),
            db("postgres", true, true),
            db("zebra", false, false),
            db("Alpha", false, false),
            db("msdb", false, true),
        ];
        let open_dbs = open(&["msdb"]);

        let hidden = order_database_tree(&databases, "postgres", &open_dbs, false);
        assert_eq!(
            hidden,
            [
                entry("postgres", true, true, true),
                entry("Alpha", false, false, false),
                entry("zebra", false, false, false),
                entry("msdb", false, true, true),
            ]
        );

        let shown = order_database_tree(&databases, "postgres", &open_dbs, true);
        assert_eq!(
            shown,
            [
                entry("postgres", true, true, true),
                entry("Alpha", false, false, false),
                entry("zebra", false, false, false),
                entry("msdb", false, true, true),
                entry("template0", false, true, false),
                entry("template1", false, true, false),
            ]
        );
    }

    #[test]
    fn active_database_name_keeps_system_entry_visible_and_first() {
        let databases = [
            db("app", false, false),
            db("postgres", false, true),
            db("template1", false, true),
        ];

        let ordered = order_database_tree(&databases, "postgres", &BTreeSet::new(), false);

        assert_eq!(
            ordered,
            [entry("postgres", true, true, true), entry("app", false, false, false)]
        );
    }

    #[test]
    fn orders_active_then_user_then_system_case_insensitively() {
        let databases = [
            db("sys_b", false, true),
            db("beta", false, false),
            db("Sys_a", false, true),
            db("Alpha", false, false),
            db("own", true, false),
            db("gamma", false, false),
            db("alpha", false, false),
        ];

        let ordered = order_database_tree(&databases, "", &BTreeSet::new(), true);
        let names: Vec<&str> = ordered.iter().map(|item| item.name.as_str()).collect();

        assert_eq!(names, ["own", "Alpha", "alpha", "beta", "gamma", "Sys_a", "sys_b"]);
    }

    #[test]
    fn deduplicates_exact_names_and_merges_flags_while_keeping_case_variants() {
        let databases = [
            db("App", false, false),
            db("app", false, false),
            db("app", true, false),
            db("sys", false, false),
            db("sys", false, true),
        ];

        let ordered = order_database_tree(&databases, "", &open(&["App"]), true);

        assert_eq!(
            ordered,
            [
                entry("app", true, false, true),
                entry("App", false, false, true),
                entry("sys", false, true, false),
            ]
        );
    }

    #[test]
    fn empty_input_returns_empty_list() {
        assert!(order_database_tree(&[], "app", &open(&["other"]), false).is_empty());
        assert!(order_database_tree(&[], "app", &open(&["other"]), true).is_empty());
    }
}
