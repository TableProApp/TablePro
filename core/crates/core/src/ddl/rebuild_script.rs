//! A plan that rebuilds a table, as text to read or to run elsewhere.
//!
//! The app's own write runs the plan in one transaction and stops at the
//! first error. A tool can carry on instead, and a copy that failed is
//! then followed by the DROP TABLE that deletes the rows. So the script
//! writes down what worked, and its last statement before the COMMIT
//! rolls everything back unless all of it did. That statement reads only
//! what was written down, since one that names a table that was never
//! made does not run.
//!
//! SQLite can also roll back by itself, on a full disk or an interrupt,
//! and every statement after that stands alone. The SAVEPOINT in front of
//! the DROP TABLE then opens a transaction again, and the notes are in a
//! temporary table made before the BEGIN, which outlives the rollback.

use super::{DdlPlan, DdlPrecondition, RebuildKeyCheck, RebuildScript};

const CHECK_TABLE: &str = "temp.tablepro_rebuild_check";

const FOREIGN_KEYS_OFF: &str = "PRAGMA foreign_keys = OFF";
const FOREIGN_KEYS_ON: &str = "PRAGMA foreign_keys = ON";
const FOREIGN_KEY_CHECK: &str = "PRAGMA foreign_key_check";

const SCRIPT_HEAD: &str = "\
-- Run this with no transaction open, and stop at the first error. In sqlite3, run .bail on first.
-- After an error, run ROLLBACK and then PRAGMA foreign_keys = ON. Nothing has changed then.";

const STEPS_HEAD: &str = "\
-- Run these one at a time and stop at the first error.
-- This server may not keep a transaction open between statements, so nothing undoes them.";

const STEPS_DROP: &str = "\
-- Go on only if the counts in each row are the same. The rest deletes the old table with its rows,
-- and can delete rows of other tables that point at it. Remove the dashes to run it.";

const NO_SCRIPT: &str = "\
-- Other tables, views or triggers need this table, so it can't be changed safely by hand on this server.
-- Save the change in the app instead. These are the statements, to read:";

/// The statements of `plans` in one script. `suspends` says that one of
/// them needs the foreign keys off even where none rebuilds a table.
pub(crate) fn script_statements(plans: &[&DdlPlan], suspends: bool) -> Vec<String> {
    let rebuilds: Vec<&RebuildScript> = plans
        .iter()
        .filter_map(|plan| Some(&plan.rebuild.as_ref()?.script))
        .collect();
    if rebuilds.iter().any(|rebuild| !rebuild.keeps_transaction) {
        return steps(plans);
    }
    if rebuilds.is_empty() {
        let mut script: Vec<String> = plans.iter().flat_map(|plan| plan.sql()).map(str::to_owned).collect();
        if suspends {
            script.insert(0, FOREIGN_KEYS_OFF.to_owned());
            script.extend([FOREIGN_KEY_CHECK, FOREIGN_KEYS_ON].map(str::to_owned));
        }
        return script;
    }

    let mut script = Notes::new();
    for rebuild in &rebuilds {
        script.note(&rebuild.name_taken);
    }
    script.run(FOREIGN_KEYS_OFF);
    // Not IMMEDIATE: where another writer makes that fail, a tool that carries on has no transaction at all.
    script.run("BEGIN");
    // The pragma does nothing inside a transaction someone opened before, and the DROP TABLE would then delete rows of
    // other tables.
    script.note("SELECT foreign_keys, 0 FROM pragma_foreign_keys");
    let checks: Vec<(&RebuildKeyCheck, usize)> = rebuilds
        .iter()
        .flat_map(|rebuild| &rebuild.key_checks)
        .map(|check| {
            let before = format!("SELECT n, n FROM (SELECT {} AS n)", check.kept_before);
            (check, script.note(&before))
        })
        .collect();
    for plan in plans {
        if let Some(precondition) = &plan.precondition {
            script.note(&probed(precondition));
        }
        let rebuild = plan.rebuild.as_ref().map(|rebuild| &rebuild.script);
        for (at, sql) in plan.sql().into_iter().enumerate() {
            if rebuild.is_some_and(|rebuild| at == rebuild.drop) {
                script.run("SAVEPOINT tablepro_rebuild");
            }
            script.run(sql);
            if let Some(rebuild) = rebuild.filter(|rebuild| at == rebuild.copy) {
                script.note(&rebuild.rows);
            }
        }
        if let Some(rebuild) = rebuild {
            script.note(&rebuild.names);
        }
    }
    script.run(FOREIGN_KEY_CHECK);
    for (check, before) in checks {
        let added = check
            .added_after
            .as_ref()
            .map_or_else(String::new, |added| format!(" + {added}"));
        script.note(&format!(
            "SELECT max(0, {} - (SELECT found FROM {CHECK_TABLE} WHERE rowid = {before})){added}, 0",
            check.kept_after
        ));
    }
    script.finish()
}

/// The script with the rows it writes down about itself.
struct Notes {
    statements: Vec<String>,
    noted: usize,
}

impl Notes {
    fn new() -> Self {
        Self {
            statements: vec![
                format!("{SCRIPT_HEAD}\nDROP TABLE IF EXISTS {CHECK_TABLE}"),
                format!(
                    "CREATE TABLE {CHECK_TABLE} (\n  found INTEGER NOT NULL,\n  expected INTEGER NOT NULL,\n  \
                     CONSTRAINT everything_was_undone CHECK (found = expected)\n)"
                ),
            ],
            noted: 0,
        }
    }

    fn run(&mut self, sql: &str) {
        self.statements.push(sql.to_owned());
    }

    /// Gives the rowid of the note, as long as none before it failed.
    fn note(&mut self, read: &str) -> usize {
        self.noted += 1;
        self.run(&format!("INSERT INTO {CHECK_TABLE} {read}"));
        self.noted
    }

    fn finish(mut self) -> Vec<String> {
        let noted = self.noted;
        self.run(&format!(
            "INSERT OR ROLLBACK INTO {CHECK_TABLE} SELECT count(*), {noted} FROM {CHECK_TABLE}"
        ));
        self.run("COMMIT");
        self.run(FOREIGN_KEYS_ON);
        self.run(&format!("DROP TABLE {CHECK_TABLE}"));
        self.statements
    }
}

fn probed(precondition: &DdlPrecondition) -> String {
    format!("SELECT ({}), {}", precondition.probe.sql(), precondition.rows)
}

fn with_head(head: &str, mut script: Vec<String>) -> Vec<String> {
    if let Some(first) = script.first_mut() {
        *first = format!("{head}\n{first}");
    }
    script
}

// No text is safe where each statement is a request of its own, so what deletes the rows is left for the person to run.
fn steps(plans: &[&DdlPlan]) -> Vec<String> {
    let mut script = Vec::new();
    for plan in plans {
        let Some(rebuild) = plan.rebuild.as_ref().map(|rebuild| &rebuild.script) else {
            script.extend(plan.sql().into_iter().map(str::to_owned));
            continue;
        };
        // The table is made and filled before anything goes, so a failed copy leaves all that was there.
        let sql = plan.sql();
        if rebuild.needed_elsewhere {
            script.push(format!("{NO_SCRIPT}\n{}", dashed(&sql.join("\n"))));
            continue;
        }
        let (before, rest) = sql.split_at(rebuild.drop.min(sql.len()));
        let (gone, filled) = before.split_at(rebuild.create.min(before.len()));
        script.extend(plan.precondition.as_ref().map(probed));
        script.extend(filled.iter().map(|sql| (*sql).to_owned()));
        script.push(rebuild.rows.clone());
        let left: Vec<String> = gone.iter().chain(rest).map(|sql| dashed(sql)).collect();
        script.extend(left.iter().enumerate().map(|(at, sql)| match at {
            0 => format!("{STEPS_DROP}\n{sql}"),
            _ => sql.clone(),
        }));
    }
    with_head(STEPS_HEAD, script)
}

fn dashed(sql: &str) -> String {
    sql.lines()
        .map(|line| format!("-- {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ddl::TableRebuild;
    use crate::statement::StatementBuilder;

    fn rebuild(keeps_transaction: bool) -> DdlPlan {
        let statements = [
            "DROP VIEW v",
            "CREATE TABLE n (a)",
            "INSERT INTO n SELECT a FROM t",
            "DROP TABLE t",
            "ALTER TABLE n RENAME TO t",
            "CREATE VIEW v AS\nSELECT 1",
        ];
        let mut probe = StatementBuilder::new();
        probe.push_sql("SELECT 7");
        DdlPlan {
            precondition: Some(DdlPrecondition {
                probe: probe.finish(),
                rows: 7,
            }),
            rebuild: Some(TableRebuild {
                script: RebuildScript {
                    create: 1,
                    copy: 2,
                    drop: 3,
                    name_taken: "SELECT 0, 0".to_owned(),
                    rows: "SELECT 1, 1".to_owned(),
                    key_checks: vec![
                        RebuildKeyCheck {
                            kept_before: "(SELECT 3)".to_owned(),
                            kept_after: "(SELECT 4)".to_owned(),
                            added_after: Some("(SELECT 5)".to_owned()),
                        },
                        RebuildKeyCheck {
                            kept_before: "(SELECT 6)".to_owned(),
                            kept_after: "(SELECT 7)".to_owned(),
                            added_after: None,
                        },
                    ],
                    names: "SELECT 2, 2".to_owned(),
                    keeps_transaction,
                    needed_elsewhere: false,
                },
                ..TableRebuild::default()
            }),
            ..DdlPlan::from_sql(statements.map(str::to_owned))
        }
    }

    #[test]
    fn a_rebuild_is_checked_last_by_what_the_script_wrote_down() {
        let plain = DdlPlan::from_sql(["CREATE TABLE u (a)".to_owned()]);

        let script = script_statements(&[&rebuild(true), &plain], true);

        assert_eq!(script[0], format!("{SCRIPT_HEAD}\nDROP TABLE IF EXISTS {CHECK_TABLE}"));
        let note = |read: &str| format!("INSERT INTO {CHECK_TABLE} {read}");
        let expected = [
            note("SELECT 0, 0"),
            "PRAGMA foreign_keys = OFF".to_owned(),
            "BEGIN".to_owned(),
            note("SELECT foreign_keys, 0 FROM pragma_foreign_keys"),
            note("SELECT n, n FROM (SELECT (SELECT 3) AS n)"),
            note("SELECT n, n FROM (SELECT (SELECT 6) AS n)"),
            note("SELECT (SELECT 7), 7"),
            "DROP VIEW v".to_owned(),
            "CREATE TABLE n (a)".to_owned(),
            "INSERT INTO n SELECT a FROM t".to_owned(),
            note("SELECT 1, 1"),
            "SAVEPOINT tablepro_rebuild".to_owned(),
            "DROP TABLE t".to_owned(),
            "ALTER TABLE n RENAME TO t".to_owned(),
            "CREATE VIEW v AS\nSELECT 1".to_owned(),
            note("SELECT 2, 2"),
            "CREATE TABLE u (a)".to_owned(),
            "PRAGMA foreign_key_check".to_owned(),
            note(
                "SELECT max(0, (SELECT 4) - (SELECT found FROM temp.tablepro_rebuild_check WHERE rowid = 3)) + \
                 (SELECT 5), 0",
            ),
            note("SELECT max(0, (SELECT 7) - (SELECT found FROM temp.tablepro_rebuild_check WHERE rowid = 4)), 0"),
            "INSERT OR ROLLBACK INTO temp.tablepro_rebuild_check SELECT count(*), 9 FROM temp.tablepro_rebuild_check"
                .to_owned(),
            "COMMIT".to_owned(),
            "PRAGMA foreign_keys = ON".to_owned(),
            "DROP TABLE temp.tablepro_rebuild_check".to_owned(),
        ];
        assert_eq!(script[2..], expected);
    }

    #[test]
    fn a_plan_without_a_rebuild_stays_as_it_is() {
        let plan = DdlPlan::from_sql(["DROP INDEX i".to_owned()]);

        assert_eq!(script_statements(&[&plan], false), ["DROP INDEX i"]);
        assert_eq!(
            script_statements(&[&plan], true),
            [
                "PRAGMA foreign_keys = OFF",
                "DROP INDEX i",
                "PRAGMA foreign_key_check",
                "PRAGMA foreign_keys = ON"
            ]
        );
    }

    #[test]
    fn what_deletes_is_dashed_where_no_transaction_lasts() {
        let script = script_statements(&[&rebuild(false)], false);

        let runs: Vec<&str> = script
            .iter()
            .flat_map(|sql| sql.lines())
            .filter(|line| !line.starts_with("--"))
            .collect();
        assert_eq!(
            runs,
            [
                "SELECT (SELECT 7), 7",
                "CREATE TABLE n (a)",
                "INSERT INTO n SELECT a FROM t",
                "SELECT 1, 1"
            ]
        );
        assert!(script[0].starts_with(STEPS_HEAD));
        assert!(script[4].starts_with(STEPS_DROP) && script[4].ends_with("-- DROP VIEW v"));
        assert_eq!(
            script.last().map(String::as_str),
            Some("-- CREATE VIEW v AS\n-- SELECT 1")
        );
    }

    #[test]
    fn nothing_runs_where_no_transaction_lasts_and_something_needs_the_table() {
        let mut plan = rebuild(false);
        if let Some(rebuild) = plan.rebuild.as_mut() {
            rebuild.script.needed_elsewhere = true;
        }

        let script = plan.script_statements();

        assert!(
            script
                .iter()
                .flat_map(|sql| sql.lines())
                .all(|line| line.starts_with("--"))
        );
        assert!(script[0].contains("-- DROP TABLE t"));
    }
}
